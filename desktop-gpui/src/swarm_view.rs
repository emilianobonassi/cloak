use crate::{Area,Workspace,ui::*,catalog::{downloads,size},swarm::{self,Source,Report,Work}};
use cloak_model_share::{openface::{OpenFaceBrowseRow,OpenFaceBrowseQuery,OpenFaceBrowseResponse,select_files_for_include_patterns},snapshot};
use cloak_model_share::storage_interop::{self,CrossSeedScanResult};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone,Copy,PartialEq)]
enum Page{Catalog,Inspect,Folder,Transfers}
pub struct SwarmView{
    tab:Page, revision:u64,
    filter:Entity<InputState>, criteria:OpenFaceBrowseQuery,
    search:Option<Task<()>>, found:Option<Result<OpenFaceBrowseResponse,String>>,
    input:Entity<InputState>,checking:Option<Task<()>>, result:Option<Result<Report,String>>,
    selected:Option<Arc<OpenFaceBrowseRow>>, include:BTreeSet<String>, files:Browse,
    expanded:bool, consent:Option<String>, matched:Option<Result<CrossSeedScanResult,String>>, scanning:bool, local:Browse,
}
impl SwarmView{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let filter=cx.new(|cx|InputState::new(w,cx).placeholder("Name, format or tag"));
        cx.subscribe(&filter,|s,_,e,cx|if matches!(e,InputEvent::Change){s.search_swarm(0,cx);}).detach();
        let input=cx.new(|cx|InputState::new(w,cx).placeholder("SHA-256 or magnet link"));
        cx.subscribe(&input,|s,_,e,cx|match e{
            InputEvent::PressEnter{..}=>s.inspect_swarm(Source::Text(s.swarm.input.read(cx).value().trim().into()),cx),
            InputEvent::Change=>{s.swarm.result=None;s.swarm.checking=None;cx.notify();}
            _=>{}
        }).detach();
        Self{tab:Page::Catalog,revision:0,filter,criteria:OpenFaceBrowseQuery{limit:Some(12),safe_only:true,..Default::default()},
            search:None,found:None,input,checking:None,result:None,selected:None,include:BTreeSet::new(),files:Browse::new(w,cx),expanded:false,consent:None,matched:None,scanning:false,local:Browse::new(w,cx)}
    }
}
impl Workspace{
    pub fn sync_swarm(&mut self,cx:&mut Context<Self>){
        if self.route.key!="swarm"{self.swarm.consent=None;return;}
        let status=&self.desk.read(cx).swarm;
        if status.revision==0 && status.running.is_none(){
            self.desk.update(cx,|d,cx|d.share(Work::Open,cx));
        }else if status.revision!=self.swarm.revision{
            self.swarm.revision=status.revision;
            self.swarm.result=None;
            self.swarm.matched=None;
            self.swarm.checking=None;
            self.search_swarm(0,cx);
        }
    }
    fn search_swarm(&mut self,start:u32,cx:&mut Context<Self>){
        self.swarm.found=None;
        self.swarm.search=None;
        let desk=self.desk.read(cx);
        if desk.swarm.status.as_ref().and_then(|s|s.snapshot_info.as_ref()).is_none(){return;}
        self.swarm.criteria.query=self.swarm.filter.read(cx).value().trim().to_owned();
        self.swarm.criteria.offset=Some(start);
        let q=self.swarm.criteria.clone();
        let root=desk.host.root.clone();
        self.swarm.search=Some(cx.spawn(async move|weak,cx|{
            smol::Timer::after(std::time::Duration::from_millis(160)).await;
            let found=smol::unblock(move||snapshot::search_local_snapshot(&root,&q).map_err(|e|e.to_string())).await;
            let _=weak.update(cx,|s,cx|{s.swarm.found=Some(found);cx.notify();});
        }));
        cx.notify();
    }
    fn inspect_swarm(&mut self,source:Source,cx:&mut Context<Self>){
        let root=self.desk.read(cx).host.root.clone();
        self.swarm.result=None;
        self.swarm.checking=Some(cx.spawn(async move|weak,cx|{
            let found=smol::unblock(move||swarm::inspect(root,source).map_err(|e|e.to_string())).await;
            let _=weak.update(cx,|s,cx|{s.swarm.result=Some(found);s.swarm.checking=None;cx.notify();});
        }));
        cx.notify();
    }
    fn inspect_weights(&self,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Check file".into())});
        cx.spawn(async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else{return;};
            let Some(path)=paths.pop() else{return;};
            let _=weak.update(cx,|s,cx|s.inspect_swarm(Source::File(path),cx));
        }).detach();
    }
    pub fn swarm_page(&self,cx:&Context<Self>)->AnyElement{
        let page=page_scroll("swarm",&self.scroll,self.narrow,cx);
        let d=self.desk.read(cx);
        let state=&d.swarm;
        let view=&self.swarm;
        let mut body=stack().child(title("OpenFace Swarm"));
        if let Some(job)=state.running{
            let note=state.progress().map(|(name,status)|format!("{name}\n{status}")).unwrap_or_default();
            body=body.child(panel(cx).child(row(job,note,div().when(state.stop.is_some(),|c|c.child(button("swarm-stop","Stop").on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{d.swarm.stop();cx.notify();}))))),self.narrow,cx)));
        }else if !state.message.is_empty(){body=body.child(caption(state.message.clone(),cx));}
        if let Some(id)=&self.route.detail{
            body=body.child(h_flex().child(self.link("all-swarm","Catalog",Area::Local.at("swarm"),cx).ghost().icon(Glyph::ChevronLeft)));
            if let Some(row)=view.selected.as_ref().filter(|r|&r.selection.id==id){body=body.child(self.package_view(row,cx));}
            else{body=body.child(caption("Choose the model again from the catalog.",cx));}
            return page.child(body).into_any_element();
        }
        body=body.child(h_flex().gap_1().flex_wrap().children([(Page::Catalog,"Catalog"),(Page::Inspect,"Inspect"),(Page::Folder,"On disk"),(Page::Transfers,"Transfers")].into_iter().map(|(tab,name)|{
            button(name,name).when_else(tab==view.tab,|b|b.primary(),|b|b.ghost()).aria_selected(tab==view.tab)
                .on_click(cx.listener(move|s,_,_,cx|{s.swarm.tab=tab;s.swarm.consent=None;cx.notify();}))
        })));
        body=match view.tab{
            Page::Catalog=>self.swarm_catalog(body,cx),
            Page::Inspect=>self.swarm_inspect(body,cx),
            Page::Folder=>self.swarm_local(body,cx),
            Page::Transfers=>self.swarm_transfers(body,cx),
        };
        page.child(body).into_any_element()
    }
    fn swarm_catalog(&self,mut body:Div,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let sw=&d.swarm;
        let v=&self.swarm;
        let info=sw.status.as_ref().and_then(|s|s.snapshot_info.as_ref());
        let (heading,note)=if let Some(s)=info{
            (format!("{} verified · {} omitted",number(s.verified_entries),number(s.rejected_entries)),
             format!("Search stays on this device · Updated {}",s.fetched_at.with_timezone(&chrono::Local).format("%b %-d, %H:%M")))
        }else{("Keep an offline catalog".into(),"Save the public index from openface.co. Cloak checks signatures locally. Search terms stay on this device.".into())};
        let action=if downloads(&d.prefs){
            button("swarm-sync",if info.is_some(){"Refresh"}else{"Save catalog"}).disabled(sw.running.is_some()).on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|d.share(Work::Refresh,cx))))
        }else{self.link("swarm-privacy","Connection",Area::Settings.home(),cx)};
        body=body.child(panel(cx).child(row(heading,note,action,self.narrow,cx)));
        if info.is_none(){
            if !downloads(&d.prefs){body=body.child(caption(format!("{} pauses downloads. You can still inspect local files.",d.prefs.network()),cx));}
            return body.child(action_row("inspect-weights",Glyph::FileSearch,"Inspect a file","Check weights, a SHA-256 or a torrent offline",cx)
                .on_click(cx.listener(|s,_,_,cx|{s.swarm.tab=Page::Inspect;cx.notify();})));
        }
        let c=&v.criteria;
        body=body.child(v_flex().gap_2().child(search("swarm-search",&v.filter,"Search offline catalog"))
            .child(h_flex().gap_1().flex_wrap().children([(if self.narrow{"Hide .py & pickle"}else{"Hide Python & pickle"},c.safe_only),("Official",c.official_only),("Datasets",c.repo_type.is_some()),("Rare",c.health.is_some()),("Smallest",c.sort_by.is_some())].into_iter().enumerate().map(|(i,(label,active))|{
                button(("swarm-filter",i),label).aria_selected(active).when(active,|b|b.icon(Glyph::Check)).on_click(cx.listener(move|s,_,_,cx|{
                    let c=&mut s.swarm.criteria;
                    match i{0=>c.safe_only=!active,1=>c.official_only=!active,2=>c.repo_type=(!active).then(||"dataset".into()),3=>c.health=(!active).then(||"endangered".into()),_=>c.sort_by=(!active).then(||"size_asc".into())}
                    s.search_swarm(0,cx);
                }))
            }))));
        let found=match &v.found{
            None=>return body.child(caption("Searching…",cx)),
            Some(Err(e))=>return body.child(caption(brief(e,170),cx)),
            Some(Ok(f)) if f.items.is_empty()=>return body.child(caption("No matches. Try another name or remove a filter.",cx)),
            Some(Ok(f))=>f,
        };
        let offset=c.offset.unwrap_or(0);
        let flip=|n|cx.listener(move|s,_,_,cx|{s.search_swarm(n,cx);s.scroll.set_offset(point(px(0.),px(0.)));});
        body=body.child(h_flex().gap_2().flex_wrap()
            .child(caption(format!("{}–{} of {}",number(offset as usize+1),number(offset as usize+found.items.len()),number(found.total as usize)),cx))
            .child(tool("swarm-prev",Glyph::ChevronLeft,"Previous results").disabled(offset==0).on_click(flip(offset.saturating_sub(12))))
            .child(tool("swarm-next",Glyph::ChevronRight,"Next results").disabled(!found.has_more).on_click(flip(offset+12))));
        let mut list=panel(cx);
        for (i,r) in found.items.iter().enumerate(){
            let item=&r.item;
            let org=if let Some(s)=&item.typosquat_of{format!("Similar to {s} · ")}else if item.is_official_org{"Official · ".into()}else{String::new()};
            let format=item.formats.join(", ");
            let note=format!("{org}{} · {} · {}",size(item.total_size_bytes),if format.is_empty(){&item.repo_type}else{&format},item.license.as_deref().unwrap_or("License unknown"));
            if i!=0{list=list.child(divider(cx));}
            list=list.child(action_row(("catalog-row",i),Glyph::Box,middle(&item.repo_id,if self.narrow{17}else{74}),note,cx).tooltip(item.repo_id.clone()).on_click(cx.listener(move|s,_,w,cx|{
                if let Some(Ok(f))=&s.swarm.found && let Some(r)=f.items.get(i){
                    let id=r.selection.id.clone();
                    s.swarm.expanded=false;
                    s.swarm.selected=Some(Arc::new(r.clone()));
                    s.swarm.include.clear();
                    s.swarm.files.field.update(cx,|f,cx|f.set_value("",w,cx));
                    s.swarm.files.reset();
                    s.go(Area::Local.at("swarm").detail(id),w,cx);
                }
            })));
        }
        body.child(list)
    }
fn swarm_inspect(&self,mut body:Div,cx:&Context<Self>)->Div{
        let v=&self.swarm;
        let query=v.input.read(cx).value().trim().to_owned();
        body=body.child(panel(cx).p_4().gap_3().child(section("Check a model offline"))
            .child(caption("Read a weight file, torrent or magnet link locally. Cloak never contacts a tracker during inspection.",cx))
            .child(Input::new(&v.input).id("digest").aria_label("SHA-256 or magnet link").w_full().small().cleanable(true))
            .child(h_flex().gap_2().flex_wrap()
                .child(button("check-hash","Inspect").primary().disabled(query.is_empty()).on_click(cx.listener(move|s,_,_,cx|s.inspect_swarm(Source::Text(query.clone()),cx))))
                .child(button("check-file","Choose file…").on_click(cx.listener(|s,_,_,cx|s.inspect_weights(cx))))));
        if v.checking.is_some(){return body.child(caption("Checking file…",cx));}
        let r=match &v.result{Some(Ok(r))=>r,Some(Err(e))=>return body.child(caption(brief(e,180),cx)),None=>return body};
        let hash=r.hash.clone();
        body=body.child(panel(cx).p_4().gap_2().child(section(middle(&r.title,72))).child(caption(r.details.clone(),cx))
            .child(self.text_sections("inspection",&hash,cx))
            .child(h_flex().child(button("copy-hash","Copy hash").on_click(cx.listener(move|s,_,_,cx|{copy(hash.clone(),cx);s.notice("Copied hash.",cx);})))));
        for (i,hit) in r.matches.iter().enumerate().take(20){
            let id=hit.repo_id.clone();
            let dataset=hit.repo_type=="dataset";
            body=body.child(action_row(("hash-hit",i),Glyph::Blocks,id.clone(),format!("{} · {}",hit.file_path,size(hit.size_bytes)),cx)
                .on_click(cx.listener(move|s,_,w,cx|{
                    s.swarm.tab=Page::Catalog;
                    s.swarm.criteria=OpenFaceBrowseQuery{limit:Some(12),safe_only:s.swarm.criteria.safe_only,repo_type:dataset.then(||"dataset".into()),..Default::default()};
                    s.swarm.filter.update(cx,|f,cx|f.set_value(&id,w,cx));
                    s.search_swarm(0,cx);
                })));
        }
        body
    }

    fn package_view(&self,pkg:&OpenFaceBrowseRow,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let item=&pkg.item;
        let v=&self.swarm;
        let name=&item.repo_id;
        let license=item.license.as_deref().unwrap_or("License unknown");
        let publisher=if item.is_official_org{"Official publisher"}else{"Community publisher"};
        let note=format!("{} · {publisher}",count(item.locally_verified_witnesses,"verified witness","verified witnesses"));
        let short=middle(name,if self.narrow{32}else{88});
        let details=brief(&item.summary,if self.narrow{60}else{260});
        let mut card=panel(cx).gap_2().p_4()
            .child(section(if v.expanded{name.clone()}else{short.clone()}))
            .child(caption(format!("{} · {note}",if v.expanded{license.to_string()}else{middle(license,24)}),cx));
        if !details.is_empty(){card=card.child(div().text_sm().child(if v.expanded{item.summary.clone()}else{details.clone()}));}
        if &short!=name||license.chars().count()>24||details!=item.summary{
            card=card.child(h_flex().child(button("expand-repo",if v.expanded{"Show less"}else{"Full details"}).ghost().on_click(cx.listener(|s,_,_,cx|{s.swarm.expanded=!s.swarm.expanded;cx.notify();}))));
        }
        if let Some(org)=&item.typosquat_of{card=card.child(section(format!("The publisher name resembles {org}.")));}
        if !item.pickle_warning_files.is_empty()||item.has_python_code{card=card.child(section("Includes Python code or pickle files. Review them before use."));}
        let rev=item.revision.clone();
        let magnet=item.magnet_uri.clone();
        card=card.child(h_flex().gap_2().flex_wrap()
            .child(caption(format!("Revision {}",middle(&rev,24)),cx))
            .child(tool("copy-revision",Glyph::Copy,"Copy revision").on_click(cx.listener(move|s,_,_,cx|{copy(rev.clone(),cx);s.notice("Copied revision.",cx);})))
            .when(!magnet.is_empty(),|b|b.child(button("copy-magnet","Copy magnet").ghost().on_click(cx.listener(move|s,_,_,cx|{copy(magnet.clone(),cx);s.notice("Copied magnet link.",cx);})))));
        let paths=pkg.files.iter().map(|f|f.path.clone()).collect::<Vec<_>>();
        let includes=v.include.iter().cloned().collect::<Vec<_>>();
        let selection=select_files_for_include_patterns(&paths,&includes);
        let chosen=selection.as_ref().ok();
        let n=chosen.map_or(0,|p|p.len());
        let total=pkg.files.iter().filter(|f|chosen.is_some_and(|set|set.contains(&f.path))).fold(0u64,|a,f|a.saturating_add(f.size));
        let mut summary=panel(cx).p_4().gap_2().child(section(format!("{} of {} · {}",number(n),number(pkg.files.len()),size(total))));
        if !includes.is_empty() && n>includes.len(){summary=summary.child(caption("Includes required parts and notices.",cx));}
        if let Some(gb)=d.models.ram{
            summary=summary.child(caption(format!("{gb} GB memory{}",if total>(gb<<30){" · Selection exceeds physical memory"}else{" · Runtime needs additional space"}),cx));
        }
        if let Some(issue)=&pkg.download_issue{summary=summary.child(caption(brief(issue,190),cx));}
        else if let Err(e)=&selection{summary=summary.child(caption(e.to_string(),cx));}
        else if !downloads(&d.prefs){summary=summary.child(h_flex().child(self.link("share-connection","Connection",Area::Settings.home(),cx)));}
        else if n>0{
            let click=|p2p|{
                let sel=pkg.selection.clone();
                let inc=includes.clone();
                cx.listener(move|s,_,_,cx|{s.swarm.consent=None;s.desk.update(cx,|d,cx|d.share(Work::Download(sel.clone(),inc.clone(),p2p),cx));})
            };
            let busy=d.swarm.running.is_some();
            let public=d.swarm.status.as_ref().is_some_and(|s|s.worker_binary_available&&s.posture.p2p_allowed());
            summary=summary.child(h_flex().gap_2().flex_wrap()
                .child(button("share-get","Get via HTTPS").primary().disabled(busy).on_click(click(false)))
                .when(public,|h|h.child(button("share-p2p","Use peers…").disabled(busy).on_click(cx.listener(|s,_,_,cx|{s.swarm.consent=Some("peer".into());cx.notify();})))));
            if public && v.consent.as_deref()==Some("peer"){
                summary=summary.child(caption("Peers and trackers can see your IP address. This download runs outside Tor.",cx))
                    .child(h_flex().child(button("peer-go","Join and get").disabled(busy).on_click(click(true))));
            }
        }
        let q=v.files.query(cx);
        let rows=pkg.files.iter().filter(|f|q.is_empty()||f.path.to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (tools,rows)=v.files.page(&rows,self.narrow,cx);
        let mut files=panel(cx);
        for (i,f) in rows.iter().enumerate(){
            let path=f.path.clone();
            let sha=f.sha256.clone();
            let marked=v.include.contains(&path);
            let used=chosen.is_some_and(|set|set.contains(&path));
            let actions=h_flex().gap_1().flex_wrap()
                .child(tool(("pin-sha",i),Glyph::Copy,"Copy SHA-256").on_click(cx.listener(move|s,_,_,cx|{copy(sha.clone(),cx);s.notice("Copied SHA-256.",cx);})))
                .child(button(("pin-file",i),if marked{"Remove"}else if v.include.is_empty(){"Select"}else if used{"Required"}else{"Include"})
                    .disabled(!marked&&used&&!v.include.is_empty())
                    .on_click(cx.listener(move|s,_,_,cx|{
                        s.swarm.consent=None;
                        if !s.swarm.include.remove(&path){s.swarm.include.insert(path.clone());}
                        cx.notify();
                    })));
            if i!=0{files=files.child(divider(cx));}
            files=files.child(row(middle(&f.path,70),format!("{} · {}",size(f.size),middle(&f.sha256,24)),actions,self.narrow,cx));
        }
        v_flex().gap_3().w_full().child(card).child(summary)
            .when(!includes.is_empty(),|h|h.child(h_flex().child(button("pin-all","Use all files").on_click(cx.listener(|s,_,_,cx|{s.swarm.include.clear();s.swarm.consent=None;cx.notify();})))))
            .child(tools).child(files)
    }

    fn swarm_transfers(&self,mut body:Div,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let Some(status)=&d.swarm.status else{return body;};
        let busy=d.swarm.running.is_some();
        let peer=status.worker_binary_available&&status.posture.p2p_allowed();
        body=body.child(caption(if peer{"Peer sharing requires a separate choice for each model."}else{"The isolated peer helper is unavailable. HTTPS downloads remain separate."},cx));
        if status.live_transfers.is_empty()&&status.coordinator.installs.is_empty(){
            return body.child(section("No transfers yet")).child(caption("Choose a model in the catalog to review its exact files.",cx));
        }
        for t in status.live_transfers.iter().take(12){
            body=body.child(panel(cx).p_4().gap_1().child(section(t.repo_id.clone())).child(caption(format!("{} · {} · {} received · {} sent",t.kind,t.phase,size(t.downloaded_bytes),size(t.uploaded_bytes)),cx))
                .when_some(t.error.clone(),|c,e|c.child(caption(brief(&e,140),cx))));
        }
        for (i,(id,install)) in status.coordinator.installs.iter().enumerate(){
            let key=id.clone();
            let folder=install.runtime_view_dir.clone();
            let mut card=panel(cx).p_4().gap_2().child(section(install.repo_id.clone().unwrap_or_else(||key.clone())))
                .child(caption(format!("{} · {} · {}",size(install.total_bytes),count(install.files.len(),"file","files"),install.license_spdx.as_deref().unwrap_or("No license recorded")),cx))
                .child(h_flex().gap_1().flex_wrap().child(button(("install-path",i),"Show folder").on_click(move|_,_,cx|cx.reveal_path(&folder))).child(button(("hf-export",i),"Copy to HF cache").disabled(busy).on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.share(Work::Export(key.clone()),cx))))));
            if peer && downloads(&d.prefs)&&!status.seed_blocks.contains_key(id){
                let key=id.clone();
                if self.swarm.consent.as_ref()==Some(id){
                    card=card.child(caption("Public peers can see your IP address and download these weights at up to 1 MB/s. This runs outside Tor.",cx))
                        .child(h_flex().child(button(("allow-seed",i),"Start public sharing").disabled(busy).on_click(cx.listener(move|s,_,_,cx|{s.swarm.consent=None;s.desk.update(cx,|d,cx|d.share(Work::Seed(key.clone()),cx));}))));
                }else{
                    card=card.child(h_flex().child(button(("seed",i),"Share…").disabled(busy).on_click(cx.listener(move|s,_,_,cx|{s.swarm.consent=Some(key.clone());cx.notify();}))));
                }
            }
            body=body.child(card);
        }
        body
    }
}
impl Workspace{
    fn scan_weights(&self,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:false,directories:true,multiple:false,prompt:Some("Find matching weights".into())});
        cx.spawn(async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else{return;};
            let Some(path)=paths.pop() else{return;};
            let Ok((root,generation))=weak.update(cx,|s,cx|{
                s.swarm.scanning=true;
                s.swarm.matched=None;
                s.swarm.local.reset();
                cx.notify();
                (s.desk.read(cx).host.root.clone(),s.swarm.revision)
            })else{return;};
            let results=smol::unblock(move||storage_interop::scan_local_dirs_for_cross_seed(&root,&[path],None).map_err(|e|e.to_string())).await;
            let _=weak.update(cx,|s,cx|{
                s.swarm.matched=Some(if generation==s.swarm.revision{results}else{Err("The catalog changed. Scan again.".into())});
                s.swarm.scanning=false;
                cx.notify();
            });
        }).detach();
    }
    fn swarm_local(&self,mut body:Div,cx:&Context<Self>)->Div{
        let v=&self.swarm;
        let sw=&self.desk.read(cx).swarm;
        let Some(status)=&sw.status else{return body;};
        if status.snapshot_info.is_none(){return body.child(caption("Save an offline catalog to find weights in a folder.",cx));}
        body=body.child(panel(cx).p_4().gap_3()
            .child(section("Reuse weights you have"))
            .child(caption("Compare files in one model folder with the saved catalog. Cloak caches paths and hashes here. Copying a match leaves the originals in place and sharing off.",cx))
            .child(h_flex().child(button("scan-weights","Choose folder…").disabled(v.scanning).on_click(cx.listener(|s,_,_,cx|s.scan_weights(cx))))));
        if v.scanning{return body.child(caption("Checking sizes and verifying matches…",cx));}
        let r=match &v.matched{Some(Ok(r))=>r,Some(Err(e))=>return body.child(caption(brief(e,180),cx)),None=>return body};
        body=body.child(caption(format!("{} reviewed · {} · {} matched",count(r.stats.files_visited,"file","files"),count(r.stats.matched_repos,"repository","repositories"),size(r.stats.matched_bytes)),cx));
        if r.matches.is_empty(){return body;}
        let q=v.local.query(cx);
        let matches=r.matches.iter().filter(|m|q.is_empty()||m.repo_id.to_lowercase().contains(&q)).collect::<Vec<_>>();
        let (tools,records)=v.local.page(&matches,self.narrow,cx);
        body=body.child(tools);
        for (i,m) in records.iter().enumerate(){
            let mut card=panel(cx).gap_2().p_4().child(section(m.repo_id.clone()))
                .child(caption(format!("{} of {} files · {} · {}",m.matched_files.len(),m.total_files,size(m.matched_bytes),m.license.as_deref().unwrap_or("Unknown license")),cx));
            let installed=m.already_installed||status.coordinator.installs.values().any(|t|t.repo_id.as_deref()==Some(&m.repo_id)&&t.files.len()==m.total_files&&t.files.iter().all(|f|m.matched_files.iter().any(|v|v.sha256==f.sha256)));
            if installed{card=card.child(caption("Already saved.",cx));}
            else if !m.full_match{card=card.child(caption("Some files are missing from this folder.",cx));}
            else if !m.seeding_eligible{card=card.child(caption(m.seeding_denial_reason.clone().unwrap_or_else(||"This license doesn’t allow staging for sharing.".into()),cx));}
            else{
                let entry=(*m).clone();
                card=card.child(h_flex().child(button(("weights-stage",i),"Save verified copy").disabled(sw.running.is_some())
                    .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.share(Work::Stage(entry.clone()),cx))))));
            }
            body=body.child(card);
        }
        body
    }
}
