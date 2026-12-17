use super::*;

#[derive(Serialize, Deserialize)]
pub(super) enum Document {
    Offers(antseed::Comparison),
    Quote(Arc<arkhai::Plan>),
    Imd(Arc<cloak_core::imd::CachedImdSnapshot>),
    Brief(imd_draft::Brief),
    Checksum(imd_delivery::Checksum),
    Schema(String),
    Host(Arc<hosts::Plan>),
    Pool(Arc<malibu::Snapshot>),
}
#[derive(Serialize, Deserialize)]
struct Snapshot {
    saved:DateTime<Utc>,
    label:String,
    item:Document,
}

#[derive(Default)]
pub(super) struct Shelf {
    loading:Option<Task<()>>,
    entries:Option<Result<Vec<(String,Option<Arc<Snapshot>>)>,String>>,
    pub(super) busy:bool,
    confirm:Option<String>,
    page:usize,
    pages:usize,
    revision:u64,
    focus:Option<String>,
}
impl Shelf {
    pub(super) fn close(&mut self){
        self.entries=None;self.confirm=None;self.loading=None;self.focus=None;
    }
    fn open(&self)->bool{self.entries.is_some()||self.loading.is_some()}
}

impl Workspace{
    pub(super) fn saved_button(&self,cx:&Context<Self>)->Button{
        let shelf=&self.work.providers.shelf;
        button("provider-saved",if shelf.open(){"Back to work"}else{"Saved"}).disabled(shelf.busy)
            .on_click(cx.listener(|s,_,_,cx|{
                if s.work.providers.shelf.open(){s.work.providers.shelf.close();}
                else{s.load_copies(0,cx);}
                cx.notify();
            }))
    }
    fn copy_folder(&self)->String{format!("work-{}",self.route.key)}
    pub(super) fn store_copy(&mut self,label:String,item:Document,cx:&mut Context<Self>){
        let folder=self.copy_folder();
        let shelf=&mut self.work.providers.shelf;
        if shelf.busy{return;}
        shelf.busy=true;
        let saved=Utc::now();
        let key=format!("{}-{}",saved.timestamp_millis(),crate::chat::fresh());
        let desk=self.desk.clone();
        let task=self.desk.read(cx).archive.run(move|db|db.write(&folder,&key,&Snapshot{saved,label,item}));
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let ok=matches!(task.recv().await,Ok(Ok(())));
            if ok{desk.update(cx,|d,cx|{d.workbench.copies_changed();cx.notify();});}
            let _=weak.update(cx,|s,cx|{
                s.work.providers.shelf.busy=false;
                s.notice(if ok{"Saved an encrypted copy on this device"}else{"Couldn’t save a copy. Your work stays open."},cx);
            });
        }).detach();
    }
    pub fn review_copy(&mut self,key:String,cx:&mut Context<Self>){
        self.show_copies(0,Some(key),cx);
    }
    pub fn sync_copy_shelf(&mut self,cx:&mut Context<Self>){
        let shelf=&self.work.providers.shelf;
        if shelf.open()&&shelf.revision!=self.desk.read(cx).workbench.copies_revision{
            self.show_copies(shelf.page,shelf.focus.clone(),cx);
        }
    }
    fn load_copies(&mut self,page:usize,cx:&mut Context<Self>){
        self.show_copies(page,None,cx);
    }
    fn show_copies(&mut self,page:usize,focus:Option<String>,cx:&mut Context<Self>){
        self.work.stop();
        self.work.providers.shelf.close();
        self.work.providers.shelf.revision=self.desk.read(cx).workbench.copies_revision;
        self.work.providers.shelf.focus=focus.clone();
        let folder=self.copy_folder();
        let task=self.desk.read(cx).archive.run(move|db|{
            let mut keys=db.ids(&folder).map_err(|_|"Couldn’t read saved copies.".to_owned())?;
            keys.retain(|k|valid_key(k)&&focus.as_ref().is_none_or(|requested|k==requested));
            keys.sort_unstable_by(|a,b|b.cmp(a));
            let pages=keys.len().div_ceil(12);
            let page=page.min(pages.saturating_sub(1));
            let mut entries=Vec::new();
            for key in keys.into_iter().skip(page*12).take(12){
                let snapshot=db.read::<Snapshot>(&folder,&key).ok().map(Arc::new);
                entries.push((key,snapshot));
            }
            Ok::<_,String>((entries,page,pages))
        });
        self.scroll.set_offset(point(px(0.),px(0.)));
        self.work.providers.shelf.loading=Some(cx.spawn(async move|weak,cx|{
            let result=task.recv().await.unwrap_or_else(|_|Err("Library unavailable.".into()));
            let _=weak.update(cx,|s,cx|{
                let shelf=&mut s.work.providers.shelf;
                shelf.loading=None;
                shelf.entries=Some(result.map(|(rows,page,pages)|{shelf.page=page;shelf.pages=pages;rows}));
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn remove_copy(&mut self,key:String,cx:&mut Context<Self>){
        let folder=self.copy_folder();
        let shelf=&mut self.work.providers.shelf;
        shelf.busy=true;
        shelf.confirm=None;
        let desk=self.desk.clone();
        let task=self.desk.read(cx).archive.run(move|db|db.remove(&folder,&key));
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let ok=matches!(task.recv().await,Ok(Ok(())));
            if ok{desk.update(cx,|d,cx|{d.workbench.copies_changed();cx.notify();});}
            let _=weak.update(cx,|s,cx|{
                s.work.providers.shelf.busy=false;
                if !ok{s.notice("Couldn’t remove that copy.",cx);}
                cx.notify();
            });
        }).detach();
    }
    fn use_copy(&mut self,snapshot:&Snapshot,w:&mut Window,cx:&mut Context<Self>){
        self.work.providers.shelf.close();
        match &snapshot.item{
            Document::Offers(batch)=>self.work.providers.market.open(batch,w,cx),
            Document::Quote(plan)=>self.work.providers.arkhai.open(plan.clone(),w,cx),
            Document::Imd(page)=>self.work.providers.imd.open(page.clone()),
            Document::Brief(brief)=>self.work.providers.imd.open_brief(brief,w,cx),
            Document::Checksum(record)=>self.start_delivery(None,Some(record.clone()),w,cx),
            Document::Schema(text)=>self.work.providers.pearl.open(text,w,cx),
            Document::Host(plan)=>self.open_host(plan.clone(),w,cx),
            Document::Pool(data)=>self.open_pool(data.clone(),w,cx),
        }
        self.scroll.set_offset(point(px(0.),px(0.)));cx.notify();
    }
    fn separate_copy(&self,snapshot:Arc<Snapshot>,cx:&mut Context<Self>){
        let task=crate::open(self.desk.clone(),Area::Work.at(self.route.key.clone()),crate::WindowRole::Main,cx);
        cx.spawn(async move|weak,cx|{
            match task.await{
                Ok((window,target))=>{
                    let _=window.update(cx,|_,w,cx|target.update(cx,|s,cx|s.use_copy(&snapshot,w,cx)));
                }
                Err(_)=>{let _=weak.update(cx,|s,cx|s.notice("Cloak couldn’t open another window.",cx));}
            }
        }).detach();
    }

    pub(super) fn provider_shelf(&self,cx:&Context<Self>)->Option<Div>{
        let shelf=&self.work.providers.shelf;
        if shelf.loading.is_some(){return Some(caption("Opening local copies…",cx));}
        let entries=match shelf.entries.as_ref()?{
            Ok(rows)=>rows,
            Err(message)=>return Some(caption(message.clone(),cx).text_color(cx.theme().danger)),
        };
        let mut list=v_flex().gap_3().child(line().justify_between().child(section("Saved on this device"))
            .when(shelf.focus.is_some(),|v|v.child(button("provider-all","All copies").on_click(cx.listener(|s,_,_,cx|s.load_copies(0,cx))))));
        if entries.is_empty(){return Some(list.child(caption(if shelf.focus.is_some(){"This copy is no longer available."}else{"Saved copies will appear here."},cx)));}
        list=list.child(caption(match self.route.key.as_str(){"pearl"=>"Open here replaces the current schema and keeps your JSON output. Open a new window to compare both schemas.","malibu"=>"Open a saved plan or compare a pool reading with your latest one.",_=>"Open here replaces the draft in this window. Open a new window to keep both drafts."},cx));
        for (i,(id,r)) in entries.iter().enumerate(){
            let Some(r)=r else{
                list=list.child(panel(cx).p_3().child(caption("One copy couldn’t be opened. Check access to this device’s library.",cx)));
                continue;
            };
            let snapshot=r.clone();
            let other=snapshot.clone();
            let key=id.clone();
            let confirm=shelf.confirm.as_ref()==Some(id);
            let actions=if confirm{
                line().child(button(("remove-copy",i),"Delete copy").danger().disabled(shelf.busy)
                    .on_click(cx.listener(move|s,_,_,cx|s.remove_copy(key.clone(),cx))))
                    .child(button(("keep-copy",i),"Keep").on_click(cx.listener(|s,_,_,cx|{s.work.providers.shelf.confirm=None;cx.notify();})))
            }else{
                line().child(button(("separate-copy",i),"New window").disabled(shelf.busy)
                    .on_click(cx.listener(move|s,_,_,cx|s.separate_copy(other.clone(),cx))))
                    .child(button(("use-copy",i),"Open here").disabled(shelf.busy)
                        .on_click(cx.listener(move|s,_,w,cx|s.use_copy(&snapshot,w,cx))))
                    .child(tool(("delete-copy",i),Glyph::Trash,"Remove this copy").disabled(shelf.busy)
                    .on_click(cx.listener(move|s,_,_,cx|{s.work.providers.shelf.confirm=Some(key.clone());cx.notify();})))
            };
            list=list.child(panel(cx).child(row(r.label.clone(),stamp(r.saved),actions,self.narrow,cx)));
        }
        let page=shelf.page;
        if shelf.pages>1{
            list=list.child(line().child(button("newer","Newer").disabled(page==0||shelf.busy)
                    .on_click(cx.listener(move|s,_,_,cx|s.load_copies(page.saturating_sub(1),cx))))
                .child(caption(format!("{} of {}",page+1,shelf.pages),cx))
                .child(button("older","Older").disabled(page+1>=shelf.pages||shelf.busy)
                    .on_click(cx.listener(move|s,_,_,cx|s.load_copies(page+1,cx)))));
        }
        Some(list)
    }
}

pub(crate) fn valid_key(key:&str)->bool{
    key.split_once('-').is_some_and(|(time,id)|time.parse::<i64>().is_ok()&&uuid::Uuid::parse_str(id).is_ok())
}
