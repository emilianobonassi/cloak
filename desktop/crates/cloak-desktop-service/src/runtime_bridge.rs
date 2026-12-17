//! Single shared Tokio runtime <-> GPUI `smol::channel` bridge (`WP-0C`).
//!
//! Cloak's core I/O crates (`cloak-core`, providers, Tor, gateways) run on Tokio, while
//! `gpui-kit` drives UI tasks on `smol`. Every desktop service instance owns ONE shared
//! multi-threaded `TokioRuntime` here and bridges asynchronous domain updates through a
//! bounded, non-blocking `HostEventSink` into `smol::channel::Receiver<HostEvent>`.

use serde::{Deserialize, Serialize};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::runtime::{Builder, Handle, Runtime};
use tokio::task::JoinHandle;

/// Redacted event envelope emitted by Tokio host workers to GPUI subscribers over `smol`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum HostEvent {
    SnapshotInvalidated {
        domain: String,
        service_generation: u64,
    },
    ProgressUpdated {
        operation_id: String,
        percent: u8,
        service_generation: u64,
    },
    Notice {
        domain: String,
        redacted_message: String,
    },
}

/// Framework-agnostic event sink abstraction shared between `cloak-desktop-service` and
/// future `cloak-host-runtime` adapters (replaces Tauri `AppHandle::emit`).
pub trait HostEventSink: Send + Sync {
    /// Attempts to enqueue `event` without blocking the Tokio worker thread.
    /// Returns `true` if queued, `false` if dropped due to backpressure or closed receiver.
    fn emit(&self, event: HostEvent) -> bool;

    /// Total events dropped due to bounded channel saturation.
    fn dropped_count(&self) -> u64;
}

/// Bounded `smol::channel` implementation of [`HostEventSink`].
#[derive(Clone)]
pub struct ChannelEventSink {
    sender: smol::channel::Sender<HostEvent>,
    dropped: Arc<AtomicU64>,
}

impl ChannelEventSink {
    pub fn bounded(capacity: usize) -> (Self, smol::channel::Receiver<HostEvent>) {
        let (sender, receiver) = smol::channel::bounded(capacity.max(4));
        (
            Self {
                sender,
                dropped: Arc::new(AtomicU64::new(0)),
            },
            receiver,
        )
    }
}

impl HostEventSink for ChannelEventSink {
    fn emit(&self, event: HostEvent) -> bool {
        match self.sender.try_send(event) {
            Ok(()) => true,
            Err(_) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    fn dropped_count(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

/// Shared single-instance Tokio runtime bridge owned by `DesktopService`.
#[derive(Clone)]
pub struct RuntimeBridge {
    runtime: Option<Arc<Runtime>>,
    default_sink: Arc<ChannelEventSink>,
    default_receiver: smol::channel::Receiver<HostEvent>,
}

impl Drop for RuntimeBridge {
    fn drop(&mut self) {
        if let Some(arc) = self.runtime.take()
            && Handle::try_current().is_ok()
            && let Ok(rt) = Arc::try_unwrap(arc)
        {
            rt.shutdown_background();
        }
    }
}

impl RuntimeBridge {
    /// Builds one bounded multi-threaded Tokio runtime for background Cloak host operations.
    pub fn new() -> Result<Self, std::io::Error> {
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("cloak-host-tokio")
            .enable_all()
            .build()?;
        let (sink, receiver) = ChannelEventSink::bounded(256);
        Ok(Self {
            runtime: Some(Arc::new(runtime)),
            default_sink: Arc::new(sink),
            default_receiver: receiver,
        })
    }

    pub fn handle(&self) -> Handle {
        self.runtime
            .as_ref()
            .expect("runtime alive")
            .handle()
            .clone()
    }

    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.runtime.as_ref().expect("runtime alive").spawn(future)
    }

    pub fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime
            .as_ref()
            .expect("runtime alive")
            .block_on(future)
    }

    pub fn event_sink(&self) -> Arc<dyn HostEventSink> {
        Arc::clone(&self.default_sink) as Arc<dyn HostEventSink>
    }

    pub fn event_receiver(&self) -> smol::channel::Receiver<HostEvent> {
        self.default_receiver.clone()
    }

    /// Creates a dedicated bounded Tokio -> `smol` channel pair for a streaming task or pane.
    pub fn create_bounded_sink(
        &self,
        capacity: usize,
    ) -> (Arc<ChannelEventSink>, smol::channel::Receiver<HostEvent>) {
        let (sink, rx) = ChannelEventSink::bounded(capacity);
        (Arc::new(sink), rx)
    }
}
