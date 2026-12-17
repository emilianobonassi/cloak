use crate::{Area,Desk,Route,Workspace,ui::*};
use serde::{Deserialize, Serialize};
use std::{fs,path::Path};

mod local;
mod connections;

// A tab in the normal shell keeps the sidebar, shortcuts and offline guide
// usable throughout setup. A bookmark contains no model, path or user text.
#[derive(Clone,Default,Serialize,Deserialize,PartialEq,Eq)]
#[serde(default)]
pub struct Progress {
    pending:bool,
    resume:Option<String>,
}

impl Progress {
    pub fn fresh(root:&Path)->Self {
        // A first launch creates the lock, mailbox and empty permissions folder
        // even if the app quits before the user makes a choice.
        let pending=fs::read_dir(root).is_ok_and(|mut entries|entries.all(|entry|{
            entry.is_ok_and(|e|match e.file_name().to_str(){
                Some("desktop.lock"|"open"|".DS_Store")=>true,
                Some("permissions") if e.file_type().is_ok_and(|kind|kind.is_dir())=>
                    fs::read_dir(e.path()).is_ok_and(|mut contents|contents.next().is_none()),
                _=>false,
            })
        }));
        Self{pending,resume:None}
    }
}

pub fn startup(d:&Desk)->Option<Route> {
    let tour=&d.prefs.tour;
    if !tour.pending||d.copies.parent.is_some(){return None;}
    let mut route=Area::Settings.at("welcome");
    route.detail=locate(tour.resume.as_deref()).map(|(t,i)|t.pages[i].id.into());
    Some(route)
}

impl Route {
    pub fn is_welcome(&self)->bool{self.area==Area::Settings&&self.key=="welcome"}
}

struct Chapter {
    id:&'static str,
    label:&'static str,
    title:&'static str,
}

struct Tour {
    name:&'static str,
    summary:&'static str,
    pages:[Chapter;3],
}

const LOCAL:Tour=Tour{
    name:"Use Cloak locally",
    summary:"Choose a model, set your privacy preferences and try a project.",
    pages:[
        Chapter{id:"models",label:"Model",title:"Find a model for this computer"},
        Chapter{id:"privacy",label:"Privacy",title:"Choose what stays on this device"},
        Chapter{id:"projects",label:"Projects",title:"Work with your first files"},
    ]
};

const APPS:Tour=Tour{
    name:"Connect an app",
    summary:"Follow a request from local setup through permissions and activity.",
    pages:[
        Chapter{id:"api",label:"Local API",title:"Give apps a local model"},
        Chapter{id:"permissions",label:"Access",title:"Decide what an app can see"},
        Chapter{id:"activity",label:"Activity",title:"Follow a request"},
    ]
};

fn locate(id:Option<&str>)->Option<(&'static Tour,usize)>{
    let id=id?;
    [&LOCAL,&APPS].into_iter().find_map(|tour|
        tour.pages.iter().position(|p|p.id==id).map(|i|(tour,i)))
}

fn line(cx:&App)->Div{
    h_flex().flex_row_dir(cx).justify_flex_start().w_full().min_w_0().flex_wrap().gap_2()
}

impl Workspace {
    pub fn on_welcome(&self)->bool{self.route.is_welcome()}

    fn record_tour(&self,resume:Option<String>,finished:bool,cx:&mut Context<Self>){
        let current=&self.desk.read(cx).prefs.tour;
        let next=Progress{pending:current.pending&&!finished,resume};
        if *current==next{return;}
        self.desk.update(cx,|d,cx|{
            d.prefs.tour=next;
            d.prefs.persist(&d.host.root,&mut d.warning);
            cx.notify();
        });
    }

    pub fn leave_welcome(&self,next:&Route,cx:&mut Context<Self>){
        if self.on_welcome()&&!next.is_welcome()&&self.desk.read(cx).prefs.tour.pending{
            let bookmark=self.desk.read(cx).prefs.tour.resume.clone();
            self.record_tour(bookmark,true,cx);
        }
    }

    pub fn skip_welcome(&mut self,w:&mut Window,cx:&mut Context<Self>){
        self.record_tour(None,true,cx);
        self.route.detail=None;
        self.return_from_welcome(w,cx);
    }

    fn chapter(&mut self,id:Option<&'static str>,w:&mut Window,cx:&mut Context<Self>){
        // Chapter changes are local to this window. A task opened from here
        // returns to precisely this chapter with the normal Back command.
        self.route.detail=id.map(String::from);
        if id.is_some(){self.record_tour(self.route.detail.clone(),false,cx);}
        self.scroll.set_offset(point(px(0.),px(0.)));
        w.focus(&self.focus,cx);
        cx.notify();
    }

    pub fn welcome_page(&self,cx:&mut Context<Self>)->AnyElement{
        let chapter=locate(self.route.detail.as_deref());
        let first=self.desk.read(cx).prefs.tour.pending;
        let back=if chapter.is_some(){
            let button=if self.narrow{tool("tour-home",chevron(false,cx),"Back to Welcome")}
                else{button("tour-home","Welcome").ghost().icon(chevron(false,cx))};
            button.on_click(cx.listener(|s,_,w,cx|s.chapter(None,w,cx))).into_any_element()
        }else{
            crown(32.,cx).into_any_element()
        };
        let guide=if self.narrow{tool("welcome-guide",Glyph::BookOpen,"Open the offline guide · F1")
            .on_click(cx.listener(|s,_,w,cx|s.go(Area::Help.home(),w,cx)))}
            else{self.link("welcome-guide","Guide",Area::Help.home(),cx).ghost().icon(Glyph::BookOpen).tooltip("Open the offline guide · F1")};
        let actions=h_flex().flex_row_dir(cx).flex_wrap().gap_1()
            .child(guide)
            .child(button("welcome-skip",if first{"Skip"}else{"Close"}).ghost()
                .tooltip("Leave the tour · Esc")
                .on_click(cx.listener(|s,_,w,cx|s.skip_welcome(w,cx))));
        let top=line(cx).justify_between().child(back).child(actions);
        let body=match chapter{
            Some((tour,index))=>self.tour_page(tour,index,cx),
            None=>self.welcome_home(cx),
        };
        let content=page_scroll("welcome",&self.scroll,self.narrow,cx)
            .child(stack().gap(px(12.)).child(top).child(body));
        match chapter{
            Some((tour,index))=>v_flex().size_full().min_w_0().min_h_0()
                .child(content.flex_1()).child(self.tour_controls(tour,index,cx)).into_any_element(),
            None=>content.into_any_element(),
        }
    }

    fn welcome_home(&self,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let saved=if d.prefs.save_chats{"New chats are saved here"}else{"New chats are temporary"};
        let privacy=format!("{} · {saved} · {}",d.prefs.network(),connections::status(d));
        let ready=locate(d.prefs.tour.resume.as_deref());
        let heading=title("Welcome to Cloak").w_full().min_w_0()
            .when(!self.narrow,|v|v.text_size(rems(1.8)).line_height(rems(2.1)));
        let options=line(cx).justify_between()
            .child(caption(privacy,cx).min_w_0().max_w_full())
            .child(button("welcome-privacy","Privacy").ghost().icon(Glyph::Shield)
                .on_click(cx.listener(|s,_,w,cx|s.chapter(Some("privacy"),w,cx))));
        let shortcuts=line(cx)
            .child(self.link("welcome-files","Files & Search",Area::Local.at("files"),cx).icon(Glyph::Files))
            .child(self.sample_button(cx))
            .child(self.link("welcome-legacy","Import chats",Area::Local.at("legacy"),cx).icon(Glyph::FileUp));
        let tours=h_flex().w_full().min_w_0().gap_3().items_stretch()
            .when_else(self.narrow,|r|r.flex_col(),|r|r.flex_row_dir(cx))
            .children([(&LOCAL,Glyph::Compass),(&APPS,Glyph::Blocks)].into_iter().map(|(tour,icon)|{
                let resume=ready.filter(|(t,_)|t.name==tour.name);
                let index=resume.map_or(0,|(_,i)|i);
                let id=tour.pages[index].id;
                let detail=if resume.is_some(){
                    format!("Continue at step {} of 3 · {}",index+1,tour.pages[index].label)
                }else{tour.summary.into()};
                panel(cx).when(!self.narrow,|v|v.flex_1())
                    .child(self.tour_choice(tour,icon,detail,cx).on_click(cx.listener(move|s,_,w,cx|s.chapter(Some(id),w,cx))))
            }));
        v_flex().w_full().min_w_0().gap_3()
            .child(v_flex().w_full().gap_1().child(heading).child(options))
            .child(self.local_start(false,cx))
            .child(shortcuts)
            .child(line(cx).justify_between().child(section("Take a tour"))
                .child(self.link("welcome-mobile","Mobile & Devices",Area::Regents.at("mobile"),cx).ghost().icon(Glyph::Smartphone)))
            .child(tours)
    }

    fn tour_choice(&self,tour:&Tour,glyph:Glyph,summary:String,cx:&App)->Button{
        Button::new(format!("tour-{}",tour.pages[0].id)).ghost().w_full().h_auto().flex_1().p_0()
            .accessibility_label(format!("{} · {summary}",tour.name))
            .child(h_flex().flex_row_dir(cx).w_full().min_w_0().px_4().py_4().gap_3().whitespace_normal()
                .child(icon(glyph).flex_shrink_0().text_color(cx.theme().link))
                .child(v_flex().flex_1().min_w_0().gap_1().whitespace_normal()
                    .child(section(tour.name).w_full().whitespace_normal())
                    .child(caption(summary,cx).w_full().whitespace_normal()))
                .when(!self.narrow,|v|v.child(icon(chevron(true,cx)).flex_shrink_0().text_color(cx.theme().muted_foreground))))
    }

    fn tour_page(&self,tour:&'static Tour,index:usize,cx:&Context<Self>)->Div{
        let chapter=&tour.pages[index];
        let progress=format!("{} · {} of {}",tour.name,index+1,tour.pages.len());
        let steps=h_flex().flex_row_dir(cx).flex_wrap().gap(px(6.)).children(tour.pages.iter().enumerate().map(|(i,step)|{
            let (id,label)=(step.id,step.label);
            let description=format!("{} · {label}",i+1);
            let text=if self.narrow{(i+1).to_string()}else{description.clone()};
            button(format!("chapter-{id}"),text).when(index!=i,|b|b.ghost()).selected(index==i).aria_selected(index==i)
                .accessibility_label(description).tooltip(step.title)
                .on_click(cx.listener(move|s,_,w,cx|s.chapter(Some(id),w,cx)))
        }));
        let content=match chapter.id{
            "models"=>self.local_start(true,cx),
            "privacy"=>self.welcome_privacy(cx),
            "projects"=>self.welcome_projects(cx),
            "api"=>self.welcome_api(cx),
            "permissions"=>self.welcome_access(cx),
            _=>self.welcome_activity(cx),
        };
        let chapters=line(cx).gap(px(8.)).justify_between()
            .child(LiveRegion::new("tour-position",progress).text_xs().text_color(cx.theme().link).font_semibold())
            .child(steps);
        v_flex().w_full().min_w_0().gap(px(14.))
            .child(chapters)
            .child(title(chapter.title).when(self.narrow,|v|v.text_size(rems(1.1)).line_height(rems(1.32))))
            .child(content)
    }

    fn tour_controls(&self,tour:&'static Tour,index:usize,cx:&Context<Self>)->Div{
        let chapter=&tour.pages[index];
        let back=index.checked_sub(1).map(|i|tour.pages[i].id);
        let next=if let Some(step)=tour.pages.get(index+1){
            button("tour-next","Next").primary().on_click(cx.listener(move|s,_,w,cx|s.chapter(Some(step.id),w,cx)))
        }else{
            let (label,short,route)=if chapter.id=="activity"{("Open apps","Apps",Area::Apps.home())}
                else if local::ready(self.desk.read(cx)).is_some(){("New chat","New chat",Area::Chat.home())}
                else{("Open models","Models",Area::Local.at("models"))};
            button("tour-finish",if self.narrow{short}else{label}).primary().accessibility_label(label)
                .on_click(cx.listener(move|s,_,w,cx|{
                s.record_tour(None,true,cx);
                s.route.detail=None;
                s.go(route.clone(),w,cx);
            }))
        };
        v_flex().w_full().min_w_0().flex_shrink_0()
            .border_t_1().border_color(cx.theme().border).bg(cx.theme().background)
            .px(if self.narrow{px(14.)}else{px(24.)}).py(px(12.))
            .child(line(cx).justify_between().max_w(px(840.)).mx_auto()
                .child(button("tour-back","Back").ghost().icon(chevron(false,cx))
                    .on_click(cx.listener(move|s,_,w,cx|s.chapter(back,w,cx))))
                .child(next))
    }
}

