use super::{Intent,Options};
use crate::{Area,Desk,Workspace,voice::Audio,ui::*};
use gpui_kit::component::switch::Switch;
use serde::{Deserialize,Serialize};
use smol::channel::{Receiver,Sender,unbounded};
#[cfg(not(any(target_os="linux",windows)))]
use tokio::io::{AsyncBufReadExt,AsyncWriteExt,BufReader};

#[cfg(target_os="linux")]
mod linux;
#[cfg(target_os="linux")]
use linux::run;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::run;

#[derive(Clone, Deserialize)]
struct Event {
    state: String,
    #[serde(default)]
    text: String,
    #[cfg(any(target_os="linux", windows))]
    #[serde(skip)]
    trigger: Option<String>,
    #[cfg(any(target_os="linux", windows))]
    #[serde(skip)]
    binding: Option<(&'static str, bool, u32)>,
}

#[cfg(any(target_os="linux", windows))]
impl Event {
    fn new(state: &str, text: &str) -> Self {
        Self { state: state.into(), text: text.into(), trigger: None, binding: None }
    }
}

#[cfg(any(target_os="linux", windows))]
#[derive(Default)]
struct Desktop {
    tray: Option<bool>,
    bar: Option<String>,
    wheel: Option<String>,
}

#[cfg(any(target_os="linux", windows))]
impl Desktop {
    fn message(&self, p: &Options, state: State) -> (String, bool) {
        let mut messages = Vec::new();
        let mut retry = false;
        if p.menu {
            let msg = match self.tray {
                None => "Starting the tray menu…",
                Some(true) => if cfg!(windows) { "Notification icon active." } else { "Tray menu active." },
                Some(false) => {
                    retry = true;
                    if cfg!(windows) { "Windows couldn’t show the icon. Retry when Explorer is available." }
                    else { "No tray is active. Enable a tray in your desktop panel and retry." }
                }
            };
            messages.push(msg.to_owned());
        }
        if (p.shortcut || p.wheel) && state == State::Starting {
            messages.push("Waiting for desktop shortcuts…".into());
        } else if p.shortcut && p.wheel && self.bar.is_none() && self.wheel.is_none() {
            retry = true;
            messages.push("Both system shortcuts are unavailable. Ctrl+Shift+K still works in Cloak.".into());
        } else {
            for (enabled, name, trigger) in [
                (p.shortcut, "Quick Bar", &self.bar), (p.wheel, "Apps Wheel", &self.wheel),
            ] {
                if !enabled { continue; }
                if let Some(trigger) = trigger {
                    messages.push(format!("{trigger} opens {name}."));
                } else {
                    retry = true;
                    messages.push(format!("The {name} shortcut is unavailable."));
                }
            }
        }
        (messages.join(" "), retry)
    }
}

#[cfg(any(target_os="linux", windows))]
enum Entry {
    Item(String, Option<Event>),
    Divider,
}

#[cfg(any(target_os="linux", windows))]
impl Summary {
    fn keys(&self) -> (&'static str, bool, u32) {
        (self.key, self.wheel, self.attempt)
    }

    fn shortcut(&self, state: &str) -> Event {
        Event { binding: Some(self.keys()), ..Event::new(state, self.key) }
    }

    fn confirm(&self, events: &Sender<Event>, bar: Option<String>, wheel: Option<String>) {
        let busy = self.key != "none" && bar.is_none();
        let wheel_busy = self.wheel && wheel.is_none();
        for (state, trigger) in [
            (if wheel_busy { "wheelBusy" } else { "wheelReady" }, wheel),
            (if busy { "busy" } else { "ready" }, bar),
        ] {
            let _ = events.try_send(Event { trigger, ..self.shortcut(state) });
        }
    }

    // The menu receives activity and transient operation identifiers only.
    fn entries(&self) -> Vec<Entry> {
        let action = |title: &str, name: &str| Entry::Item(title.into(), Some(Event::new(name, "")));
        let model = if self.installing { "Installing" } else { self.model };
        let apps = if self.paused { "Paused" } else if self.server { "On" } else { "Off" };
        let mut rows = vec![
            Entry::Item(format!("Cloak Dev T  ·  {}", self.privacy), None),
            action(&format!("Local model  ·  {model}"), "models"),
            action(&format!("Tor  ·  {}", self.tor), "cloud"),
            action(&format!("Connected Apps  ·  {apps}"), "apps"),
        ];
        if !self.paused { rows.push(action("Pause Connected Apps", "pause")); }
        rows.extend([
            Entry::Divider,
            action("Open Cloak", "home"),
            action("Quick Bar", "quick"),
            action("New Local Chat", "new"),
            action("Apps Wheel", "wheel"),
            action("Private Inbox", "inbox"),
            action("Voice Notes", "voice"),
        ]);
        if let Some(id) = &self.reply {
            let label = if self.replies == 1 { "Show Active Reply".into() }
                else { format!("Show Latest of {} Replies", self.replies) };
            rows.extend([
                Entry::Divider,
                Entry::Item(label, Some(Event::new("show", id))),
                Entry::Item("Stop This Reply".into(), Some(Event::new("stop", id))),
            ]);
        }
        if let Some(id) = &self.audio {
            rows.push(Entry::Divider);
            if self.recording {
                rows.push(Entry::Item("Finish Dictation".into(), Some(Event::new("finish", id))));
            }
            rows.push(Entry::Item("Cancel Audio".into(), Some(Event::new("cancel", id))));
        }
        rows.extend([
            Entry::Divider,
            action("Settings…", "settings"),
            action("Quit Cloak Dev T", "quit"),
        ]);
        rows
    }
}


#[derive(Clone,Copy,Default,Serialize,Deserialize,PartialEq,Eq)]
pub enum Shortcut {
    #[default] ControlOptionK,
    OptionSpace,
    CommandShiftK,
}
impl Shortcut {
    fn name(self)->&'static str{match self{
        Self::ControlOptionK=>"controlOptionK",Self::OptionSpace=>"optionSpace",Self::CommandShiftK=>"commandShiftK"
    }}
    fn title(self)->&'static str{match self{
        Self::ControlOptionK=>if cfg!(target_os="macos"){"⌃⌥ K"}else{"Ctrl+Alt+K"},
        Self::OptionSpace=>if cfg!(target_os="macos"){"⌥ Space"}else{"Alt+Space"},
        Self::CommandShiftK=>if cfg!(target_os="macos"){"⇧⌘ K"}else{"Ctrl+Shift+K"}
    }}
}

#[derive(Clone,Serialize,PartialEq,Eq)]
struct Summary {
    menu:bool,key:&'static str,wheel:bool,attempt:u32,privacy:&'static str,replies:usize,
    reply:Option<String>,audio:Option<String>,recording:bool,server:bool,paused:bool,installing:bool,
    tor:&'static str,model:&'static str,
}

#[derive(Default,PartialEq,Eq,Clone,Copy)]
pub(super) enum State { #[default] Idle, Starting, Active, Busy, Failed }

pub(super) struct Service {
    output:Sender<Summary>,
    #[cfg(any(target_os="linux",windows))]
    desktop:Desktop,
    latest:Summary,
    _reader:Task<()>,
}

#[cfg(not(any(target_os="linux",windows)))]
async fn run(state:Receiver<Summary>,events:Sender<Event>)->anyhow::Result<()>{
    let mut helper=crate::audio::platform()?.arg("controls").stdin(std::process::Stdio::piped()).spawn()?;
    let mut input=helper.stdin.take().unwrap();
    let mut lines=BufReader::new(helper.stdout.take().unwrap()).lines();
    loop{
        tokio::select!{
            line=lines.next_line()=>{
                let Some(line)=line? else{break;};
                if events.try_send(serde_json::from_str(&line)?).is_err(){break;}
            }
            next=state.recv()=>{
                let Ok(next)=next else{break;};
                let mut bytes=serde_json::to_vec(&next)?;
                bytes.push(b'\n');
                input.write_all(&bytes).await?;
            }
        }
    }
    drop(input);
    if tokio::time::timeout(std::time::Duration::from_secs(1),helper.wait()).await.is_err(){
        let _=helper.kill().await;
    }
    Ok(())
}

impl Desk {
    pub fn retry_quick(&mut self){
        if self.quick.state==State::Failed{self.quick.state=State::Idle;}
    }
    pub fn keep_open(&self)->bool{
        #[cfg(not(any(target_os="linux",windows)))]
        use State::*;
        let options=&self.prefs.quick;
        #[cfg(any(target_os="linux",windows))]
        return self.quick.service.as_ref().is_some_and(|service| {
            let active = &service.desktop;
            (options.menu && active.tray == Some(true))
                || (options.shortcut && active.bar.is_some())
                || (options.wheel && active.wheel.is_some())
        });
        #[cfg(not(any(target_os="linux",windows)))]
        let open=self.quick.state==Starting || matches!(self.quick.state,Active|Busy)
            && (options.menu || options.shortcut && self.quick.state==Active || options.wheel&&!self.quick.wheel_busy);
        #[cfg(not(any(target_os="linux",windows)))]
        open
    }

    fn active_reply(&self)->Option<(&str,&str)>{
        self.chats.stops.keys().filter_map(|key|{
            let turn=self.chats.items.get(key)?.turns.last()?;
            Some((key.as_str(),turn))
        }).max_by_key(|(_,t)|t.when).map(|(key,t)|(key,t.id.as_str()))
    }

    fn controls_event(&mut self,event:Event,cx:&mut Context<Self>){
        #[cfg(any(target_os="linux",windows))]
        if let Some(service)=&mut self.quick.service {
            if event.binding.is_some_and(|request|request!=service.latest.keys()) {return;}
            match event.state.as_str() {
                "trayReady"|"trayMissing"=>{
                    if !service.latest.menu {return;}
                    service.desktop.tray=Some(event.state=="trayReady");
                    if !self.keep_open()&&cx.windows().is_empty(){self.launch(Intent::Visit(Some(Area::Settings.home())));}
                    cx.notify();
                    return;
                }
                "wheelReady"|"wheelBusy"=>{
                    service.desktop.wheel=event.trigger;
                    self.quick.wheel_busy=event.state=="wheelBusy";
                    // Both platforms send the bar result next, even if disabled.
                    return;
                }
                "ready"|"busy"=>{
                    service.desktop.bar=event.trigger;
                    self.quick.state=if event.state=="busy"{State::Busy}else{State::Active};
                    if !self.keep_open()&&cx.windows().is_empty(){self.launch(Intent::Visit(Some(Area::Settings.home())));}
                    cx.notify();
                    return;
                }
                _=>{}
            }
        }
        let token=event.text.as_str();
        match event.state.as_str(){
            #[cfg(not(any(target_os="linux",windows)))]
            "wheelReady"|"wheelBusy"=>{
                self.quick.wheel_busy=event.state=="wheelBusy";
                if !self.keep_open()&&cx.windows().is_empty(){self.launch(Intent::Visit(Some(Area::Settings.home())));}
                cx.notify();
            }
            #[cfg(not(any(target_os="linux",windows)))]
            "ready"|"busy"=>{
                if self.quick.service.as_ref().is_some_and(|s|s.latest.key==token){
                    let state=if event.state=="busy"{State::Busy}else{State::Active};
                    if self.quick.state!=state{
                        self.quick.state=state;
                        if !self.keep_open()&&cx.windows().is_empty(){self.launch(Intent::Visit(Some(Area::Settings.home())));}
                        cx.notify();
                    }
                }
            }
            "home"=>self.launch(Intent::Visit(None)),
            "quick"=>self.launch(Intent::Bar),
            "new"=>{let id=self.new_chat(cx);self.launch(Intent::Visit(Some(Area::Chat.at(id))));}
            "wheel"=>self.launch(Intent::Wheel),
            "wheelUp"=>self.launch(Intent::ReleaseWheel),
            "models"=>self.launch(Intent::Visit(Some(Area::Local.at("models")))),
            "apps"=>self.launch(Intent::Visit(Some(Area::Apps.home()))),
            "cloud"=>self.launch(Intent::Visit(Some(Area::Cloud.home()))),
            "pause"=>{self.adjust(cx,|opts|opts.pause_apps=true);}
            "settings"=>self.launch(Intent::Visit(Some(Area::Settings.home()))),
            "inbox"=>self.launch(Intent::Visit(Some(Area::Local.at("inbox")))),
            "voice"=>self.launch(Intent::Visit(Some(Area::Local.at("voice")))),
            "stop"|"show"=>{
                let key=self.chats.stops.keys().find(|key|self.chats.items.get(*key)
                    .and_then(|c|c.turns.last()).is_some_and(|t|t.id==token)).cloned();
                if let Some(id)=key{
                    if event.state=="stop"{self.stop_chat(&id,cx);}
                    else{self.launch(Intent::Visit(Some(Area::Chat.at(id))));}
                }
            }
            "finish"|"cancel" if matches!(&self.audio,Audio::Working(a) if a.id==token)=>{
                if event.state=="finish"{self.finish_dictation(cx);}
                else{self.audio=Audio::Idle;cx.notify();}
            }
            "quit"=>cx.quit(),
            _=>{}
        }
    }

    pub fn sync_controls(&mut self,cx:&mut Context<Self>){
        let options=&self.prefs.quick;
        if !cfg!(any(target_os="macos",target_os="linux",windows)) || self.copies.parent.is_some() || !(options.menu||options.shortcut||options.wheel) {
            self.quick.service=None;
            self.quick.state=State::Idle;
            self.quick.wheel_busy=false;
            return;
        }
        if self.quick.state==State::Failed{return;}
        let audio=match &self.audio{Audio::Working(job)=>Some(job),_=>None};
        let next=Summary{
            menu:options.menu,key:if options.shortcut{options.key.name()}else{"none"},
            privacy:self.prefs.network(),server:self.apps.running(),installing:self.catalog.active.is_some(),
            paused:self.prefs.pause_apps,wheel:options.wheel,attempt:self.quick.attempt,tor:self.cloud.tor.activity(),
            model:match self.engine.resident(){None=>"Idle",Some(info) if info.loaded_at.is_none()=>"Loading",Some(_)=>"Ready"},
            replies:self.chats.stops.len(),reply:self.active_reply().map(|(_,id)|id.to_owned()),
            audio:audio.map(|job|job.id.clone()),recording:audio.is_some_and(|job|job.live&&job.recording&&job.finish.is_some()),
        };
        if self.quick.service.as_ref().is_some_and(|s|s.latest==next){return;}
        if let Some(service)=&mut self.quick.service{
            if service.latest.key!=next.key||service.latest.wheel!=next.wheel||service.latest.attempt!=next.attempt{self.quick.state=State::Starting;}
            #[cfg(any(target_os="linux",windows))]
            {
                if service.latest.menu!=next.menu||service.latest.attempt!=next.attempt{service.desktop.tray=None;}
                if service.latest.keys()!=next.keys(){service.desktop.bar=None;service.desktop.wheel=None;}
            }
            let _=service.output.try_send(next.clone());
            service.latest=next;
            return;
        }
        let (output,input)=unbounded();
        let (tx,events)=unbounded();
        let _=output.try_send(next.clone());
        crate::inference::runtime().spawn(run(input,tx));
        let reader=cx.spawn(async move|weak,cx|{
            while let Ok(event)=events.recv().await{
                if weak.update(cx,|d,cx|d.controls_event(event,cx)).is_err(){return;}
            }
            let _=weak.update(cx,|d,cx|{
                d.quick.state=State::Failed;
                d.quick.service=None;
                if cx.windows().is_empty(){d.launch(Intent::Visit(Some(Area::Settings.home())));}
                cx.notify();
            });
        });
        self.quick.state=State::Starting;
        self.quick.service=Some(Service{output,latest:next,_reader:reader,
            #[cfg(any(target_os="linux",windows))] desktop:Desktop::default()});
    }
}

impl Workspace {
    pub fn quick_options(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let p=&d.prefs.quick;
        let launch=button("open-quick","Open Quick Bar").on_click(cx.listener(|s,_,_,cx|s.desk.read(cx).launch(Intent::Bar)));
        let shortcut=if cfg!(target_os="macos"){"⌘⇧K"}else{"Ctrl+Shift+K"};
        let mut body=panel(cx).child(row("Quick Bar",format!("{shortcut} in Cloak. Start a temporary chat or send a draft to Private Inbox."),launch,self.narrow,cx));
        if !cfg!(any(target_os="macos",target_os="linux",windows))||d.copies.parent.is_some(){return body;}
        let toggle=|id,label:&'static str,checked:bool,field:fn(&mut Options)->&mut bool|{
            Switch::new(id).small().checked(checked).accessibility_label(label)
                .on_change(cx.listener(move|s,&on,w,cx|s.change(w,cx,|p|*field(&mut p.quick)=on)))
        };
        let menu=if cfg!(windows){"Show in notification area"}else if cfg!(target_os="linux"){"Show in system tray"}else{"Show in menu bar"};
        let bar_hint=if cfg!(target_os="linux"){"Ask your desktop to assign a shortcut for Quick Bar. Confirm the key in the system dialog."}
            else{"Open Quick Bar from another app. Cloak stays available until you quit."};
        let wheel_hint=if cfg!(target_os="linux"){"Ask your desktop to assign Alt+Shift+Space for Apps Wheel."}
            else if cfg!(windows){"Press Alt+Shift+Space from another app while Cloak is running."}
            else{"Press ⌥⇧Space from another app while Cloak is running."};
        body=body.child(divider(cx)).child(row(menu,"Keep Cloak running when the last window closes. The menu shows activity without chat titles or messages.",
            toggle("quick-menu",menu,p.menu,|o|&mut o.menu),self.narrow,cx))
            .child(divider(cx)).child(row("System shortcut",bar_hint,
                toggle("quick-binding","System shortcut",p.shortcut,|o|&mut o.shortcut),self.narrow,cx));
        body=body.child(divider(cx)).child(row("Apps Wheel shortcut",wheel_hint,
            toggle("wheel-binding","Apps Wheel shortcut",p.wheel,|o|&mut o.wheel),self.narrow,cx));
        if p.shortcut&&!cfg!(target_os="linux"){
            body=body.child(h_flex().px_4().pb_2().flex_wrap().gap_2().children(
                [Shortcut::ControlOptionK,Shortcut::OptionSpace,Shortcut::CommandShiftK].into_iter().enumerate().map(|(i,key)|{
                    button(("quick-key",i),key.title()).selected(p.key==key).aria_selected(p.key==key)
                        .on_click(cx.listener(move|s,_,w,cx|s.change(w,cx,|p|p.quick.key=key)))
                })));
        }
        #[cfg(not(any(target_os="linux",windows)))]
        let msg=match d.quick.state{
            State::Busy if p.wheel&&d.quick.wheel_busy=>"Both shortcuts are unavailable. Retry after freeing them.",
            State::Busy=>"The Quick Bar shortcut is unavailable. Choose another or retry after freeing it.",
            State::Failed=>"Quick access stopped. Reopen the Mac app with its desktop helper or retry.",
            State::Starting=>"Starting quick access…",
            State::Active if p.wheel&&d.quick.wheel_busy=>"The Apps Wheel shortcut is unavailable. Retry after freeing it.",
            State::Active if p.wheel&&(p.menu||p.shortcut)=>"Quick access and the Apps Wheel shortcut are active.",
            State::Active if p.wheel=>"Apps Wheel shortcut is active.",
            State::Active if p.menu&&p.shortcut=>"Menu bar and system shortcut are active.",
            State::Active if p.shortcut=>"System shortcut is active.",
            State::Active=>"Menu bar is active.",
            State::Idle=>return body,
        };
        #[cfg(not(any(target_os="linux",windows)))]
        let retry=matches!(d.quick.state,State::Busy|State::Failed)||p.wheel&&d.quick.wheel_busy;
        #[cfg(any(target_os="linux",windows))]
        let (msg,retry)=match &d.quick.service {
            Some(service)=>service.desktop.message(p,d.quick.state),
            None if d.quick.state==State::Failed=>("Desktop controls stopped. Retry to reconnect.".to_owned(),true),
            None=>return body,
        };
        body.child(h_flex().w_full().min_w_0().px(px(16.)).pb_3().gap_2()
            .when_else(self.narrow,|r|r.flex_col().when_else(base::LayoutDirection::global(cx).is_rtl(),|r|r.items_end(),|r|r.items_start()),|r|r.flex_row_dir(cx))
            .child(caption(msg,cx).min_w_0().when_else(self.narrow,|c|c.w_full(),|c|c.flex_1()))
            .when(retry,|r|r.child(button("quick-retry","Retry").on_click(cx.listener(|s,_,_,cx|{
                s.desk.update(cx,|d,cx|{d.retry_quick();d.quick.attempt=d.quick.attempt.wrapping_add(1);cx.notify();});
            })))))
    }
}
