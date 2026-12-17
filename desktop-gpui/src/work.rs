use crate::{Workspace,Area,taskmarket::Tasks,ui::*};
use cloak_core::SecurityProfile;

pub struct Work{
    pub directory:Browse,
    pub archive:Browse,
    pub active_files:Browse,
    pub saved:Browse,
    pub working:Browse,
    pub removing:Option<String>,
    pub requests:crate::proposal::Proposals,
    pub providers:crate::providers::Providers,
    pub tasks:Tasks,
    pub bio:crate::bio::Bio,
    pub yukon:crate::yukon::Yukon,
    pub photos:crate::poidh::Photos,
    active:Option<(SecurityProfile,Task<()>)>,
}
impl Work{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{directory:Browse::new(w,cx),archive:Browse::new(w,cx),active_files:Browse::new(w,cx),
            providers:crate::providers::Providers::new(w,cx),bio:crate::bio::Bio::new(w,cx),yukon:crate::yukon::Yukon::new(w,cx),photos:crate::poidh::Photos::new(w,cx),tasks:Tasks::new(w,cx),active:None,saved:Browse::new(w,cx),working:Browse::new(w,cx),removing:None,requests:Default::default()}
    }
    pub fn busy(&self)->bool{self.active.is_some()}
    pub fn stop(&mut self){self.active=None;self.removing=None;}
}

use crate::inference::Pending;

impl Workspace{
    /// A new request, changing the privacy profile, or leaving the page closes the previous read.
    pub fn read_work<T:Send+'static>(&mut self,w:&mut Window,cx:&mut Context<Self>,
        read:impl Future<Output=Result<T,String>>+Send+'static,
        done:impl FnOnce(&mut Workspace,Result<T,String>,&mut Window,&mut Context<Workspace>)+'static){
        self.work.stop();
        let profile=self.desk.read(cx).prefs.effective();
        let job=crate::inference::runtime().spawn(read);
        let fetch=Pending(job.abort_handle());
        self.work.active=Some((profile,cx.spawn_in(w,async move|weak,cx|{
            let result=job.await.unwrap_or_else(|_|Err("The request ended before it returned a result.".into()));
            drop(fetch);
            let _=weak.update_in(cx,|s,w,cx|{
                s.work.active=None;
                if s.desk.read(cx).prefs.effective()==profile
                    && s.work_read_allowed(cx){
                    done(s,result,w,cx);
                }
                cx.notify();
            });
        })));
        cx.notify();
    }
    fn work_read_allowed(&self,cx:&App)->bool{
        let desk=self.desk.read(cx);
        match self.route.key.as_str(){
            "poidh"=>self.work.photos.policy(desk).is_some(),
            "bio"=>self.work.bio.connection.available(desk),
            "yukon"=>self.work.yukon.connection.available(desk),
            _=>true,
        }
    }
    pub fn sync_work(&mut self,cx:&mut Context<Self>){
        if self.route.area==Area::Work{
            self.sync_work_copies(cx);
            self.sync_copy_shelf(cx);
        }
        let profile=self.desk.read(cx).prefs.effective();
        if self.work.active.as_ref().is_some_and(|(before,_)|*before!=profile||!self.work_read_allowed(cx)){self.work.stop();}
    }
    pub fn work_page(&self,cx:&Context<Self>)->AnyElement{
        let content=match self.route.key.as_str(){
            "taskmarket"=>self.task_market(cx),
            "pearl"|"arkhai"|"imd"|"malibu"|"antseed"|"darkbloom"=>self.work_provider(cx),
            "poidh"=>self.poidh_page(cx),
            "bio"=>self.bio_page(cx),
            "yukon"=>self.yukon_page(cx),
            "overview"=>self.work_overview(cx),
            _=>stack().child(title(self.heading(cx))).child(self.link("read-guide","Read the guide",self.route.guide(),cx)),
        };
        page_scroll("work-page",&self.scroll,self.narrow,cx).child(content).into_any_element()
    }
}
#[derive(Default)]
pub struct Connection{
    pub via_tor:bool,
    pub message:Option<String>,
}
impl Connection{
    pub fn available(&self,d:&crate::Desk)->bool{
        d.prefs.effective()==SecurityProfile::PrivateCloud&&(!self.via_tor||d.cloud.tor.proxy().is_some())
    }
}
impl Workspace{
    pub fn work_connection(&self,c:&Connection,set:fn(&mut Work)->&mut Connection,cx:&Context<Self>)->Div{
        use gpui_kit::component::switch::Switch;
        let d=self.desk.read(cx);
        let allowed=d.prefs.effective()==SecurityProfile::PrivateCloud;
        let mut detail=h_flex().w_full().min_w_0().items_center().gap_2().flex_wrap().when(self.narrow,|v|v.flex_col().items_start().flex_nowrap())
            .child(Switch::new("public-tor").small().label("Use Tor").checked(c.via_tor)
                .on_change(cx.listener(move|s,&on,_,cx|{
                    s.work.stop();*set(&mut s.work)=Connection{via_tor:on,message:None};cx.notify();
                })));
        if !allowed{
            detail=detail.child(caption("Allow cloud to read public data.",cx)).child(self.link("work-allow","Settings",Area::Settings.home(),cx));
        }else if !c.available(d){
            detail=detail.child(caption("Connect to Tor to continue. Direct access is off.",cx));
        }else if self.work.busy(){
            detail=detail.child(caption("Reading public data…",cx)).child(button("work-cancel","Cancel")
                .on_click(cx.listener(|s,_,_,cx|{s.work.stop();cx.notify();})));
        }else{
            detail=detail.child(caption(if c.via_tor{"Reads through Tor"}else{"Direct public reads"},cx));
        }
        v_flex().w_full().gap_2().child(detail)
            .when_some(c.message.clone(),|v,msg|v.child(caption(msg,cx).text_color(cx.theme().danger)))
            .when(c.via_tor&&allowed,|v|v.child(self.tor_panel(cx)))
    }
}
