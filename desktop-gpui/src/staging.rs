use crate::{Workspace,project::hash,taskmarket::Brief,ui::*};
use cloak_core::taskmarket as tm;
use std::{path::{Path,PathBuf},sync::Arc};

pub struct Inspection{
    report:tm::CheckReport,
    safety:tm::BriefSafetyReport,
    privacy:tm::ArtifactLeakScan,
    digest:String,
}
impl Inspection{
    pub fn new(bytes:&[u8],rules:&[tm::TaskCheckSpec])->Self{
        Self{
            report:tm::run_narrow_checks(bytes,rules),
            safety:tm::scan_submission_bytes_for_safety(bytes),
            privacy:tm::scan_for_disclosure(bytes,&[],&[]),
            digest:hash(bytes),
        }
    }

    pub fn view(&self,cx:&App)->Div{
        let report=&self.report;
        let status=if report.results.is_empty(){"No file checks supplied"}else if report.has_unsupported{"Some checks can’t run here"}else if report.passed{"File checks passed"}else{"Review the results"};
        let mut body=v_flex().min_w_0().gap_2().child(section(status));
        for result in &report.results{
            let state=match result.status{tm::CheckStatus::Passed=>"Pass",tm::CheckStatus::Failed=>"Check",tm::CheckStatus::Unsupported=>"Skipped"};
            let text=if result.status==tm::CheckStatus::Unsupported{"External commands stay off."}else{&result.detail};
            body=body.child(caption(format!("{state} · {text}"),cx));
        }
        let p=&self.privacy;
        if self.safety.flagged{
            body=body.child(section(format!("Review before sharing · {} risk",self.safety.risk_level)))
                .child(caption(self.safety.reasons.join("\n"),cx));
        }
        let note=if p.binary_unscanned{"This file isn’t plain text. Cloak can’t inspect its content for private details.".into()}
            else if p.findings.is_empty(){"No recognized private details in the text. Review the contents before sharing.".into()}
            else{format!("Possible private details\n{}",p.findings.join("\n"))};
        body.child(caption(note,cx)).child(caption(format!("SHA-256 · {}",self.digest),cx))
    }
}
pub struct Stage{
    name:String,
    before:String,
    metadata:tm::MetadataScrubReport,
    bytes:Arc<Vec<u8>>,
    checks:Inspection,
}

impl Stage{
    fn inspect(root:&Path,path:&Path,brief:&Brief)->Result<Self,String>{
        let name=path.file_name().and_then(|n|n.to_str()).ok_or("Pick a file with a readable name.")?.to_owned();
        let (_,data)=tm::read_safe_mcp_staging_bytes(root,path,32<<20,false).ok()
            .ok_or("Choose a readable local file of 32 MB or less.")?;
        let before=hash(&data);
        let (bytes,metadata)=tm::scrub_deliverable_metadata(&data,"",&name);
        let checks=Inspection::new(&bytes,&brief.task.checks);
        Ok(Self{name,before,metadata,bytes:Arc::new(bytes),checks})
    }
}

#[derive(Default)]
pub struct Review{
    job:Option<Task<()>>,
    file:Option<Result<Stage,String>>,
    folder:Option<Result<PathBuf,String>>,
}
impl Workspace{
    pub fn stage_actions(&self,item:&Arc<Brief>,cx:&Context<Self>)->Div{
        let state=self.work.tasks.review.get(&item.key);
        let busy=state.is_some_and(|s|s.job.is_some());
        let file=item.clone();
        let folder=item.clone();
        let mut body=panel(cx).p_4().gap_3().child(section("Work with files"))
            .child(caption("Inspect a deliverable locally or save the public brief and checks in a new folder. No commands will run. Your original file stays unchanged.",cx))
            .child(h_flex().flex_wrap().gap_2()
                .child(button("stage-file","Check a file…").icon(Glyph::FileCheck).disabled(busy)
                    .on_click(cx.listener(move|s,_,_,cx|s.pick_work_file(file.clone(),false,cx))))
                .child(button("work-folder","Create work folder…").icon(Glyph::FolderOpen).disabled(busy)
                    .on_click(cx.listener(move|s,_,_,cx|s.pick_work_file(folder.clone(),true,cx)))));
        let Some(state)=state else{return body;};
        if busy{body=body.child(caption("Preparing the local copy…",cx));}
        if let Some(result)=&state.folder{
            match result{
                Ok(path)=>{
                    let folder=path.clone();
                    body=body.child(row("Work folder created",path.display().to_string(),
                        button("locate-work","Show").on_click(move|_,_,cx|cx.reveal_path(&folder)),self.narrow,cx));
                }
                Err(e)=>body=body.child(caption(e.clone(),cx).text_color(cx.theme().danger)),
            }
        }
        match &state.file{
            None=>body,
            Some(Err(e))=>body.child(caption(e.clone(),cx).text_color(cx.theme().danger)),
            Some(Ok(file))=>{
                let info=&file.metadata;
                let note=if let Some(warn)=&info.warning{warn.clone()}else if info.scrubbed{
                    format!("Removed metadata from {} in the staged copy.",info.removed_fields.join(", "))
                }else{"No metadata was removed.".into()};
                body=body.child(divider(cx)).child(section(file.name.clone()))
                    .child(caption(format!("{} · {} bytes · {note}",info.format.to_ascii_uppercase(),number(file.bytes.len())),cx));
                if file.checks.digest!=file.before{
                    body=body.child(caption(format!("Original SHA-256 · {}",file.before),cx));
                }
                let name=file.name.clone();
                let data=file.bytes.clone();
                let key=item.key.clone();
                body=body.child(file.checks.view(cx))
                    .child(h_flex().flex_wrap().gap_2()
                        .when(info.scrubbed,|v|v.child(button("write-staged","Save reviewed copy…")
                            .on_click(cx.listener(move|s,_,_,cx|s.export_work(format!("Reviewed {name}"),data.clone(),cx)))))
                        .child(button("unstage","Clear file").disabled(busy).on_click(cx.listener(move|s,_,_,cx|{
                            if let Some(review)=s.work.tasks.review.get_mut(&key){review.file=None;cx.notify();}
                        }))));
                if let Ok(text)=std::str::from_utf8(&file.bytes){
                    let end=text.floor_char_boundary(text.len().min(16384));
                    body=body.child(section(if end<text.len(){"Text preview · First 16 KB"}else{"Text preview"}))
                        .child(self.text_sections("staged-text",&text[..end],cx));
                }
                body
            }
        }
    }

    fn pick_work_file(&mut self,item:Arc<Brief>,folder:bool,cx:&mut Context<Self>){
        let key=item.key.clone();
        let data_root=self.desk.read(cx).host.root.clone();
        let entry=self.work.tasks.review.entry(key.clone()).or_default();
        let picker=cx.prompt_for_paths(PathPromptOptions{files:!folder,directories:folder,multiple:false,prompt:Some(if folder{"Create here"}else{"Inspect"}.into())});
        entry.job=Some(cx.spawn(async move|weak,cx|{
            let selected=picker.await;
            let path=match selected{
                Ok(Ok(Some(mut paths))) if !paths.is_empty()=>Some(paths.remove(0)),
                _=>None,
            };
            let result=if let Some(path)=path{
                smol::unblock(move||if folder{
                    (None,Some(prepare_directory(&path,&item)))
                }else{
                    (Some(Stage::inspect(&data_root,&path,&item)),None)
                }).await
            }else{(None,None)};
            let _=weak.update(cx,|s,cx|if let Some(review)=s.work.tasks.review.get_mut(&key){
                if let Some(file)=result.0{review.file=Some(file);}
                if let Some(folder)=result.1{review.folder=Some(folder);}
                review.job=None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn export_work(&self,name:String,data:Arc<Vec<u8>>,cx:&mut Context<Self>){
        let Some(user)=directories::UserDirs::new()else{return;};
        let picker=cx.prompt_for_new_path(user.document_dir().unwrap_or(user.home_dir()),Some(&name));
        cx.spawn(async move|weak,cx|{
            let Ok(Ok(Some(path)))=picker.await else{return;};
            let result=smol::unblock(move||crate::library::save_copy(&path,&data)).await;
            let _=weak.update(cx,|s,cx|s.notice(if result.is_ok(){"Saved a copy."}else{"Couldn’t save the copy. Use a new filename in a writable folder."},cx));
        }).detach();
    }
}

fn prepare_directory(root:&Path,item:&Brief)->Result<PathBuf,String>{
    let stage=tempfile::Builder::new().prefix("Cloak task ").tempdir_in(root)
        .map_err(|_|"Choose a writable folder.")?;
    let files=tm::create_isolated_workspace_in(stage.path(),&item.task).map_err(|_|"Couldn’t prepare this brief.")?;
    let output=root.join(format!("Cloak task {} · {}",item.chain,crate::chat::fresh()));
    std::fs::rename(&files.workspace_path,&output).map_err(|_|"Couldn’t move the work folder into place.")?;
    Ok(output)
}
