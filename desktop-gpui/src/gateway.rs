//! Connected clients share Chat's local queue and model residency, never its history.
use crate::{Desk,inference::{Progress,Request,Message,Answer},ui::Context};
use cloak_core::{DoorRoute,privacy_shield::RedactionMap};
use cloak_door::{BoxFuture,DoorFailure as Error,UpstreamAdapter,StreamEvent,IncrementalSseTranslator};
use serde_json::{json,Value};
use smol::channel::{self,Sender,Receiver};
use std::{path::PathBuf,sync::Arc};
use tokio::sync::mpsc;
use uuid::Uuid;

type Action=Box<dyn FnOnce(&mut Desk,&mut Context<Desk>)+Send>;
pub struct Gateway{
    pub root:PathBuf,
    actions:Sender<Action>,
}

impl Gateway{
    pub fn new(root:PathBuf,cx:&mut Context<Desk>)->Arc<Self>{
        let (actions,requests)=channel::unbounded::<Action>();
        cx.spawn(async move|weak,cx|{
            while let Ok(f)=requests.recv().await{
                if weak.update(cx,f).is_err(){break;}
            }
        }).detach();
        Arc::new(Self{root,actions})
    }
    pub fn request<T:Send+'static>(&self,f:impl FnOnce(&mut Desk,&mut Context<Desk>)->T+Send+'static)->Receiver<T>{
        let (tx,rx)=channel::bounded(1);
        let _=self.actions.try_send(Box::new(move|d,cx|{if !tx.is_closed(){let _=tx.try_send(f(d,cx));}}));
        rx
    }

    async fn begin(&self,route:DoorRoute,body:Vec<u8>,identity:&str)->Result<Reply,Error>{
        if route!=DoorRoute::Local{return Err(Error::security_profile_blocked("Connected apps use local models."));}
        let client=Uuid::parse_str(identity).map_err(|_|Error::unauthorized())?;
        let input:Value=serde_json::from_slice(&body).map_err(|_|Error::invalid("Invalid conversation."))?;
        let id=input["model"].as_str().unwrap_or_default().to_owned();
        let mut messages=Vec::new();
        let mut tools=vec![];
        let mut schema=match input["response_format"]["type"].as_str(){
            Some("json_schema")=>Some(input["response_format"]["json_schema"]["schema"].as_object().cloned()
                .map(Value::Object).ok_or_else(||Error::invalid("A response schema is required."))?),
            Some("json_object")=>Some(json!({"type":"object"})),
            _=>None,
        };
        if let Some(descriptors)=input["tools"].as_array().filter(|v|!v.is_empty()&&input["tool_choice"]!="none"){
            if schema.is_some(){return Err(Error::invalid("Use a response schema or tool calls in a single request."));}
            for descriptor in descriptors {
                let name=descriptor["function"]["name"].as_str().ok_or_else(||Error::invalid("The local model accepts function tools only."))?;
                tools.push(name.to_owned());
            }
            let list=input["tools"].to_string();
            messages.push(Message::new("system",format!("Available functions follow. Use only these functions. To call one, respond with exactly {{\"name\":\"function name\",\"arguments\":{{...}}}}. To answer, respond with {{\"answer\":\"your reply\"}}. Return only JSON.\n{list}")));
            schema=Some(crate::agent::tool_schema(&input,false));
        }
        for m in input["messages"].as_array().ok_or_else(||Error::invalid("No messages."))?{
            let role=m["role"].as_str().unwrap_or("user");
            let mut message=Message::new(match role{"developer"=>"system","tool"=>"user",_=>role},"");
            if let Some(parts)=m["content"].as_array(){
                for part in parts{
                    if let Some(text)=part["text"].as_str(){message.content.push_str(text);}
                    else if let Some(data)=part["image_url"]["url"].as_str().and_then(|s|s.strip_prefix("data:image/")).and_then(|s|s.split_once(";base64,")){
                        message.images.push(data.1.to_string());
                    }else{return Err(Error::invalid("This model accepts text and inline images. Remote attachments stay closed."));}
                }
            }else if let Some(calls)=m["tool_calls"].as_array(){
                message.content=json!(calls).to_string();
            }else{message.content=m["content"].as_str().unwrap_or_default().to_string();}
            if role=="tool"{message.content=format!("Result for {}\n{}",m["tool_call_id"],message.content);}
            messages.push(message);
        }
        let (cancel,stop)=channel::bounded(1);
        let token=cancel.downgrade();
        let (events,rx)=channel::unbounded();
        let name=id.clone();
        self.request(move|d,cx|{
            let policy=d.apps.admit(client)?;
            if policy.project_id.is_some_and(|id|!d.files.data.projects.iter().any(|p|p.id==id)){
                return Err(Error::invalid("The project supplying private words is unavailable. Check Apps & Rules."));
            }
            if policy.model_override.is_some_and(|m|m!=name){return Err(Error::invalid("This app’s selected model is unavailable."));}
            let model=d.models.choose(&name,false).ok_or_else(||Error::invalid("Install or select a local model in Cloak."))?
                .with_profile(d.app_profile(&name).as_ref()).map_err(Error::invalid)?;
            d.apps.active.retain(|(_,work)|work.upgrade().is_some());
            d.apps.active.push((client,token));
            d.engine.submit(Request{model,messages,agent:None,schema,checks:vec![],events,stop});
            cx.notify();
            Ok::<_,Error>(())
        }).recv().await.map_err(|_|Error::connected_apps_paused())??;
        Ok(Reply{model:id,events:rx,_cancel:cancel,tools})
    }
}

fn stopped()->Error{
    Error::new(reqwest::StatusCode::SERVICE_UNAVAILABLE,"app_request_cancelled","Cloak stopped the local request.")
}
struct Reply{
    model:String,
    events:Receiver<Progress>,
    _cancel:Sender<()>,
    tools:Vec<String>,
}
impl Reply{
    fn result(&self,answer:Answer)->Result<Value,Error>{
        let mut reason=if answer.limited{"length"}else{"stop"};
        let mut message=json!({"role":"assistant","content":answer.text});
        if !self.tools.is_empty(){
            if let Ok(mut raw)=serde_json::from_str::<Value>(answer.text.trim()){
                if let Some(s)=raw["answer"].as_str(){message["content"]=json!(s);}
                else{
                    if !raw.is_array(){raw=json!([raw]);}
                    let mut calls=vec![];
                    for item in raw.as_array().unwrap(){
                        let name=item["name"].as_str().ok_or_else(Error::invalid_upstream)?;
                        if !self.tools.iter().any(|t|t==name)||!item["arguments"].is_object(){return Err(Error::invalid_upstream());}
                        calls.push(json!({"type":"function","id":format!("call_{}",Uuid::new_v4().simple()),"function":{"name":name,"arguments":item["arguments"].to_string()}}));
                    }
                    if calls.is_empty(){return Err(Error::invalid_upstream());}
                    reason="tool_calls";
                    message=json!({"role":"assistant","content":null,"tool_calls":calls});
                }
            }
        }
        let u=answer.usage;
        Ok(json!({"id":format!("chatcmpl-{}",Uuid::new_v4().simple()),"model":self.model,"object":"chat.completion",
            "created":chrono::Utc::now().timestamp(),"choices":[{"index":0,"message":message,"finish_reason":reason}],
            "usage":{"prompt_tokens":u.prompt_tokens,"completion_tokens":u.completion_tokens,"total_tokens":u.prompt_tokens+u.completion_tokens}}))
    }

    async fn next(&self)->Result<Progress,Error>{
        self.events.recv().await.map_err(|_|stopped())
    }

    async fn finish(&self,stream:Option<(&mpsc::Sender<StreamEvent>,Option<RedactionMap>)>)->Result<Value,Error>{
        let mut parser=stream.map(|(tx,map)|(tx,IncrementalSseTranslator::new("local",Some(self.model.clone()),map)));
        let mut seen=String::new();
        loop{
            let update=self.next().await?;
            let mut final_reply=None;
            let text=match update{
                Progress::Partial(text) if self.tools.is_empty()&&parser.is_some()=>text,
                Progress::Finished(answer)=>{
                    let value=self.result(answer.map_err(|e|if e.to_string()=="Stopped"{stopped()}else{Error::invalid(e.to_string())})?)?;
                    if parser.is_none(){return Ok(value);}
                    let choice=&value["choices"][0];
                    let text=choice["message"]["content"].as_str().unwrap_or_default().to_owned();
                    final_reply=Some(value);
                    text
                }
                _=>continue,
            };
            let Some((tx,translator))=&mut parser else{continue;};
            let delta=text.strip_prefix(&seen).ok_or_else(Error::invalid_upstream)?;
            let chunk=json!({"model":self.model,"choices":[{"index":0,"delta":{"content":delta},
                "finish_reason":final_reply.as_ref().map(|v|&v["choices"][0]["finish_reason"])}],
                "usage":final_reply.as_ref().map(|v|&v["usage"])});
            let mut frame=format!("data: {chunk}\n\n");
            if final_reply.is_some(){frame.push_str("data: [DONE]\n\n");}
            for event in translator.push_bytes(frame.as_bytes()){
                tx.send(event).await.map_err(|_|Error::connected_apps_paused())?;
            }
            if let Some(value)=final_reply{return Ok(value);}
            seen=text;
        }
    }
}

impl UpstreamAdapter for Gateway{
    fn local_identity(&self,app:Uuid)->String{app.to_string()}
    fn list_models<'a>(&'a self,route:DoorRoute)->BoxFuture<'a,Result<Vec<u8>,Error>>{
        Box::pin(async move{
            if route!=DoorRoute::Local{return Err(Error::security_profile_blocked("Connected apps use local models."));}
            self.request(|d,_|{
                let mut data=d.models.ready().map(|m|{
                    let structured=d.models.structured(&m.spec.id);
                    json!({"id":m.spec.id,"object":"model","owned_by":"cloak","name":m.spec.display_name,"context_length":d.app_profile(&m.spec.id).map_or(m.spec.context_tokens,|p|p.context_tokens),
                           "supports_tools":structured,"supports_structured_output":structured,"supports_vision":m.mmproj_path.is_some()})
                }).collect::<Vec<_>>();
                let chosen=d.app_default();
                data.sort_by_key(|m|m["id"]!=chosen);
                json!({"object":"list","data":data}).to_string().into_bytes()
            }).recv().await.map_err(|_|Error::connected_apps_paused())
        })
    }
    fn complete<'a>(&'a self,route:DoorRoute,body:Vec<u8>,identity:&'a str)->BoxFuture<'a,Result<Vec<u8>,Error>>{
        Box::pin(async move{
            let job=self.begin(route,body,identity).await?;
            Ok(job.finish(None).await?.to_string().into_bytes())
        })
    }
    fn complete_stream<'a>(&'a self,route:DoorRoute,body:Vec<u8>,identity:&'a str,map:Option<RedactionMap>)->BoxFuture<'a,Result<mpsc::Receiver<StreamEvent>,Error>>{
        Box::pin(async move{
            let job=self.begin(route,body,identity).await?;
            if !job.tools.is_empty(){
                let complete=job.finish(None).await?;
                return cloak_door::provider_stream::completion_stream(complete.to_string().into_bytes(),"local",Some(job.model),map);
            }
            let (tx,rx)=mpsc::channel(32);
            tokio::spawn(async move{
                tokio::select!{
                    biased;
                    _=tx.closed()=>{}
                    result=job.finish(Some((&tx,map)))=>if let Err(e)=result{
                        let event=if e.code=="app_request_cancelled"{StreamEvent::Cancelled{upstream_confirmed:true}}else{StreamEvent::Failed{code:e.code.into(),message:e.message}};
                        let _=tx.send(event).await;
                    }
                }
            });
            Ok(rx)
        })
    }
}
