//! One short-lived source selection through the unified confined `cloak-agent`
//! worker (`--profile select_passages`). The helper has no model URL, paths,
//! network access, or credentials.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cloak_agent_client::{
    AgentClientError, HostModelTransport, HostResponsesReply, HostResponsesRequest,
    NumberedPassage, PassageSelectionRequest, parse_observed_tool_calls,
    select_passages_lazy_with_worker,
};
use cloak_door::responses::ResponsesBridge;
use serde_json::Value;
use tokio::sync::watch;

fn bridge_err(msg: impl Into<String>) -> AgentClientError {
    AgentClientError::ModelTransport {
        code: "bridge_error".into(),
        message: msg.into(),
    }
}

/// Parameters for one isolated source-selection run.
pub struct SelectionParams<'a> {
    pub helper: &'a Path,
    pub question: &'a str,
    pub model: &'a str,
    pub count: usize,
}

struct ChatCompletionsBridgeTransport<F, Fut>
where
    F: Fn(Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, String>> + Send + 'static,
{
    complete: F,
}

impl<F, Fut> HostModelTransport for ChatCompletionsBridgeTransport<F, Fut>
where
    F: Fn(Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, String>> + Send + 'static,
{
    fn responses(
        &self,
        req: HostResponsesRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HostResponsesReply, AgentClientError>> + Send + '_>>
    {
        Box::pin(async move {
            let started = Instant::now();
            let raw_req = serde_json::to_vec(&req.body).map_err(|e| bridge_err(e.to_string()))?;
            let translated =
                ResponsesBridge::translate_request(&raw_req).map_err(|e| bridge_err(e.message))?;
            let mut chat_req: Value = serde_json::from_slice(&translated.openai_bytes)
                .map_err(|e| bridge_err(e.to_string()))?;
            if let Some(obj) = chat_req.as_object_mut() {
                obj.insert("model".into(), Value::String(req.pinned_model.clone()));
                obj.insert("stream".into(), Value::Bool(false));
                obj.insert("parallel_tool_calls".into(), Value::Bool(false));
            }
            let completion = (self.complete)(chat_req).await.map_err(bridge_err)?;
            let completion_bytes =
                serde_json::to_vec(&completion).map_err(|e| bridge_err(e.to_string()))?;
            let (content_type_str, wire_body) = ResponsesBridge::translate_response(
                &completion_bytes,
                &translated.requested_model,
                translated.streaming,
            )
            .map_err(|e| bridge_err(e.message))?;
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let body = String::from_utf8(wire_body).map_err(|e| bridge_err(e.to_string()))?;
            let content_type = content_type_str.to_owned();
            let observed_calls = parse_observed_tool_calls(&content_type, &body)?;
            Ok(HostResponsesReply {
                status: 200,
                buffered_sse: content_type.contains("text/event-stream"),
                content_type,
                body,
                observed_calls,
                first_activity_ms: elapsed_ms,
                total_ms: elapsed_ms,
            })
        })
    }
}

/// Runs one isolated source selection in a confined `cloak-agent --profile select_passages`
/// process while honoring revocation, lazy passage verification, and strict ID validation.
pub async fn select<F, Fut>(
    params: SelectionParams<'_>,
    mut revoked: watch::Receiver<bool>,
    valid: impl Fn() -> Result<(), String>,
    passages: impl Fn() -> Result<Vec<String>, String>,
    complete: F,
) -> Result<Vec<usize>, String>
where
    F: Fn(Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, String>> + Send + 'static,
{
    if !(1..=24).contains(&params.count)
        || params.question.trim().is_empty()
        || params.question.len() > 32_768
    {
        return Err("Choose up to 24 passages and enter a question.".into());
    }
    valid()?;
    if *revoked.borrow() {
        return Err("The source selection was stopped.".into());
    }

    let transport: Arc<dyn HostModelTransport> =
        Arc::new(ChatCompletionsBridgeTransport { complete });
    let req = PassageSelectionRequest {
        worker_binary: params.helper,
        question: params.question,
        pinned_model: params.model,
        passage_count: params.count,
        transport,
        deadline: Duration::from_secs(180),
    };
    let policy_err = |message: String| AgentClientError::ApprovalRejected {
        code: "policy_changed".into(),
        message,
    };
    let revoked_check = revoked.clone();
    let is_valid = || {
        if *revoked_check.borrow() {
            return Err(AgentClientError::GrantRevoked);
        }
        valid().map_err(policy_err)
    };
    let fetch_passages = || {
        let items = passages().map_err(policy_err)?;
        Ok(items
            .into_iter()
            .enumerate()
            .map(|(i, text)| NumberedPassage { index: i + 1, text })
            .collect())
    };

    let run = select_passages_lazy_with_worker(req, is_valid, fetch_passages);
    let selected = tokio::select! {
        biased;
        _ = revoked.changed() => return Err("The source selection was stopped.".into()),
        res = run => res.map_err(|err| err.to_string())?,
    };
    valid()?;
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn worker_bin() -> Option<std::path::PathBuf> {
        cloak_agent_client::locate_agent_worker_binary()
    }

    #[tokio::test]
    async fn select_passages_handles_evidence_empty_invalid_and_revocation() {
        let Some(helper) = worker_bin() else {
            return;
        };
        let corpus = vec![
            "For a cracked screen under SP-29z, file a repair ticket.".to_owned(),
            "AG-71a-B extends automatically unless notice arrives 47 days ahead.".to_owned(),
        ];

        // 1. Matching evidence with zero premature disclosure on call 1.
        {
            let (_tx, rx) = watch::channel(false);
            let calls = Arc::new(AtomicUsize::new(0));
            let reads = Arc::new(AtomicUsize::new(0));
            let calls_c = Arc::clone(&calls);
            let reads_c = Arc::clone(&reads);
            let corpus_c = corpus.clone();
            let ids = select(
                SelectionParams {
                    helper: &helper,
                    question: "How many days ahead must written notice arrive?",
                    model: "qwen4-local",
                    count: corpus.len(),
                },
                rx,
                || Ok(()),
                move || {
                    reads_c.fetch_add(1, Ordering::SeqCst);
                    Ok(corpus_c.clone())
                },
                move |body| {
                    let round = calls_c.fetch_add(1, Ordering::SeqCst) + 1;
                    async move {
                        let text = body.to_string();
                        if round == 1 {
                            assert!(!text.contains("47 days"), "no premature disclosure");
                            Ok(json!({
                                "id": "chat_1",
                                "model": "qwen4-local",
                                "choices": [{
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "content": "",
                                        "tool_calls": [{
                                            "id": "call_t1",
                                            "type": "function",
                                            "function": {"name": "read_passages", "arguments": "{}"}
                                        }]
                                    },
                                    "finish_reason": "tool_calls"
                                }]
                            }))
                        } else {
                            assert!(text.contains("47 days"));
                            Ok(json!({
                                "id": "chat_2",
                                "model": "qwen4-local",
                                "choices": [{
                                    "index": 0,
                                    "message": {"role": "assistant", "content": "[2]"},
                                    "finish_reason": "stop"
                                }]
                            }))
                        }
                    }
                },
            )
            .await
            .unwrap();
            assert_eq!(ids, vec![2]);
            assert_eq!(reads.load(Ordering::SeqCst), 1);
            assert_eq!(calls.load(Ordering::SeqCst), 2);
        }

        // 2. Missing evidence returns empty Vec.
        {
            let (_tx, rx) = watch::channel(false);
            let calls = Arc::new(AtomicUsize::new(0));
            let calls_c = Arc::clone(&calls);
            let corpus_c = corpus.clone();
            let ids = select(
                SelectionParams {
                    helper: &helper,
                    question: "What is the office Wi-Fi password?",
                    model: "qwen4-local",
                    count: corpus.len(),
                },
                rx,
                || Ok(()),
                move || Ok(corpus_c.clone()),
                move |_body| {
                    let round = calls_c.fetch_add(1, Ordering::SeqCst) + 1;
                    async move {
                        if round == 1 {
                            Ok(json!({
                                "id": "c1",
                                "choices": [{
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "content": "",
                                        "tool_calls": [{
                                            "id": "call_t2",
                                            "type": "function",
                                            "function": {"name": "read_passages", "arguments": "{}"}
                                        }]
                                    },
                                    "finish_reason": "tool_calls"
                                }]
                            }))
                        } else {
                            Ok(json!({
                                "id": "c2",
                                "choices": [{
                                    "index": 0,
                                    "message": {"role": "assistant", "content": "[]"},
                                    "finish_reason": "stop"
                                }]
                            }))
                        }
                    }
                },
            )
            .await
            .unwrap();
            assert!(ids.is_empty());
        }

        // 3. Invalid out-of-range IDs rejected.
        {
            let (_tx, rx) = watch::channel(false);
            let calls = Arc::new(AtomicUsize::new(0));
            let calls_c = Arc::clone(&calls);
            let corpus_c = corpus.clone();
            let err = select(
                SelectionParams {
                    helper: &helper,
                    question: "Invalid ID check",
                    model: "qwen4-local",
                    count: corpus.len(),
                },
                rx,
                || Ok(()),
                move || Ok(corpus_c.clone()),
                move |_body| {
                    let round = calls_c.fetch_add(1, Ordering::SeqCst) + 1;
                    async move {
                        if round == 1 {
                            Ok(json!({
                                "id": "c1",
                                "choices": [{
                                    "index": 0,
                                    "message": {
                                        "role": "assistant",
                                        "content": "",
                                        "tool_calls": [{
                                            "id": "call_t3",
                                            "type": "function",
                                            "function": {"name": "read_passages", "arguments": "{}"}
                                        }]
                                    },
                                    "finish_reason": "tool_calls"
                                }]
                            }))
                        } else {
                            Ok(json!({
                                "id": "c2",
                                "choices": [{
                                    "index": 0,
                                    "message": {"role": "assistant", "content": "[9]"},
                                    "finish_reason": "stop"
                                }]
                            }))
                        }
                    }
                },
            )
            .await
            .unwrap_err();
            assert!(!err.is_empty());
        }

        // 4. Mid-run revocation stops cleanly.
        {
            let (tx, rx) = watch::channel(false);
            let tx = Arc::new(tx);
            let tx_c = Arc::clone(&tx);
            let corpus_c = corpus.clone();
            let err = select(
                SelectionParams {
                    helper: &helper,
                    question: "Revocation check",
                    model: "qwen4-local",
                    count: corpus.len(),
                },
                rx,
                || Ok(()),
                move || Ok(corpus_c.clone()),
                move |_body| {
                    let tx_inner = Arc::clone(&tx_c);
                    async move {
                        let _ = tx_inner.send(true);
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        Ok(json!({}))
                    }
                },
            )
            .await
            .unwrap_err();
            assert!(err.contains("stopped"));
        }
    }
}
