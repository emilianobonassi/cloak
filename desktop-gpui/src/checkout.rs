use crate::{Workspace,ui::*,workbench::Document,yukon::{Study,stamp}};
use cloak_core::yukon::{self as y,YukonCheckoutInspectReply as Report,YukonCheckoutEntry as File};
use std::{collections::BTreeMap,sync::Arc};

pub struct Files{
    group:usize,
    report:Option<Arc<Report>>,
    previous:Option<Arc<Report>>,
    browse:Browse,changes:bool,selected:Option<String>,
    error:Option<String>,job:Option<Task<()>>,
}
impl Files{
    pub fn new(track:&y::YukonTrack,report:Option<Arc<Report>>,w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let group=report.as_ref().and_then(|r|track.editable_paths.as_ref()?.chunks(16).position(|paths|paths.join(", ")==r.scope_label)).unwrap_or_default();
        Self{group,report,previous:None,browse:Browse::new(w,cx),changes:false,selected:None,error:None,job:None}
    }
}

fn differences<'a>(new:&'a Report,old:Option<&'a Report>)->BTreeMap<&'a str,(&'a File,&'static str)>{
    let mut items=BTreeMap::new();
    if let Some(prior)=old{
        for f in &prior.files{items.insert(f.id.as_str(),(f,"Removed"));}
    }
    for f in &new.files{
        let state=match items.get(f.id.as_str()){
            Some((before,_))if *before==f=>"Unchanged",
            Some(_)=>"Changed",
            None if old.is_some()=>"Added",
            None=>"Reviewed",
        };
        items.insert(&f.id,(f,state));
    }
    items
}

impl Workspace{
    fn check_files(&mut self,cx:&mut Context<Self>){
        let Some(id)=self.route.detail.clone()else{return;};
        let Some(item)=self.study_mut()else{return;};
        let track=&item.data.track;
        let mut paths=track.editable_paths.as_deref().unwrap_or_default().chunks(16).nth(item.files.group).unwrap_or_default().to_vec();
        let arm=track.can_inspect.then(||track.pilot.as_deref()==Some("arm"));
        if arm.is_some(){paths.clear();}
        let files=&mut item.files;
        files.error=None;
        let picker=cx.prompt_for_paths(PathPromptOptions{files:false,directories:true,multiple:false,prompt:Some("Review project".into())});
        files.job=Some(cx.spawn(async move|weak,cx|{
            let result=match picker.await{
                Ok(Ok(Some(mut folders))) if !folders.is_empty()=>{
                    let root_dir=folders.remove(0);
                    Some(smol::unblock(move||y::inspect_checkout(y::YukonCheckoutInspectRequest{root_dir,arm,editable_paths:paths}).map_err(|e|e.message)).await)
                }
                Ok(Ok(_))=>None,
                _=>Some(Err("The folder picker couldn’t open. Try again.".into())),
            };
            let _=weak.update(cx,|s,cx|{
                if let Some(a)=s.work.yukon.studies.get_mut(&id){
                    let f=&mut a.files;f.job=None;
                    match result{
                        None=>{},
                        Some(Err(message))=>f.error=Some(message),
                        Some(Ok(report))=>{
                            f.previous=f.report.take().filter(|old|old.scope_label==report.scope_label);
                            f.report=Some(Arc::new(report));f.browse.reset();f.selected=None;f.changes=false;
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn checkout_page(&self,item:&Study,cx:&Context<Self>)->Div{
        let t=&item.data.track;let files=&item.files;
        let busy=files.job.is_some();
        let paths=t.editable_paths.as_deref().unwrap_or_default();
        let groups=paths.len().div_ceil(16);
        let scope=paths.chunks(16).nth(files.group).unwrap_or_default();
        let can_read=t.can_inspect||!scope.is_empty();
        let hint=if t.can_inspect{"Cloak checks benchmark.json against the pinned version, then reads the allowed directory."}
            else if paths.len()>16{"Review one group of paths at a time. Saving a review keeps only the group shown. The project revision is unverified."}
            else if paths.is_empty(){"No editable paths are listed for this track."}
            else{"The project revision is unverified. Review the paths before choosing your project."};
        let mut card=panel(cx).p_4().gap_3().child(section("Review project files")).child(caption(hint,cx));
        if groups>1{
            let mut nav=h_flex().flex_wrap().gap_2();
            for (id,label,index)in [("prior-scope","Previous",files.group.saturating_sub(1)),("next-scope","Next",files.group+1)]{
                nav=nav.child(button(id,label).disabled(busy||index==files.group||index>=groups).on_click(cx.listener(move|s,_,_,cx|{
                    if let Some(a)=s.study_mut(){a.files.group=index;a.files.error=None;a.files.selected=None;cx.notify();}
                })));
            }
            let range=format!("Group {} of {} · paths {}–{} of {}",files.group+1,groups,files.group*16+1,files.group*16+scope.len(),paths.len());
            card=card.child(section(range)).child(nav);
        }
        if !scope.is_empty(){card=card.child(self.text_sections("inspect-scope",&scope.join("\n"),cx));}
        if can_read{
            card=card.child(caption("Cloak checks file sizes and fingerprints and scans text for private data. Up to 16 MiB and 4,096 entries. Nothing is run, edited or uploaded.",cx))
                .child(h_flex().child(button("choose-checkout",if busy{"Reviewing…"}else{"Choose folder…"}).primary().disabled(busy)
                    .on_click(cx.listener(|s,_,_,cx|s.check_files(cx)))));
        }
        if let Some(error)=&files.error{
            card=card.child(caption(error.clone(),cx).text_color(cx.theme().danger));
            if files.report.is_some(){card=card.child(caption("The previous review is unchanged.",cx));}
        }
        let mut body=stack().child(card);
        let Some(report)=files.report.as_deref()else{return body;};
        if groups>1&&scope.join(", ")!=report.scope_label{
            return body.child(caption("No review for this group. The last group stays available until you review another.",cx));
        }
        if groups>1{body=body.child(caption("Partial size only. Other groups count toward the same upload limit.",cx));}
        let max=t.max_submission_bytes;
        let bytes=report.total_bytes;
        let size=match max{
            Some(limit)if bytes as u64>limit=>format!("{} bytes · {} over the file budget",number(bytes),number(bytes-limit as usize)),
            Some(limit)=>format!("{} of {} bytes",number(bytes),number(limit as usize)),
            None=>format!("{} bytes · upload limit unknown",number(bytes)),
        };
        let label=if report.manifest_verified{"Pinned manifest matched"}else{"Revision unverified"};
        let tools=h_flex().gap_2().flex_wrap()
            .child(button("keep-review","Save review").disabled(busy).on_click(cx.listener(|s,_,_,cx|{
                if let Some(i)=s.study()&&i.files.report.is_some(){
                    let mut data=i.data.clone();data.inspection=i.files.report.clone();
                    s.keep_work(Document::Study(Arc::new(data)),cx);
                }
            })));
        let mut status=panel(cx).child(row(label,format!("{} · {size}\n{}",count(report.files.len(),"file","files"),stamp(&report.inspected_at)),tools,self.narrow,cx));
        let mut details=v_flex().w_full().p_4().gap_2();
        if let Some(max)=max.filter(|n|*n>0){
            let pct=bytes as f32/max as f32;
            details=details.child(div().w_full().h(px(5.)).bg(cx.theme().muted).rounded_full().child(div().w(relative(pct.min(1.))).h_full().rounded_full().bg(if pct>1.{cx.theme().danger}else{cx.theme().primary})));
        }
        let binary=report.files.iter().filter(|f|f.binary).count();
        let findings=&report.preflight_findings;
        let line=if findings.is_empty(){"No matches in scanned text.".into()}else{format!("{} in scanned text.",count(findings.len(),"match","matches"))};
        details=details.child(caption(format!("{line} {binary} binary files skipped. A saved review keeps relative paths, findings and hashes. File contents stay in the project."),cx));
        if !findings.is_empty(){
            let list=findings.iter().map(|f|format!("{} · line {} · {}",f.path,f.line,f.kind)).collect::<Vec<_>>().join("\n");
            details=details.child(self.text_sections("local-findings",&list,cx));
        }
        status=status.child(divider(cx)).child(details);
        body=body.child(status);
        let entries=differences(report,files.previous.as_deref());
        if let Some(before)=&files.previous{
            let changed=entries.values().filter(|(_,v)|*v!="Unchanged").count();
            let label=if files.changes{"Show all"}else{"Changes only"};
            body=body.child(panel(cx).child(row(count(changed,"difference","differences"),format!("Compared with the review from {}",stamp(&before.inspected_at)),
                button("checkout-changes",label).on_click(cx.listener(|s,_,_,cx|{
                    if let Some(i)=s.study_mut(){let f=&mut i.files;f.changes=!f.changes;f.browse.reset();f.selected=None;}cx.notify();
                })),self.narrow,cx)));
        }
        let q=files.browse.query(cx);
        let rows=entries.values().filter(|(entry,status)|(!files.changes||*status!="Unchanged")&&(q.is_empty()||entry.id.to_lowercase().contains(&q)||entry.digest.contains(&q))).collect::<Vec<_>>();
        let (bar,visible)=files.browse.page(&rows,self.narrow,cx);
        body=body.child(bar);
        let mut list=panel(cx);
        for(i,(file,status))in visible.iter().enumerate(){
            let name=file.id.clone();let open=files.selected.as_ref()==Some(&name);
            if i>0{list=list.child(divider(cx));}
            list=list.child(row(middle(&name,68),format!("{status} · {} bytes · {}",number(file.bytes),if file.binary{"Binary"}else{"Text"}),
                button(("file-hash",i),if open{"Hide"}else{"Details"}).on_click(cx.listener(move|s,_,_,cx|{
                    if let Some(item)=s.study_mut(){item.files.selected=(!open).then(||name.clone());}cx.notify();
                })),self.narrow,cx));
            if open{
                let hash=file.digest.clone();
                let mut report=format!("{}\nSHA-256 · {}",file.id,hash);
                if *status=="Changed"&&let Some(f)=files.previous.as_ref().and_then(|p|p.files.iter().find(|r|r.id==file.id)){
                    report.push_str(&format!("\nPrevious · {}",f.digest));
                    if f.executable!=file.executable{report.push_str("\nThe executable permission changed.");}
                }
                list=list.child(v_flex().px_4().pb_3().gap_2().child(self.text_sections("review-details",&report,cx)).child(h_flex()
                    .child(button("checkout-copy","Copy SHA-256").on_click(cx.listener(move|s,_,_,cx|{copy(hash.clone(),cx);s.notice("File fingerprint copied.",cx);})))));
            }
        }
        body.when(!visible.is_empty(),|v|v.child(list))
    }
}
