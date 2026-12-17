use super::*;
use cloak_core::security_profile::SecurityProfile;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Action {
    Quick,Local,Cloud,Page(Area,&'static str),Profile(SecurityProfile),Pause(bool),Clipboard,Search
}

pub(super) struct Item {
    pub label:&'static str,
    pub detail:&'static str,
    pub glyph:Glyph,
    pub action:Action,
    pub available:bool,
    pub current:bool,
}
impl Item {
    fn make(label:&'static str,detail:&'static str,glyph:Glyph,action:Action)->Self{
        Self{label,detail,glyph,action,available:true,current:false}
    }
    fn page(area:Area,slug:&'static str,label:&'static str,detail:&'static str,glyph:Glyph)->Self{
        Self::make(label,detail,glyph,Action::Page(area,slug))
    }
    fn selected(mut self,on:bool)->Self{self.current=on;self}
    fn unless(mut self,disabled:bool,why:&'static str)->Self{
        if disabled{self.detail=why;self.available=false;}
        self
    }
    pub fn deliberate(&self)->bool{
        matches!(self.action,Action::Profile(_)|Action::Pause(_)|Action::Clipboard)
    }
}

pub(super) fn choices(area:Area,d:&Desk)->Vec<Item>{
    use Area::*;
    use SecurityProfile::*;
    use Item as I;
    let p=&d.prefs;
    let local=d.models.ready().next().is_some();
    let profile=|label,info,icon,mode|I::make(label,info,icon,Action::Profile(mode))
        .selected(p.effective()==mode).unless(p.offline,"Strict offline is on");
    match area{
        Chat=>vec![
            I::make("Quick Bar","Start or resume a temporary chat",Glyph::SquarePen,Action::Quick),
            I::make("Local chat",if local{"Ask the default model on this device"}else{"Choose a model before sending"},Glyph::Laptop,Action::Local),
            I::make("Cloud chat","Choose a provider and model",Glyph::Cloud,Action::Cloud)
                .unless(p.effective()==LocalOnly,"Cloud chats are paused in Settings"),
            I::page(Settings,"general","Settings","Connections, privacy and shortcuts",Glyph::Settings),
            I::make("Search","Find an app, a chat or a guide",Glyph::Search,Action::Search)
        ],
        Local=>vec![
            I::page(Local,"models","Models",if local{"Review models or compare answers"}else{"Import or install a local model"},Glyph::Cpu),
            I::page(Local,"files","Files","Search local folders and passages",Glyph::Files),
            I::page(Local,"notebooks","Notebooks","Write notes and run cells",Glyph::NotebookPen),
            I::page(Local,"voice","Voice","Record a note or import audio",Glyph::Mic),
            I::page(Local,"projects","Memory","Memory and project access",Glyph::FolderOpen),
        ],
        Cloud=>vec![
            I::page(Cloud,"providers","Providers","Compare prices, access and privacy",Glyph::Cloud),
            I::page(Apps,"apps","Apps","Connect tools and edit their rules",Glyph::Blocks),
            I::make(if p.pause_apps{"Resume apps"}else{"Pause apps"},if p.pause_apps{"Allow requests from connected apps"}else{"Stop requests from connected apps"},
                if p.pause_apps{Glyph::Play}else{Glyph::Pause},Action::Pause(!p.pause_apps)),
            I::page(Apps,"activity","Activity","Inspect recent connected app requests",Glyph::Activity),
            I::page(Settings,"status","Proofs","Status and verification",Glyph::ShieldCheck)
        ],
        Private=>vec![
            I::page(Private,"overview","Funds","Review wallets and activity",Glyph::Wallet),
            profile("Local only","Keep conversations on this device",Glyph::Laptop,LocalOnly),
            profile("Tor only","Limit cloud use to eligible Tor routes",Glyph::VenetianMask,AnonCloud),
            profile("Allow cloud","Allow configured cloud providers",Glyph::Cloud,PrivateCloud),
            I::make("Clipboard","Review a masked copy on this device",Glyph::ClipboardList,Action::Clipboard)
        ],
        Work|Regents=>{
            let (all,pins,defaults)=if area==Work{
                (I::page(Work,"overview","All Work","Browse services and saved work",Glyph::BriefcaseBusiness),&p.quick.work_pins,
                    ["taskmarket","yukon","poidh","pearl"])
            }else{
                (I::page(Regents,"gallery","Gallery","Browse all Regents apps",Glyph::LayoutGrid),&d.regents.pinned,
                    ["today","keyfleet","patchbay","mobile"])
            };
            let mut tabs=area.tabs().to_vec();
            tabs.retain(|t|!matches!(t.key,"overview"|"gallery"));
            tabs.sort_by_key(|t|(!pins.contains(t.key),defaults.iter().position(|s|*s==t.key).unwrap_or(defaults.len())));
            let mut items=vec![all];
            items.extend(tabs.iter().take(4).map(|t|{
                let pinned=pins.contains(t.key);
                let label=match t.key{"mobile"=>"Devices","arkhai"=>"Arkhai",_=>t.title};
                let info=match t.key{
                    "taskmarket"=>"Browse tasks and proposals","yukon"=>"Studies and leaderboards",
                    "poidh"=>"Photo bounties and evidence","pearl"=>"Models and residency",
                    "today"=>"Updates from your Regents apps","keyfleet"=>"Keys and device activity",
                    "patchbay"=>"Community and local drafts","mobile"=>"Phones and paired devices",
                    _ if pinned=>"Pinned to your shortcuts",
                    _=>"Open this app",
                };
                I::page(area,t.key,label,info,t.icon).selected(pinned)
            }));
            items
        }
        _=>unreachable!()
    }
}
impl Workspace{
    pub(super) fn from_wheel(&mut self,action:Action,w:&mut Window,cx:&mut Context<Self>){
        match action{
            Action::Quick if self.bar_open()=>self.chat.input.update(cx,|i,cx|i.focus(w,cx)),
            Action::Quick=>self.desk.read(cx).launch(Intent::Bar),
            Action::Local=>self.start_chat(w,cx),
            Action::Cloud=>{
                if self.desk.read(cx).prefs.effective()==SecurityProfile::LocalOnly{return;}
                self.start_chat(w,cx);
                self.select_destination(true,w,cx);
            }
            Action::Page(area,key)=>self.go(area.at(key),w,cx),
            Action::Profile(mode)=>{
                if self.desk.read(cx).prefs.offline{return;}
                self.change(w,cx,|p|p.profile=mode);
                self.notice(self.desk.read(cx).prefs.network(),cx);
            }
            Action::Pause(on)=>{
                self.change(w,cx,|p|p.pause_apps=on);
                self.notice(if on{"Connected apps paused."}else if self.desk.read(cx).apps.running(){"Connected apps resumed."}else{"Apps unpaused. The local server is still off."},cx);
            }
            Action::Clipboard=>self.review_clipboard(w,cx),
            Action::Search=>self.palette(w,cx)
        }
    }
}
