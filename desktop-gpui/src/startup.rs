use crate::{Area,Desk,Workspace,settings::Settings,ui::*};

#[cfg(target_os="macos")]
mod macos;
#[cfg(target_os="macos")]
use macos::status;
#[cfg(target_os="linux")]
mod linux;
#[cfg(target_os="linux")]
use linux::status;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::status;

#[derive(Default)]
pub enum Login{
    #[default]
    Unknown,
    Pending,
    Checked(Result<bool,String>),
}

// An initial pause is a session choice. Saving an unrelated preference must
// never turn it into a permanent change to the network or app policy.
#[derive(Clone,Copy,Default,PartialEq)]
pub struct Resume {network:bool,apps:bool}

impl Settings {
    pub fn pause(&mut self){
        self.resume.network|=!self.offline;
        self.resume.apps|=!self.pause_apps;
        self.offline=true;
        self.pause_apps=true;
    }
    pub fn changed_connections(&mut self){
        self.resume.network&=self.offline;
        self.resume.apps&=self.pause_apps;
    }
    pub fn paused(&self)->bool{self.resume.network||self.resume.apps}
    pub fn saved_connections(&mut self){
        self.offline&=!self.resume.network;
        self.pause_apps&=!self.resume.apps;
        self.resume=Resume::default();
    }
}

impl Desk{
    pub fn update_login(&mut self,change:Option<bool>,cx:&mut Context<Self>){
        if self.copies.parent.is_some()||matches!(self.login,Login::Pending){return;}
        self.login=Login::Pending;
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let result=smol::unblock(move||status(change)).await;
            let _=weak.update(cx,|d,cx|{d.login=Login::Checked(result);cx.notify();});
        }).detach();
    }
}

impl Workspace {
    pub fn sync_system_settings(&self,cx:&mut App){
        #[cfg(any(target_os="macos",windows))]
        if self.route.area==Area::Settings&&self.route.key=="notifications"{
            self.desk.update(cx,|d,cx|d.check_notices(cx));
        }
        if self.route.area==Area::Settings&&self.route.key=="general"{
            self.desk.update(cx,|d,cx|d.update_login(None,cx));
        }
    }

    pub fn startup_options(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let mut body=panel(cx);
        if d.copies.parent.is_none(){
            let (summary,label,change)=match &d.login{
                Login::Unknown=>("Check whether this copy of Cloak opens at login.","Check",None),
                Login::Pending=>("Checking the system setting…","Check",None),
                Login::Checked(Err(why))=>(why.as_str(),"Retry",None),
                Login::Checked(Ok(true))=>("Cloak opens when you sign in. Models still load on demand.","Turn off",Some(false)),
                Login::Checked(Ok(false))=>("Cloak stays closed until you open it.","Turn on",Some(true)),
            };
            let status=button("launch-login",label).disabled(matches!(d.login,Login::Pending))
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.update_login(change,cx))));
            body=body.child(row("Open at login",summary,status,self.narrow,cx)).child(divider(cx));
        }
        body=body.child(self.toggle("pause-launch","Start paused","Open with Strict offline on and connected apps paused. Your saved choices stay available.",
            |p|&mut p.start_paused,cx));
        if d.prefs.paused(){
            let mut saved=d.prefs.clone();
            saved.saved_connections();
            let note=format!("Restore {}. Connected apps will be {}. This won’t start the local API or Tor.",saved.network(),if saved.pause_apps{"paused"}else{"allowed"});
            body=body.child(divider(cx)).child(row("Paused for this session",note,
                button("resume-launch","Restore").on_click(cx.listener(|s,_,w,cx|s.change(w,cx,Settings::saved_connections))),self.narrow,cx));
        }
        body
    }
}
