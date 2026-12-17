use crate::{Area,Workspace,inference,ui::*};
use anyhow::{Context as _,Result,bail};
use std::time::Duration;
use tokio::task::AbortHandle;
mod conversation;
mod service;
use conversation::Session;
use service::{AppleStatus,Target,Request,Response};

pub struct LocalServer {
    address:Entity<InputState>,
    browse:Browse,
    pending:Option<Pending>,
    result:Option<Result<Listing,String>>,
    apple:Option<AppleStatus>,
    session:Option<Session>,
}

struct Listing { base:String, ids:Vec<String>, at:chrono::DateTime<chrono::Local> }

struct Pending {
    task:AbortHandle,
    question:Option<String>,
    _policy:Option<Subscription>,
}
impl Drop for Pending {fn drop(&mut self){self.task.abort();}}

impl LocalServer {
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let address=cx.new(|cx|InputState::new(w,cx).placeholder("Base URL"));
        cx.subscribe_in(&address,w,|s,_,e,w,cx|match e{
            InputEvent::PressEnter{..}=>s.query_local_server(w,cx),
            InputEvent::Change=>{
                let state=&mut s.model_view.server;
                state.pending=None;
                state.result=None;
                cx.notify();
            }
            _=>{}
        }).detach();
        Self{address,browse:Browse::new(w,cx),pending:None,result:None,apple:None,session:None}
    }

    pub fn stop(&mut self){
        self.pending=None;
        self.apple=None;
        self.session=None;
    }

    fn cancel(&mut self){
        if self.pending.take().is_some_and(|job|job.question.is_some())&&let Some(session)=&mut self.session{
            session.partial.clear();
            session.error=Some(if session.target.server(){
                "Stopped. The server may have received the question."
            }else{"Stopped. Your question is still here."}.into());
        }
    }
    fn asking(&self)->bool{self.pending.as_ref().is_some_and(|job|job.question.is_some())}
}

async fn available_models(base:String)->Result<Listing>{
    let client=cloak_core::build_strict_loopback_client(Some(Duration::from_secs(3)),Duration::from_secs(8))?;
    let mut res=client.get(format!("{base}/v1/models")).send().await?.error_for_status()?;
    if !res.status().is_success(){bail!("No model list.");}
    let mut data=Vec::new();
    while let Some(chunk)=res.chunk().await? {
        if data.len()+chunk.len()>1<<20 {bail!("Model list too large.");}
        data.extend(chunk);
    }
    let response=serde_json::from_slice::<serde_json::Value>(&data)?;
    let entries=response["data"].as_array().context("No model list.")?;
    let mut ids=entries.iter().filter_map(|item|item["id"].as_str())
        .filter(|id|!id.trim().is_empty()&&!id.chars().any(char::is_control)).map(ToOwned::to_owned).collect::<Vec<_>>();
    if ids.is_empty()&&!entries.is_empty(){bail!("Missing model names.");}
    ids.sort();
    ids.dedup();
    Ok(Listing{base,ids,at:chrono::Local::now()})
}

impl Workspace {
    fn query_local_server(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let state=&mut self.model_view.server;
        if state.pending.is_some()||state.session.is_some()||self.desk.read(cx).prefs.offline{return;}
        let input=state.address.read(cx).value();
        let base=input.trim().trim_end_matches('/');
        if base.is_empty(){return;}
        let Some(url)=cloak_door::local_server::canonicalize_loopback_to_numeric(base)
            .filter(|_|cloak_core::local_models_studio::is_strict_loopback_endpoint(base)) else{
            state.result=Some(Err("Enter a numeric loopback address like http://127.0.0.1:11434 without credentials or a query.".into()));cx.notify();return;
        };
        let base=["/v1","/v1/models","/v1/chat/completions"].into_iter().find_map(|end|url.strip_suffix(end)).unwrap_or(&url).to_owned();
        state.result=None;
        state.browse.reset();
        state.browse.field.update(cx,|field,cx|field.set_value("",w,cx));
        self.local_operation(Request::List(base),w,cx);
    }

    fn local_operation(&mut self,request:Request,w:&mut Window,cx:&mut Context<Self>){
        let external=request.server();
        if self.model_view.server.pending.is_some()||external&&self.desk.read(cx).prefs.offline{return;}
        let policy=external.then(||cx.observe(&self.desk,|s,desk,cx|{
            if desk.read(cx).prefs.offline{s.model_view.server.cancel();cx.notify();}
        }));
        let state=&mut self.model_view.server;
        let question=if matches!(request,Request::Ask{..}){
            let Some(session)=&mut state.session else{return;};
            session.error=None;
            session.partial.clear();
            session.preview=false;
            Some(session.prompt.read(cx).value().to_string())
        }else{None};
        let (tx,mut progress)=tokio::sync::watch::channel(String::new());
        let task=inference::runtime().spawn(request.run(tx));
        let id=task.id();
        state.pending=Some(Pending{task:task.abort_handle(),question,_policy:policy});
        cx.notify();
        cx.spawn_in(w,async move|weak,cx|{
            while progress.changed().await.is_ok(){
                let text=progress.borrow_and_update().clone();
                let active=weak.update(cx,|s,cx|{
                    let state=&mut s.model_view.server;
                    if state.pending.as_ref().is_none_or(|job|job.task.id()!=id){return false;}
                    if let Some(session)=&mut state.session{session.partial=text;cx.notify();}
                    true
                });
                if !matches!(active,Ok(true)){return;}
            }
            let result=task.await.unwrap_or_else(|_|Err("The local request ended early. Try again.".into()));
            let _=weak.update_in(cx,|s,w,cx|{
                let state=&mut s.model_view.server;
                if state.pending.as_ref().is_none_or(|job|job.task.id()!=id){return;}
                let question=state.pending.take().and_then(|mut job|job.question.take());
                if let Some(session)=&mut state.session{session.partial.clear();}
                match result{
                    Ok(Response::Models(list))=>state.result=Some(Ok(list)),
                    Ok(Response::Availability(status))=>{
                        if status.ready&&state.session.is_none(){state.session=Some(Session::new(Target::Apple,w,cx));}
                        state.apple=Some(status);
                    }
                    Ok(Response::Answer(text))=>if let (Some(session),Some(question))=(&mut state.session,question){
                        session.finish(question,text,w,cx);
                        s.reading.remove("ask-request");
                        s.reading.remove("ask-question");
                        s.reading.remove("ask-answer");
                    },
                    Err(message) if question.is_some()=>if let Some(session)=&mut state.session{session.error=Some(message);},
                    Err(message) if external=>state.result=Some(Err(message)),
                    Err(detail)=>state.apple=Some(AppleStatus{ready:false,label:"Unavailable",detail}),
                }
                cx.notify();
            });
        }).detach();
    }

    pub fn server_page(&self,cx:&Context<Self>)->AnyElement{
        let server=&self.model_view.server;
        let checking=server.pending.is_some();
        let offline=self.desk.read(cx).prefs.offline;
        let page=page_scroll("local-servers",&self.scroll,self.narrow,cx);
        if let Some(session)=&server.session{
            return page.child(self.local_session(session,cx)).into_any_element();
        }
        let mut body=stack().child(h_flex().flex_row_dir(cx).justify_flex_start().child(self.link("from-local-server","All models",Area::Local.at("models"),cx).ghost().icon(chevron(false,cx))))
            .child(title("Local servers"))
            .child(caption("List models from one app on this computer. Ask opens a temporary conversation and keeps your usual chat model selected.",cx))
            .child(panel(cx).p_4().gap_2().child(section("Server address"))
                .child(caption("For example, http://127.0.0.1:11434",cx))
                .child(Input::new(&server.address).text_align(TextAlign::Left).aria_label("Local server address").id("server-address"))
                .when(offline,|v|v.child(caption("Strict offline is on. Other apps can forward requests, so server access is paused.",cx)))
                .child(h_flex().flex_row_dir(cx).justify_flex_start().flex_wrap().gap_2()
                    .child(button("list-models",if checking{"Checking…"}else{"List models"}).primary()
                        .disabled(checking||offline||server.address.read(cx).value().trim().is_empty())
                        .on_click(cx.listener(|s,_,w,cx|s.query_local_server(w,cx))))
                    .when(checking,|v|v.child(button("stop-list","Cancel").on_click(cx.listener(|s,_,_,cx|{s.model_view.server.cancel();cx.notify();}))))));
        if let Some(result)=&server.result{
            body=match result {
                Err(text)=>body.child(caption(text.clone(),cx)),
                Ok(list)=>{
                    let query=server.browse.query(cx);
                    let matches=list.ids.iter().enumerate().filter(|(_,id)|id.to_lowercase().contains(&query)).collect::<Vec<_>>();
                    let (tools,rows)=server.browse.page(&matches,self.narrow,cx);
                    let mut panel=panel(cx);
                    for (i,(ix,id)) in rows.iter().enumerate() {
                        let text=(*id).clone();
                        let target=Target::Server{base:list.base.clone(),model:text.clone()};
                        if i>0{panel=panel.child(divider(cx));}
                        panel=panel.child(row(text.clone(),"",h_flex().flex_row_dir(cx).gap_2().flex_wrap()
                            .child(button(format!("server-ask-{ix}"),"Ask…").disabled(offline)
                                .on_click(cx.listener(move|s,_,w,cx|{
                                    s.model_view.server.session=Some(Session::new(target.clone(),w,cx));
                                    s.scroll.set_offset(point(px(0.),px(0.)));
                                    cx.notify();
                                })))
                            .child(tool(("server-model",*ix),Glyph::Copy,"Copy model name")
                                .on_click(cx.listener(move|s,_,_,cx|{copy(text.clone(),cx);s.notice("Copied model name.",cx);}))),self.narrow,cx));
                    }
                    body.child(section(format!("{} reported at {}",count(list.ids.len(),"model","models"),list.at.format("%b %-d, %H:%M"))))
                        .child(caption(format!("{}/v1/models",list.base),cx))
                        .when_else(list.ids.is_empty(),|v|v.child(caption("Load a model in the other app, then list models again.",cx)),|v|v.child(tools))
                        .when(!rows.is_empty(),|v|v.child(panel))
                }
            };
        }
        page.child(body).into_any_element()
    }
}
