use super::*;
use gpui_kit::component::clipboard::Clipboard;
use crate::inference::{LocalModel,Message,Progress as Update,Request,Usage};
use gpui_kit::component::input::{Textarea,TextareaState};
use smol::channel::{Receiver,Sender,bounded,unbounded};
use std::{collections::VecDeque,time::Instant};

#[derive(Clone,PartialEq)]
pub(super) struct Variant {
    pub id:String, adapter:bool,
    pin:Option<(String,crate::inference::ModelProfile)>,
}

impl Variant{
    pub fn new(id:&str,adapter:bool)->Self{Self{id:id.into(),adapter,pin:None}}
    pub(super) fn pinned(id:&str,key:&str,profile:crate::inference::ModelProfile)->Self{
        Self{id:id.into(),adapter:false,pin:Some((key.into(),profile))}
    }
    fn name(&self,d:&Desk)->String{
        let name=d.models.get(&self.id).map_or_else(||self.id.clone(),|model|display(model));
        if self.pin.is_some(){format!("{name} · Pinned")}else if self.adapter{format!("{name} · Adapter")}else{name}
    }
    fn unavailable(&self,d:&Desk)->&'static str{
        d.models.folder_issue(&self.id).unwrap_or(if self.pin.is_some(){
            "The pin changed or needs verification. Review the pin to compare again."
        }else{"Review the selected files and runtime before asking again."})
    }
    fn matches(&self,model:&LocalModel,d:&Desk)->bool{
        self.model(d).is_some_and(|current|current.same_source(model)&&current.revision()==model.revision()&&current.profile==model.profile)
    }
    fn model(&self,d:&Desk)->Option<LocalModel>{
        let base=d.models.choose(&self.id,self.adapter)?;
        let Some((id,profile))=&self.pin else{return Some(base);};
        let pins=&d.catalog.pins;
        let model=d.pin_checked(pins.get(id)?)?;
        if model!=self.id || d.pin_profile(model,pins.profile(id)?).ok()?.as_ref()!=Some(profile){return None;}
        base.with_profile(Some(profile)).ok()
    }
}

enum Stage {
    Waiting,
    Running(String),
    Answered{reported:String,usage:Usage,seconds:f64,limited:bool},
    Failed(String),
    Stopped,
    Skipped,
}

struct Reply {
    model:LocalModel,
    text:String,
    stage:Stage,
}

struct Run {
    question:String,
    when:chrono::DateTime<chrono::Local>,
    replies:Vec<Reply>,
}

fn answer_details(usage:&Usage,seconds:f64,limited:bool)->String{
    let state=if limited{"Reached the output limit"}else{"Complete"};
    let mut stats=format!("{state} · {seconds:.1} s");
    if usage.prompt_tokens!=0||usage.completion_tokens!=0{
        stats+=&format!(" · {} in · {} out",count(usage.prompt_tokens as usize,"token","tokens"),count(usage.completion_tokens as usize,"token","tokens"));
    }
    stats
}

impl Reply{
    fn status(&self)->String{
        match &self.stage{
            Stage::Waiting=>"Waiting for the local engine".into(),
            Stage::Running(note)=>note.clone(),
            Stage::Skipped=>"Skipped · Stopped before this model started".into(),
            Stage::Stopped if self.text.is_empty()=>"Stopped".into(),
            Stage::Stopped=>"Stopped · Partial reply".into(),
            Stage::Failed(message)=>format!("Failed · {message}{}",if self.text.is_empty(){""}else{" · Partial reply"}),
            Stage::Answered{reported,usage,seconds,limited}=>{
                let model=if reported.is_empty(){"Model name unavailable".into()}else{format!("Reported · {reported}")};
                format!("{model}\n{}",answer_details(usage,*seconds,*limited))
            }
        }
    }
    fn settings(&self)->String{
        self.model.profile.as_ref().map_or_else(||format!("Defaults · {} context tokens",number(self.model.context() as usize)),|p|format!("Pinned · {}",p.summary()))
    }
}

impl Run {
    fn report(&self)->String{
        let mut text=format!("# Local model replies · {}\n\n{}\n",self.when.to_rfc3339(),self.question);
        for reply in &self.replies{
            let m=&reply.model;
            text+=&format!("\n## {} · {}\nRevision · {}\n{}\n",m.id(),m.worker_name(),m.revision(),reply.settings());
            if let Some(adapter)=m.adapter_id(){text+=&format!("Adapter · {adapter}\n");}
            text+=&format!("{}\n\n{}\n",reply.status(),reply.text);
        }
        text
    }
}

pub(super) struct Trial {
    prompt:Entity<TextareaState>,
    running:Option<Task<()>>,
    runs:VecDeque<Run>,
    selected:usize,
}

impl Trial {
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self {
        let prompt=cx.new(|cx|TextareaState::new(w,cx).auto_grow(2,8).placeholder("Ask a question"));
        cx.subscribe(&prompt,|_,_,event,cx|if matches!(event,InputEvent::Change){cx.notify();}).detach();
        Self{prompt,running:None,runs:VecDeque::new(),selected:0}
    }

    pub fn stop(&mut self){
        self.running=None;
        if let Some(run)=self.runs.front_mut(){
            for reply in &mut run.replies{
                match reply.stage{
                    Stage::Waiting=>reply.stage=Stage::Skipped,
                    Stage::Running(_)=>reply.stage=Stage::Stopped,
                    _=>{}
                }
            }
        }
    }

    fn current(&self)->Option<&Run>{self.runs.get(self.selected)}

    fn clear(&mut self,w:&mut Window,cx:&mut Context<Workspace>){
        self.stop();
        self.runs.clear();
        self.selected=0;
        self.prompt.update(cx,|field,cx|field.set_value("",w,cx));
    }
}

impl Workspace {
    pub(super) fn try_model(&self,p:&Package,cx:&Context<Self>)->Button{
        let selection=Variant::new(&p.model.spec.id,p.adapter);
        button(if p.adapter{"trial-adapter"}else{"trial-model"},"Try locally").on_click(cx.listener(move|s,_,w,cx|{
            s.select_models(vec![selection.clone()],true,w,cx);
        }))
    }

    pub(super) fn select_models(&mut self,choices:Vec<Variant>,open:bool,w:&mut Window,cx:&mut Context<Self>){
        if self.model_view.compare!=choices{
            if choices.is_empty(){self.model_view.trial.clear(w,cx);}else{self.model_view.trial.stop();}
            self.model_view.compare=choices;
        }
        if open{
            self.go(Area::Local.at("models").detail("compare"),w,cx);
        }
        cx.notify();
    }

    pub(super) fn comparison_strip(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let choices=&self.model_view.compare;
        let names=choices.iter().map(|c|c.name(d)).collect::<Vec<_>>().join("  ·  ");
        panel(cx).p_4().gap_2()
            .child(section(names))
            .when(choices.len()==1,|v|v.child(caption("Choose one more model for a side-by-side comparison.",cx)))
            .child(h_flex().flex_wrap().gap_2()
                .child(self.link("open-comparison",if choices.len()==1{"Review model"}else{"Compare models"},Area::Local.at("models").detail("compare"),cx).primary())
                .child(button("clear-compare","Clear").on_click(cx.listener(|s,_,w,cx|s.select_models(Vec::new(),false,w,cx)))))
    }

    fn start_trial(&mut self,cx:&mut Context<Self>){
        let trial=&mut self.model_view.trial;
        let question=trial.prompt.read(cx).value().trim().to_owned();
        if trial.running.is_some()||question.is_empty(){return;}
        let d=self.desk.read(cx);
        let Some(models)=self.model_view.compare.iter().map(|c|c.model(d)).collect::<Option<Vec<_>>>() else{
            self.notice("The selected files or runtime changed. Review the model details first.",cx);return;
        };
        let n=models.len();
        trial.selected=0;
        trial.runs.truncate(7);
        trial.runs.push_front(Run{question,when:chrono::Local::now(),replies:models.into_iter().map(|model|Reply{model,text:String::new(),stage:Stage::Waiting}).collect()});
        self.reading.remove("model-question");
        for i in 0..n {self.reading.remove(&format!("model-answer-{i}"));}
        // The shared queue admits one local request at a time. Closing this task
        // drops the active stop sender and prevents submission of the next model.
        trial.running=Some(cx.spawn(async move|weak,cx|{
            for index in 0..n {
                let Ok(job)=weak.update(cx,|s,cx|s.submit_trial(index,cx)) else{return;};
                let Some((events,alive))=job else{continue;};
                let started=Instant::now();
                loop{
                    let event=events.recv().await.unwrap_or_else(|_|Update::Finished(Err(anyhow::anyhow!("The local worker disconnected."))));
                    let finished=matches!(event,Update::Finished(_));
                    if weak.update(cx,|s,cx|{
                        let Some(reply)=s.model_view.trial.runs.front_mut().and_then(|r|r.replies.get_mut(index)) else{return;};
                        match event{
                            Update::Activity(note)=>reply.stage=Stage::Running(note),
                            Update::Partial(text)=>{reply.text=text;reply.stage=Stage::Running("Writing".into());}
                            Update::Finished(Ok(answer))=>{
                                reply.text=answer.text;
                                reply.stage=Stage::Answered{reported:answer.reported,usage:answer.usage,seconds:started.elapsed().as_secs_f64(),limited:answer.limited};
                            }
                            Update::Finished(Err(error))=>reply.stage=Stage::Failed(error.to_string()),
                            _=>{}
                        }
                        cx.notify();
                    }).is_err(){return;}
                    if finished{break;}
                }
                drop(alive);
            }
            let _=weak.update(cx,|s,cx|{s.model_view.trial.running=None;cx.notify();});
        }));
        cx.notify();
    }

    fn submit_trial(&mut self,index:usize,cx:&mut Context<Self>)->Option<(Receiver<Update>,Sender<()>)>{
        let d=self.desk.read(cx);
        let run=self.model_view.trial.runs.front_mut()?;
        let reply=run.replies.get_mut(index)?;
        let choice=self.model_view.compare.get(index)?;
        if !choice.matches(&reply.model,d){
            reply.stage=Stage::Failed(choice.unavailable(d).into());cx.notify();return None;
        }
        let (alive,stop)=bounded(1);
        let (events,receiver)=unbounded();
        reply.stage=Stage::Running("Waiting for the local engine".into());
        d.engine.submit(Request{
            model:reply.model.clone(),messages:vec![Message::new("user",run.question.clone())],
            agent:None,checks:Vec::new(),schema:None,events,stop,
        });
        cx.notify();
        Some((receiver,alive))
    }
}

impl Workspace {
    pub(super) fn model_trial_page(&self,cx:&Context<Self>)->AnyElement{
        let page=page_scroll("model-trial",&self.scroll,self.narrow,cx);
        let d=self.desk.read(cx);
        let choices=&self.model_view.compare;
        let trial=&self.model_view.trial;
        let running=trial.running.is_some();
        let pair=choices.len()==2;
        let missing=choices.iter().find(|choice|choice.model(d).is_none());
        let ready=missing.is_none();
        let mut body=stack().gap_3().child(h_flex().flex_row_dir(cx).justify_flex_start().flex_wrap().gap_2()
            .child(self.link("trial-library","All models",Area::Local.at("models"),cx).ghost().icon(chevron(false,cx))))
            .child(title(if pair{"Compare models"}else{"Try locally"}));
        if choices.is_empty(){return page.child(body.child(caption("Choose one or two models from the library.",cx))).into_any_element();}
        let prompt=trial.prompt.read(cx).value();
        if let Some(choice)=missing{
            let (name,key)=if choice.pin.is_some(){("Review pin","pins")}else{("Details",choice.id.as_str())};
            body=body.child(row(choice.name(d),choice.unavailable(d),
                self.link("trial-review",name,Area::Local.at("models").detail(key),cx),self.narrow,cx));
        }
        if ready||!trial.runs.is_empty()||!prompt.is_empty(){
            let names=choices.iter().map(|m|m.name(d)).collect::<Vec<_>>().join("  ·  ");
            let mut input=panel(cx).p_4().gap_2()
                .child(section(names))
                .child(caption(if pair{"One question, one model at a time. No history, profile or files are sent."}else{"A separate local reply without chat history, profile or files."},cx))
                .child(Textarea::new(&trial.prompt).accessibility_id("trial-prompt").aria_label("Local question").readonly(running));
            if running{
                input=input.child(h_flex().child(button("trial-stop","Stop").on_click(cx.listener(|s,_,_,cx|{
                    s.model_view.trial.stop();cx.notify();
                }))));
            }else{
                input=input.child(h_flex().flex_wrap().gap_2()
                    .child(button("trial-run",if pair{"Ask both"}else{"Ask locally"}).primary().disabled(!ready||prompt.trim().is_empty())
                        .on_click(cx.listener(|s,_,_,cx|s.start_trial(cx))))
                    .when(!prompt.is_empty()||!trial.runs.is_empty(),|v|v
                        .child(button("trial-clear","Clear all").on_click(cx.listener(|s,_,w,cx|{
                            s.model_view.trial.clear(w,cx);
                            cx.notify();
                        })))));
            }
            body=body.child(input.child(caption("The last 8 trials stay in this window. Leaving stops the current run. Clear all removes the questions and replies.",cx)));
        }
        if let Some(run)=trial.current(){
            let total=trial.runs.len();
            let at=trial.selected;
            let mut tools=actions(cx);
            if !running{
                if total>1{
                    for (id,label,next) in [("trial-older","Older",(at+1).min(total-1)),("trial-newer","Newer",at.saturating_sub(1))]{
                        tools=tools.child(button(id,label).disabled(next==at)
                            .on_click(cx.listener(move|s,_,_,cx|{
                                s.model_view.trial.selected=next;
                                s.reading.remove("model-question");
                                for i in 0..2{s.reading.remove(&format!("model-answer-{i}"));}
                                cx.notify();
                            })));
                    }
                }
                tools=tools.child(self.copy_trial(run,None,cx).label("Copy report")
                    .tooltip("Include the question, settings, outcomes and any partial replies"))
                    .child(button("save-trial-report","Save report…").on_click(cx.listener(|s,_,_,cx|{
                        if let Some(run)=s.model_view.trial.current(){s.save_export("Local model replies.md",run.report().into_bytes(),cx);}
                    })));
            }
            body=body.child(h_flex().flex_row_dir(cx).flex_wrap().gap_2().justify_between()
                .child(section(format!("Trial {} of {total} · {}",total-at,run.when.format("%H:%M:%S")))).child(tools))
                .when(choices.len()!=run.replies.len()||choices.iter().zip(&run.replies).any(|(choice,reply)|!choice.matches(&reply.model,d)),
                    |v|v.child(caption("Earlier selection · These replies used the settings shown with each model.",cx)))
                .when(run.question!=prompt.trim(),|v|v.child(panel(cx).p_4().gap_2().child(section("Earlier question"))
                    .child(self.text_sections("model-question",&run.question,cx))))
                .child(columns(self.narrow,cx,run.replies.iter().enumerate().map(|(index,response)|self.trial_response(run,index,response,cx))))
                .child(caption("Elapsed time includes queue and loading time. It can vary between runs.",cx));
        }
        body=body.child(section("Selection"))
            .child(columns(self.narrow,cx,choices.iter().enumerate().map(|(index,choice)|self.trial_card(index,choice,cx))))
            .child(self.memory_panel(cx));
        page.child(body).into_any_element()
    }

    fn trial_card(&self,index:usize,choice:&Variant,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let mut card=panel(cx).gap_2().p_4().child(section(choice.name(d)));
        let Some(item)=d.models.get(&choice.id) else{return card.child(caption("This model is no longer in the catalog.",cx));};
        let spec=&item.spec;
        let size_on_disk=spec.total_bytes+if choice.adapter{spec.unfiltered_lora.as_ref().map_or(0,|a|a.file.size)}else{0};
        let status=if choice.pin.is_some()&&choice.model(d).is_none(){"Review pin"}
            else if choice.adapter&&choice.model(d).is_none(){"Adapter unavailable"}else{ready_label(d,item)};
        card=card.child(caption(format!("{status} · {} · {}",spec.engine,spec.license),cx));
        for (label,value) in [
            ("Storage",size(size_on_disk)),
            ("Memory estimate",format!("{} GiB",spec.memory_gib)),
            ("Context",count(choice.pin.as_ref().map_or(spec.context_tokens,|(_,p)|p.context_tokens) as usize,"token","tokens")),
            ("Inputs",if spec.has_mmproj{"Text and images".to_string()}else{"Text".to_string()})
        ]{
            card=card.child(h_flex().flex_row_dir(cx).w_full().flex_wrap().justify_between().gap_1()
                .child(caption(label,cx).min_w_0().max_w_full())
                .child(div().min_w_0().max_w_full().text_sm().child(value)));
        }
        if let Some(cap)=d.engine.memory.snapshot().memory_budget_bytes&&spec.memory_gib>gib(cap){
            card=card.child(caption(format!("Above the estimated {:.1} GiB model budget.",gib(cap)),cx));
        }
        if let Some((_,p))=&choice.pin{
            card=card.child(caption(p.summary(),cx))
                .child(self.link(("trial-pin",index),"Pinned models",Area::Local.at("models").detail("pins"),cx));
        }
        let mut controls=h_flex().flex_row_dir(cx).justify_flex_start().gap_2().flex_wrap().child(self.link(("trial-source",index),"Details",Area::Local.at("models").detail(choice.id.clone()),cx));
        let busy=self.model_view.trial.running.is_some();
        if choice.model(d).is_some(){
            let current=choice.clone();
            controls=controls.child(button(("trial-chat",index),"New chat").disabled(busy)
                .on_click(cx.listener(move|s,_,w,cx|{
                    if let Some(model)=current.model(s.desk.read(cx)){
                        s.start_model_chat(&current.id,current.adapter,w,cx);
                        if model.profile.is_some(){s.edit_current(false,cx,|c|c.model_profile=model.profile);}
                    }
                })));
        }
        if self.model_view.compare.len()==2{
            let current=choice.clone();
            controls=controls.child(button(("try-single",index),"Keep this one").disabled(busy).on_click(cx.listener(move|s,_,w,cx|{
                s.select_models(vec![current.clone()],false,w,cx);
                s.scroll.set_offset(point(px(0.),px(0.)));
            })));
        }else{
            controls=controls.child(self.link("trial-add","Add model",Area::Local.at("models"),cx).disabled(busy));
        }
        if choice.pin.is_none()&&let Some(adapter)=&spec.unfiltered_lora&&d.models.choose(&choice.id,true).is_some(){
            let other=Variant::new(&choice.id,!choice.adapter);
            if !self.model_view.compare.contains(&other){
                controls=controls.child(button(("trial-toggle",index),if choice.adapter{"Base only"}else{"Use adapter"}).disabled(busy)
                    .on_click(cx.listener(move|s,_,w,cx|{
                        let mut choices=s.model_view.compare.clone();
                        choices[index]=other.clone();
                        s.select_models(choices,false,w,cx);
                    })));
            }
            if choice.adapter{card=card.child(caption(format!("Adapter · {}",adapter.id),cx));}
        }
        card.when(!self.narrow,|card|card.child(div().flex_grow(1.))).child(controls)
    }

    fn copy_trial(&self,run:&Run,index:Option<usize>,cx:&Context<Self>)->Clipboard{
        let window=cx.entity();
        let id=match index{None=>"copy-trial-report",Some(0)=>"copy-first-reply",Some(_)=>"copy-second-reply"};
        Clipboard::new((id,run.when.timestamp_micros() as usize)).small().value_fn(move|_,cx|{
            let trial=&window.read(cx).model_view.trial;
            trial.current().map(|r|match index{
                None=>r.report(),
                Some(i)=>r.replies.get(i).map(|reply|reply.text.clone()).unwrap_or_default(),
            }).unwrap_or_default().into()
        })
    }

    fn trial_response(&self,run:&Run,index:usize,reply:&Reply,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let model=&reply.model;
        let variant=Variant::new(model.id(),model.adapter().is_some());
        let header=h_flex().w_full().min_w_0().flex_row_dir(cx).gap_2().items_start()
            .child(section(variant.name(d)).flex_1().min_w_0())
            .when(!reply.text.is_empty()&&!matches!(reply.stage,Stage::Running(_)),|v|v
                .child(self.copy_trial(run,Some(index),cx).accessibility_label("Copy reply").tooltip("Copy reply")));
        let mut card=panel(cx).p_4().gap_2().child(header).child(caption(runtime_details(model,d),cx));
        card=card.child(caption(reply.settings(),cx)).child(caption(reply.status(),cx));
        if !reply.text.is_empty(){
            card=card.child(divider(cx).mx_0()).child(self.text_sections(&format!("model-answer-{index}"),&reply.text,cx));
        }
        card
    }
}
