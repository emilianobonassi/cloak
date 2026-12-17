use super::*;
use crate::{Area,navigation::Tab};

// Read only the titles from provider documents when the user visits Saved.
// Provider snapshots can contain whole listings, so keep the bodies on disk.
#[derive(Deserialize)]
pub(super) struct Heading{saved:DateTime<Utc>,label:String}

#[derive(Default)]
pub(super) enum ProviderIndex {
    #[default] Closed,
    Opening{_job:Task<()>},
    Ready(Vec<(&'static str,String,Heading)>,usize),
}

impl Workbench{
    pub fn copies_changed(&mut self){
        self.copies_revision=self.copies_revision.wrapping_add(1);
        self.providers=ProviderIndex::Closed;
    }
}

impl Desk{
    fn provider_titles(&mut self,cx:&mut Context<Self>){
        let job=self.archive.run(move|db|{
            let mut rows=Vec::new();
            let mut problems=0;
            for key in ["antseed","arkhai","darkbloom","imd","malibu","pearl"]{
                let section=format!("work-{key}");
                let Ok(keys)=db.ids(&section)else{problems+=1;continue;};
                for id in keys{
                    if !crate::providers::valid_key(&id){continue;}
                    match db.read::<Heading>(&section,&id){
                        Ok(heading)=>rows.push((key,id,heading)),
                        Err(_)=>problems+=1
                    }
                }
            }
            (rows,problems)
        });
        self.workbench.providers=ProviderIndex::Opening{_job:cx.spawn(async move|weak,cx|{
            let (rows,problems)=job.recv().await.unwrap_or_else(|_|(Vec::new(),1));
            let _=weak.update(cx,|d,cx|{
                d.workbench.providers=ProviderIndex::Ready(rows,problems);cx.notify();
            });
        })};
    }
}

enum Source<'a>{
    Open(&'a str),
    Record(&'a Arc<Record>),
    Provider(&'a str),
}
impl Source<'_>{
    fn key(&self)->&str{match self{
        Self::Open(id)|Self::Provider(id)=>id,
        Self::Record(record)=>&record.id
    }}
}
struct Entry<'a>{
    key:&'static str,
    title:String,
    kind:&'static str,
    at:DateTime<Utc>,
    source:Source<'a>,
}

fn description(key:&str)->(&'static str,&'static str){
    match key{
        "taskmarket"=>("Tasks","Find a task, check a deliverable or draft a request."),
        "poidh"=>("Tasks","Review photo bounties and prepare evidence."),
        "yukon"=>("Research","Try a challenge and compare local and published results."),
        "bio"=>("Research","Build a reading list and export citations."),
        "arkhai"=>("Compute","Compare offers and prepare a quote."),
        "imd"=>("Compute","Explore workers, plan a job and check delivered files."),
        "pearl"=>("Models","Review model costs and check structured replies."),
        "antseed"=>("Models","Compare model offers and inspect a host plan."),
        "malibu"=>("Models","Compare pool capacity and prepare a host plan."),
        "darkbloom"=>("Compute","Check your device and review the desktop release."),
        _=>("Other","")
    }
}

fn service_title(tabs:&[Tab],key:&str)->&'static str{
    tabs.iter().find(|tab|tab.key==key).map_or("Work",|t|t.title)
}

fn label(value:&str,fallback:&str)->String{
    if value.trim().is_empty(){fallback.to_string()}else{brief(value.trim(),114)}
}

fn line(cx:&App)->Div{h_flex().flex_row_dir(cx).flex_wrap().gap_2()}

impl Workspace{
    pub fn sync_work_copies(&self,cx:&mut Context<Self>){
        if self.route==Area::Work.home().detail("saved"){
            let book=&self.desk.read(cx).workbench;
            if book.ready&&matches!(book.providers,ProviderIndex::Closed){
                self.desk.update(cx,|d,cx|d.provider_titles(cx));
            }
        }
    }

    pub fn find_work(&self,w:&mut Window,cx:&mut Context<Self>)->bool{
        if self.route.area!=Area::Work||self.route.key!="overview"{return false;}
        let field=match self.route.detail.as_deref(){
            Some("saved")=>&self.work.archive.field,
            Some("open")=>&self.work.active_files.field,
            _=>&self.work.directory.field,
        };
        field.update(cx,|field,cx|{field.focus(w,cx);field.select_all(w,cx);});
        self.scroll.set_offset(point(px(0.),px(0.)));true
    }

    pub fn work_overview(&self,cx:&Context<Self>)->Div{
        let home=Area::Work.home();
        let mut nav=line(cx);
        for (id,title,route) in [
            ("work-services","Services",home.clone()),
            ("work-open",if self.narrow{"Open"}else{"In this window"},home.clone().detail("open")),
            ("work-saved","Saved",home.detail("saved")),
        ]{
            let active=self.route==route;
            nav=nav.child(self.link(id,title,route,cx).selected(active).aria_selected(active).when(!active,|b|b.ghost()));
        }
        let body=stack().child(line(cx).w_full().justify_between()
            .when(!self.narrow,|line|line.child(title("Work"))).child(nav));
        match self.route.detail.as_deref(){
            Some("open")=>{
                let entries=self.working_entries(cx);
                body.child(self.work_items(&entries,&self.work.active_files,"These drafts are open in this window. Use Save copy to keep a version after closing.","Open a brief, request, bounty, challenge or collection to continue it here.",cx))
            }
            Some("saved")=>self.saved_overview(body,cx),
            _=>self.work_services(body,cx),
        }
    }

    fn working_entries<'a>(&'a self,cx:&App)->Vec<Entry<'a>>{
        let work=&self.work;
        let mut entries=Vec::new();
        for (id,form) in &work.requests.forms{
            entries.push(Entry{key:"taskmarket",title:form.working_name(cx),kind:"Request",at:form.created,source:Source::Open(id)});
        }
        for (id,brief) in &work.tasks.details{
            entries.push(Entry{key:"taskmarket",title:task_name(&brief.task.summary),
                kind:if work.tasks.writing.contains_key(id){"Deliverable"}else{"Brief"},
                at:brief.opened,source:Source::Open(id)});
        }
        for (id,bounty) in &work.photos.details{
            entries.push(Entry{key:"poidh",title:bounty.data.item.title.clone(),kind:"Bounty",at:bounty.data.opened,source:Source::Open(id)});
        }
        for (id,study) in &work.yukon.studies{
            entries.push(Entry{key:"yukon",title:study.data.track.title.clone(),kind:"Study",at:study.opened,source:Source::Open(id)});
        }
        for (id,editor) in &work.bio.books{
            entries.push(Entry{key:"bio",title:editor.name.read(cx).value().to_string(),kind:"Collection",at:editor.opened,source:Source::Open(id)});
        }
        entries.sort_by(|a,b|b.at.cmp(&a.at).then_with(||a.source.key().cmp(b.source.key())));
        entries
    }
fn saved_overview(&self,mut body:Div,cx:&Context<Self>)->Div{
        let book=&self.desk.read(cx).workbench;
        if !book.ready{return body.child(caption("Opening your library…",cx));}
        let mut entries:Vec<_>=book.entries.iter().map(|record|{
            let (title,kind)=record.label();
            Entry{key:record.service(),title,kind,at:record.at,source:Source::Record(record)}
        }).collect();
        let mut failed=book.failed;
        let opening=match &book.providers{
            ProviderIndex::Ready(rows,warnings)=>{
                entries.extend(rows.iter().map(|(key,id,data)|Entry{key,title:data.label.clone(),kind:"Copy",at:data.saved,source:Source::Provider(id)}));
                failed+=*warnings;
                false
            }
            _=>true,
        };
        if opening{body=body.child(caption("Reading saved titles…",cx));}
        if failed>0{body=body.child(caption("Some saved copies couldn’t be opened. They’re still on this device.",cx));}
        entries.sort_by(|a,b|b.at.cmp(&a.at).then_with(||a.source.key().cmp(b.source.key())));
        if entries.is_empty()&&opening{return body;}
        body.child(self.work_items(&entries,&self.work.archive,"Copies stay encrypted on this device. Open a draft or review a copy alongside your current work.","Use Save copy inside a service to keep a version here.",cx))
    }

    fn work_items(&self,entries:&[Entry<'_>],browse:&Browse,note:&str,empty:&str,cx:&Context<Self>)->Div{
        let query=browse.query(cx);
        if entries.is_empty()&&query.is_empty(){
            return v_flex().gap_3().child(search("work-filter",&browse.field,"Filter work"))
                .child(panel(cx).child(row("Nothing here yet",empty.to_string(),
                    self.link("work-back","Services",Area::Work.home(),cx),self.narrow,cx)));
        }
        let tabs=Area::Work.tabs();
        let filtered=entries.iter().filter(|e|{
            query.is_empty()||format!("{} {} {} {}",e.key,service_title(tabs,e.key),e.title,e.kind).to_lowercase().contains(&query)
        }).collect::<Vec<_>>();
        let (bar,page)=browse.page(&filtered,self.narrow,cx);
        let mut rows=panel(cx);
        for (i,item) in page.iter().enumerate(){
            let service=item.key;
            let action=match item.source{
                Source::Open(id)=>self.link(("working",i),"Resume",Area::Work.at(service).detail(id),cx),
                Source::Record(record)=>{
                    let id=record.id.clone();
                    let busy=self.desk.read(cx).workbench.changing.contains(&id);
                    button(("open-saved",i),"Open draft").disabled(busy).on_click(cx.listener(move|s,_,w,cx|{
                        let entry=s.desk.read(cx).workbench.entries.iter().find(|r|r.id==id).cloned();
                        if let Some(record)=entry{s.reopen_work(&record,w,cx);}
                        else{s.notice("This copy was removed.",cx);}
                    }))
                }
                Source::Provider(id)=>{
                    let key=id.to_owned();
                    button(("review-provider",i),"Review").on_click(cx.listener(move|s,_,w,cx|{
                        s.go(Area::Work.at(service),w,cx);s.review_copy(key.clone(),cx);
                    }))
                }
            };
            let detail=format!("{} · {} · {}",service_title(tabs,service),item.kind,item.at.with_timezone(&Local).format("%b %-d, %Y · %H:%M"));
            if i>0{rows=rows.child(divider(cx));}
            rows=rows.child(row(label(&item.title,item.kind),detail,action,self.narrow,cx));
        }
        v_flex().gap_3().child(bar).when(!page.is_empty(),|v|v.child(caption(note.to_string(),cx)).child(rows))
    }

    fn work_services(&self,mut body:Div,cx:&Context<Self>)->Div{
        let pins=&self.desk.read(cx).prefs.quick.work_pins;
        let browse=&self.work.directory;
        let query=browse.query(cx);
        let mut sections=Vec::new();
        let tabs=Area::Work.tabs().iter().copied().skip(1).filter(|tab|{
            let (group,text)=description(tab.key);
            query.is_empty()||format!("{} {} {group} {text}",tab.title,tab.key).to_lowercase().contains(&query)
        }).collect::<Vec<_>>();
        body=body.child(search("service-search",&browse.field,"Find a service"));
        if query.is_empty(){
            let entries=self.working_entries(cx);
            if let Some(e)=entries.first()&&let Source::Open(id)=e.source{
                body=body.child(panel(cx).child(row(label(&e.title,e.kind),
                    format!("{} · {} · Opened {}",service_title(Area::Work.tabs(),e.key),e.kind,e.at.with_timezone(&Local).format("%b %-d, %H:%M")),
                    self.link("resume-latest","Resume",Area::Work.at(e.key).detail(id),cx),self.narrow,cx)));
            }
        }
        if tabs.is_empty(){
            return body.child(caption("No services match. Try a task, a model or a service name.",cx));
        }
        let count=pins.len();
        let note=if count>=4{"Four services are pinned. Unpin one to make room.".into()}
            else if count>0{format!("{count} of 4 services pinned to the Apps Wheel.")}
            else{"Pin up to four services to reach them from the Apps Wheel.".into()};
        body=body.child(caption(note,cx));
        for group in ["Pinned","Tasks","Research","Models","Compute","Other"]{
            let members=tabs.iter().filter(|t|if pins.contains(t.key){group=="Pinned"}else{description(t.key).0==group}).collect::<Vec<_>>();
            if members.is_empty(){continue;}
            let mut cards=v_flex().gap_2().child(section(group));
            for pair in members.chunks(if self.narrow{1}else{2}){
                let mut lane=h_flex().flex_row_dir(cx).w_full().min_w_0().items_stretch().gap_2();
                for tab in pair{lane=lane.child(self.service_tile(tab,pins.contains(tab.key),cx));}
                cards=cards.child(lane);
            }
            sections.push(cards);
        }
        body.children(sections)
    }

    fn service_tile(&self,tab:&Tab,pinned:bool,cx:&Context<Self>)->Div{
        let title=tab.title;
        let key=tab.key;
        let detail=description(key).1;
        let pin=tool(format!("work-pin-{key}"),Glyph::Pin,format!("{} {title}",if pinned{"Unpin"}else{"Pin"}))
            .selected(pinned).aria_selected(pinned).on_click(cx.listener(move|s,_,w,cx|{
                let pins=&s.desk.read(cx).prefs.quick.work_pins;
                if !pins.contains(key)&&pins.len()>=4{s.notice("Unpin a service to make room on the Apps Wheel.",cx);return;}
                s.change(w,cx,|settings|{
                    let pins=&mut settings.quick.work_pins;
                    if !pins.remove(key){pins.insert(key.into());}
                });
            }));
        let open=Button::new(format!("work-tile-{key}")).ghost().h_auto().min_w_0().flex_1().p_0()
            .accessibility_label(format!("Open {title}. {detail}"))
            .child(h_flex().w_full().flex_row_dir(cx).items_start().min_w_0().gap_2().p_3().whitespace_normal()
                .when(!self.narrow,|r|r.child(icon(tab.icon).flex_shrink_0().text_color(cx.theme().link)))
                .child(v_flex().flex_1().min_w_0().gap_1().whitespace_normal()
                    .child(section(title).w_full().whitespace_normal()).child(caption(detail,cx).whitespace_normal())))
            .on_click(cx.listener(move|s,_,w,cx|s.go(Area::Work.at(key),w,cx)));
        panel(cx).flex_1().child(h_flex().flex_row_dir(cx).min_w_0().items_start().child(open).child(div().m_1().child(pin)))
    }
}
