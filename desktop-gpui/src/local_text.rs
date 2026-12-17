//! Standalone local writing. No conversation history, profile, tools or network.
mod translation;
pub(crate) use translation::Translator;

use crate::{Desk,Workspace,files::Citation,inference::{Message,Request,Progress},ui::*};
use smol::channel::{Sender,unbounded};

impl Desk {
    pub fn local_default(&self)->String{
        if self.prefs.default_model.is_empty(){
            self.models.ready().next().map(|m|m.spec.id.clone()).unwrap_or_default()
        }else{self.prefs.default_model.clone()}
    }
}

#[derive(Default)]
pub struct Writing {
    pub text:String,
    pub status:String,
    pub model:String,
    pub finished:bool,
    task:u64,
    cancel:Option<Sender<()>>,
}

impl Writing {
    pub fn field(cx:&mut Context<Workspace>)->Entity<Self>{
        let entity=cx.new(|_|Self::default());
        cx.observe(&entity,|_,_,cx|cx.notify()).detach();
        entity
    }
    pub fn running(&self)->bool{self.cancel.is_some()}
    pub fn clear(&mut self,cx:&mut Context<Self>){
        if let Some(stop)=self.cancel.take(){let _=stop.try_send(());}
        *self=Self{task:self.task+1,..Default::default()};
        cx.notify();
    }
    pub fn begin(&mut self,desk:&Entity<Desk>,instruction:&str,text:String,checks:Vec<Citation>,cx:&mut Context<Self>){
        self.clear(cx);
        let d=desk.read(cx);
        let id=d.local_default();
        let Some(model)=d.models.choose(&id,false)else{self.status="Choose an installed local model in Models.".into();return;};
        self.status="Waiting for the local model…".into();
        self.model=d.models.label(&id);
        let (cancel,stop)=unbounded();
        self.cancel=Some(cancel);
        let (events,rx)=unbounded();
        let messages=vec![Message::new("system",instruction),Message::new("user",text)];
        d.engine.submit(Request{schema:None,messages,model,agent:None,checks,events,stop});
        let ticket=self.task;
        cx.spawn(async move|weak,cx|{
            while let Ok(event)=rx.recv().await{
                let more=weak.update(cx,|s,cx|{
                    if ticket!=s.task{return false;}
                    match event{
                        Progress::Activity(note)=>s.status=note,
                        Progress::Partial(text)=>{s.status="Writing…".into();s.text=text;}
                        Progress::Finished(answer)=>{
                            s.cancel=None;
                            match answer{
                                Ok(result)=>{
                                    s.text=result.text;
                                    s.finished=!result.limited;
                                    s.status=if result.limited{"Answer incomplete. Use a shorter input.".into()}else{"Complete".into()};
                                }
                                Err(e)=>{s.text.clear();s.status=e.to_string();}
                            }
                        }
                        _=>{}
                    }
                    cx.notify();
                    s.running()
                });
                if !matches!(more,Ok(true)){return;}
            }
            let _=weak.update(cx,|s,cx|{
                if ticket==s.task && s.running(){s.clear(cx);s.status="The local model stopped. Try again.".into();}
            });
        }).detach();
    }

    pub fn panel(job:&Entity<Self>,show_text:bool,cx:&Context<Workspace>)->Div {
        let s=job.read(cx);
        let cancel=job.clone();
        let label=if s.model.is_empty(){s.status.clone()}else{format!("{} · {}",s.model,s.status)};
        let mut body=v_flex().w_full().min_w_0().gap_2()
            .child(h_flex().flex_wrap().gap_2()
                .when(s.running(),|v|v.child(button("stop-writing","Stop").on_click(move|_,_,cx|cancel.update(cx,|s,cx|{s.clear(cx);s.status="Stopped.".into();}))))
                .child(LiveRegion::new("writing-progress",label).text_xs().min_w_0().text_color(cx.theme().muted_foreground)));
        if show_text&&!s.text.is_empty(){
            body=body.child(div().w_full().text_sm().line_height(rems(1.4)).child(gpui_kit::base::SelectableText::new("writing-output",s.text.clone())));
        }
        body
    }
}
