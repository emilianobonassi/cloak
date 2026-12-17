mod controls;
use crate::{Area,Desk,Route,Workspace,ui::*};
use serde::{Deserialize,Serialize};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum WindowRole { Main, PopOut, Bar }

#[derive(Clone,Default,Serialize,Deserialize,PartialEq,Eq)]
#[serde(default)]
pub struct Options {
    pub menu:bool,
    pub key:controls::Shortcut,
    pub shortcut:bool,
    pub wheel:bool,
    pub work_pins:std::collections::BTreeSet<String>,
}

#[derive(Default)]
pub struct Quick {
    pub current:Option<String>,
    pub wheel:Option<(AnyWindowHandle,std::rc::Weak<crate::wheel::Wheel>)>,
    state:controls::State,
    wheel_busy:bool,
    attempt:u32,
    service:Option<controls::Service>,
}

pub enum Intent {
    Files(Vec<std::path::PathBuf>),
    Pause,
    Visit(Option<Route>),
    Bar,
    Wheel,
    ReleaseWheel,
    PopOut(String),
    Continue(AnyWindowHandle,Route,Route),
}

impl Intent {
    pub fn visit(route:Option<Route>)->Self{
        match route{Some(r) if r==Area::Chat.at("quick")=>Self::Bar,r=>Self::Visit(r)}
    }
}

impl Desk {
    pub fn launch(&self,intent:Intent){let _=self.host.activate.try_send(intent);}

    pub fn quick_chat(&mut self,cx:&mut Context<Self>)->String {
        let id=self.new_chat(cx);
        let c=self.chats.items.get_mut(&id).unwrap();
        c.saved=false;
        c.preferences.separate=true;
        self.quick.current=Some(id.clone());
        id
    }
}

// Serialize activations, including the time GPUI needs to create a new window.
// Two fast links should land in the same conversation.
pub fn listen(desk:&Entity<Desk>,cx:&mut App){
    desk.update(cx,|d,cx|{
        d.sync_controls(cx);
        cx.observe_self(|d,cx|d.sync_controls(cx)).detach();
    });
    let queue=desk.read(cx).host.events.clone();
    let weak=desk.downgrade();
    cx.spawn(async move|cx|{
        while let Ok(intent)=queue.recv().await{
            let Some(desk)=weak.upgrade() else{break;};
            let task=cx.update(|cx|present(desk.clone(),intent,cx));
            if let Err(e)=task.await{
                eprintln!("Cloak couldn’t open the requested window. {e}");
            }
        }
    }).detach();
}

pub fn present(desk:Entity<Desk>,intent:Intent,cx:&mut App)->Task<Result<()>>{
    let wheel=matches!(&intent,Intent::Wheel);
    let mut incoming=None;
    let (role,route,from)=match intent{
        Intent::Pause=>{
            desk.update(cx,|d,cx|{
                if let crate::apps::Server::Starting{resume}=&mut d.apps.server{*resume=false;}
                d.adjust(cx,crate::settings::Settings::pause);
            });
            return Task::ready(Ok(()));
        }
        Intent::Files(files)=>{
            incoming=Some(files);
            (WindowRole::Main,Some(crate::opening::route()),None)
        }
        Intent::ReleaseWheel=>{
            let handle=desk.read(cx).quick.wheel.clone();
            if let Some((win,popup))=handle&&let Some(popup)=popup.upgrade(){
                let _=win.update(cx,|_,w,cx|popup.lift(w,cx));
            }
            return Task::ready(Ok(()));
        }
        Intent::Wheel=>(WindowRole::Main,None,None),
        Intent::Visit(r)=>(WindowRole::Main,r,None),
        Intent::Bar=>(WindowRole::Bar,None,None),
        Intent::PopOut(id)=>(WindowRole::PopOut,Some(Area::Chat.at(id)),None),
        Intent::Continue(from,source,r)=>(WindowRole::Main,Some(r),Some((from,source))),
    };
    let active=cx.active_window().map(|w|w.window_id());
    let mut destination=None;
    for window in cx.windows(){
        if from.as_ref().is_some_and(|(source,_)|*source==window){continue;}
        let Ok(Some((surface,same,view)))=window.read::<base::Root,_,_>(cx,|root,cx|{
            let view=root.read(cx).view().clone().downcast::<Workspace>().ok()?;
            let s=view.read(cx);
            if s.desk!=desk || (incoming.is_some()&&s.incoming.reading()){return None;}
            let same=route.as_ref().is_none_or(|r|s.route==*r||(r.area==Area::Chat&&r.key.is_empty()&&s.route.area==Area::Chat));
            Some((s.surface,same,view))
        })else{continue};
        let eligible=match role {
            WindowRole::Main=>surface==WindowRole::Main || (surface==WindowRole::PopOut&&same&&route.is_some()&&from.is_none()),
            WindowRole::PopOut=>surface==role&&same,
            WindowRole::Bar=>surface==role,
        };
        if !eligible{continue;}
        if (!same||incoming.is_some())&&window.update(cx,|_,w,cx|w.has_active_dialog(cx)).unwrap_or(true){continue;}
        let rank=(same,surface==role,Some(window.window_id())==active);
        if destination.as_ref().is_none_or(|(best,_,_)|rank>*best){destination=Some((rank,window,view));}
    }
    cx.activate(true);
    let continuation=from.zip(route.clone());
    let task=if let Some(((same,_,_),window,view))=destination{
        let result=window.update(cx,|_,win,cx|{
            win.activate_window();
            view.update(cx,|s,cx|{
                if !same&&let Some(route)=route{s.go(route,win,cx);}
                else if s.route.area==Area::Chat&&!win.has_active_dialog(cx){s.chat.input.update(cx,|i,cx|i.focus(win,cx));}
            });
        });
        Task::ready(result.map(|_|(window,view)))
    }else{
        let route=if role==WindowRole::Bar{
            let id=desk.update(cx,|d,cx|{
                d.quick.current.clone().filter(|id|d.chats.items.get(id).is_some_and(|c|!c.deleting))
                    .unwrap_or_else(||d.quick_chat(cx))
            });
            Area::Chat.at(id)
        }else{route.unwrap_or_else(||Area::Chat.home())};
        crate::open(desk.clone(),route,role,cx)
    };
    cx.spawn(async move|cx|{
        let (window,view)=task.await?;
        if let Some(paths)=incoming{window.update(cx,|_,w,cx|view.update(cx,|s,cx|s.receive_files(paths,w,cx)))?;}
        if wheel{let _=window.update(cx,|_,w,cx|{if !w.has_active_dialog(cx){view.update(cx,|s,cx|s.wheel(w,cx));}});}
        if let Some(((from,source),route))=continuation{
            let _=from.update(cx,|root,w,cx|{
                let Some(view)=root.downcast::<base::Root>().ok().and_then(|r|r.read(cx).view().clone().downcast::<Workspace>().ok())else{return;};
                if w.has_active_dialog(cx){return;}
                let s=view.read(cx);
                if s.route!=source{return;}
                if s.surface==WindowRole::Bar&&s.route==route{
                    desk.update(cx,|d,_|{if d.quick.current.as_deref()==Some(&route.key){d.quick.current=None;}});
                }
                w.remove_window();
            });
            let _=window.update(cx,|_,w,_|w.activate_window());
        }
        Ok(())
    })
}

impl Workspace {
    pub fn bar_open(&self)->bool{self.surface==WindowRole::Bar}

    pub fn expand_chat(&self,w:&mut Window,cx:&App){
        self.desk.read(cx).launch(Intent::Continue(w.window_handle(),self.route.clone(),self.route.clone()));
    }

    pub fn pop_out(&self,w:&mut Window,cx:&App){
        if self.route.area!=Area::Chat||self.chat.id.is_empty(){return;}
        if self.surface==WindowRole::Main{self.desk.read(cx).launch(Intent::PopOut(self.chat.id.clone()));}
        else{self.expand_chat(w,cx);}
    }

    pub fn bar_header(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let chat=d.chats.items.get(&self.chat.id);
        let info=chat.map_or("",|c|if c.mode==crate::chat::Mode::Agent{"Agent · Project access"}else if c.route.is_some(){"Cloud · Review required"}else if c.preferences.separate{"On this device · No profile"}else{"On this device"});
        let open=if self.narrow{tool("expand-quick",Glyph::Maximize2,"Open in Chat")}else{button("expand-quick","Open in Chat").icon(Glyph::Maximize2)};
        h_flex().w_full().flex_row_dir(cx).flex_shrink_0().px(px(12.)).h(px(48.)).gap(px(6.))
            .when(!self.narrow,|r|r.child(crown(20.,cx)))
            .child(div().flex_1().min_w_0().child(div().text_sm().font_semibold().truncate().child(
                if self.narrow{chat.map_or("Quick Bar",|c|c.storage())}else{"Quick Bar"})))
            .when(!self.narrow,|r|r.child(caption(info,cx).min_w_0().truncate()))
            .child(tool("quick-new",Glyph::SquarePen,"New temporary chat").on_click(cx.listener(|s,_,w,cx|s.start_chat(w,cx))))
            .child(open.on_click(cx.listener(|s,_,w,cx|s.expand_chat(w,cx))))
            .child(tool("quick-close",Glyph::X,"Dismiss Quick Bar").on_click(|_,w,_|w.remove_window()))
    }
}
impl Workspace{
    pub fn dictating_here(&self,cx:&App)->bool{
        matches!(&self.desk.read(cx).audio,crate::voice::Audio::Working(job) if job.live&&job.target.as_ref()==Some(&self.chat.id))
    }
    pub fn quick_note(&self,w:&mut Window,cx:&mut Context<Self>){
        if let Some(chat)=self.desk.read(cx).chats.items.get(&self.chat.id){
            let text=chat.draft.trim().to_owned();
            self.note_editor(crate::inbox::draft(cloak_core::PrivateInboxSource::Note,brief(&text,54),text,Some("Quick Bar".into())),false,w,cx);
        }
    }
}
impl Workspace {
    pub fn bind_quick(&self,w:&mut Window,cx:&mut Context<Self>){
        let owner=cx.weak_entity();
        let handle=w.window_handle();
        let keys=cx.intercept_keystrokes(move|event,w,cx|{
            if w.window_handle()!=handle || event.keystroke.key!="escape"||event.keystroke.modifiers.modified()||w.has_active_dialog(cx){return;}
            let _=owner.update(cx,|s,cx|{
                if s.chat.mention.is_some()||s.chat.input.read(cx).is_composing(){return;}
                cx.stop_propagation();
                w.remove_window();
            });
        });
        cx.on_release(move |s,cx|{
            drop(keys);
            s.leave_dictation(cx);
        }).detach();
    }

    pub fn leave_dictation(&self,cx:&mut App){
        if self.bar_open() && self.desk.read(cx).quick.current.as_deref()==Some(&self.chat.id){
            self.desk.update(cx,|d,cx|{
                if matches!(&d.audio,crate::voice::Audio::Working(job) if job.live && job.target.as_ref()==Some(&self.chat.id)){
                    d.audio=crate::voice::Audio::Idle;
                    cx.notify();
                }
            });
        }
    }
}
