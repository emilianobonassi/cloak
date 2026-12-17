use crate::{Workspace,poidh,ui::*};
use cloak_core::{poidh as p,privacy_shield::PrivacyShieldPolicy,taskmarket as tm};
use gpui_kit::component::input::{Textarea,TextareaState};
use std::{path::Path,sync::Arc};

struct Checked{
    file:p::PoidhProofPreflightReport,
    preview:Option<Arc<Image>>,
    data:Arc<Vec<u8>>,
    terms:String,
}

fn inspect(root:&Path,path:&Path,terms:String)->Result<Checked,String>{
    let (_,bytes)=tm::read_safe_mcp_staging_bytes(root,path,p::MAX_PROOF_PREFLIGHT_BYTES,false)
        .map_err(|_|"Choose a readable, non-sensitive file up to 25 MB.")?;
    let private=PrivacyShieldPolicy::parse_private_terms(&terms);
    let name=path.file_name().and_then(|n|n.to_str()).unwrap_or("Proof");
    let (data,file)=p::preflight_proof_bytes(&bytes,"",name,&private,&[]).map_err(|_|"This file is empty or couldn’t be inspected.")?;
    let preview=poidh::raster(&data);
    Ok(Checked{file,preview,data:Arc::new(data),terms})
}
pub struct Evidence{
    pub note:Entity<TextareaState>,terms:Entity<TextareaState>,link:Entity<TextareaState>,
    checked:Option<Result<Checked,String>>,job:Option<Task<()>>,
}

impl Evidence{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let mut area=|hint:&'static str,rows|{
            let field=cx.new(|cx|TextareaState::new(w,cx).auto_grow(rows,6).placeholder(hint));
            cx.subscribe(&field,|_,_,e:&InputEvent,cx|if matches!(e,InputEvent::Change){cx.notify();}).detach();
            field
        };
        Self{note:area("What will your proof show?",3),terms:area("Local names to check for, separated by commas",1),
            link:area("Optional https:// or ipfs:// link",1),checked:None,job:None}
    }
}

impl Workspace{
    fn proof_input(&mut self,key:&str)->Option<&mut Evidence>{
        if key=="local"{Some(&mut self.work.photos.local)}
        else{self.work.photos.details.get_mut(key).map(|b|&mut b.draft)}
    }

    fn choose_proof(&mut self,key:String,cx:&mut Context<Self>){
        let root=self.desk.read(cx).host.root.clone();
        let Some(form)=self.proof_input(&key)else{return;};
        let terms=form.terms.read(cx).value().to_string();
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Check proof".into())});
        form.job=Some(cx.spawn(async move|weak,cx|{
            let result=match picker.await{
                Ok(Ok(Some(paths))) if !paths.is_empty()=>Some(smol::unblock(move||inspect(&root,&paths[0],terms)).await),
                Ok(Ok(_))=>None,
                _=>Some(Err("The file picker couldn’t open. Try again.".into())),
            };
            let _=weak.update(cx,|s,cx|if let Some(form)=s.proof_input(&key){
                form.job=None;
                if result.is_some(){form.checked=result;}
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub fn proof_review(&self,key:&str,form:&Evidence,cx:&Context<Self>)->Div{
        let id=key.to_owned();
        let busy=form.job.is_some();
        let mut body=panel(cx).p_4().gap_3().child(section("Check proof locally"))
            .child(caption("Inspect a copy for metadata and review text for private details. The original stays unchanged. No upload or claim.",cx))
            .child(Textarea::new(&form.terms).accessibility_id("photo-private").aria_label("Names to keep private"))
            .child(h_flex().child(button("choose-proof",if busy{"Checking…"}else{"Check proof file…"}).primary().disabled(busy)
                .on_click(cx.listener(move|s,_,_,cx|s.choose_proof(id.clone(),cx)))));
        if let Some(result)=&form.checked&&!busy{
            match result{
                Err(e)=>body=body.child(caption(e.clone(),cx).text_color(cx.theme().danger)),
                Ok(value) if value.terms!=form.terms.read(cx).value().as_ref()=>body=body.child(caption("Private names changed. Choose the file again to update your review.",cx)),
                Ok(value)=>{
                    let file=&value.file;
                    body=body.child(section(file.file_name.clone())).child(caption(format!("{} · {} original bytes · {} reviewed bytes",
                        file.format.to_ascii_uppercase(),number(file.original_size_bytes),number(file.scrubbed_size_bytes)),cx));
                    if let Some(picture)=&value.preview{body=body.child(poidh::image_view(picture,196.));}
                    if file.metadata_report.scrubbed{
                        body=body.child(caption(format!("Removed metadata · {}",file.metadata_report.removed_fields.join(", ")),cx));
                    }else{body=body.child(caption("No metadata removed.",cx));}
                    let note=if file.leak_scan.binary_unscanned{"Text scanning does not cover this format. Inspect faces, locations and visible text yourself."}
                        else if file.ready{"No recognized private details found. Review the full file before using it."}
                        else{"Review the findings before using this proof."};
                    body=body.child(caption(note,cx));
                    if !file.blockers.is_empty(){
                        body=body.child(section("Check these findings")).child(caption(file.blockers.iter().map(|b|b.trim_start_matches("Blocked: ").replace("PII findings","personal details").replace("PII finding","personal detail")).collect::<Vec<_>>().join("\n"),cx));
                    }
                    let name=file.file_name.clone();
                    let data=value.data.clone();
                    let digest=file.scrubbed_sha256.clone();
                    let remove=key.to_string();
                    body=body.child(caption(format!("Reviewed SHA-256 · {digest}"),cx))
                        .child(h_flex().flex_wrap().gap_2()
                            .when(file.metadata_report.scrubbed,|v|v.child(button("proof-save","Save reviewed copy…")
                                .on_click(cx.listener(move|s,_,_,cx|s.export_work(format!("Reviewed {name}"),data.clone(),cx)))))
                            .child(button("copy-proof-hash","Copy hash").on_click(cx.listener(move|s,_,_,cx|{copy(digest.clone(),cx);s.notice("Reviewed file hash copied",cx);})))
                            .child(button("clear-proof","Clear file").on_click(cx.listener(move|s,_,_,cx|if let Some(form)=s.proof_input(&remove){form.checked=None;cx.notify();}))));
                }
            }
        }
        body=body.child(divider(cx)).child(section("Proof link"))
            .child(caption("Check the address without opening it.",cx))
            .child(Textarea::new(&form.link).accessibility_id("proof-link").aria_label("Proof address"));
        let text=form.link.read(cx).value();
        if !text.trim().is_empty(){
            let note=match p::validate_proof_url(&text){
                Ok(v) if v.allowed=>if v.warnings.is_empty(){format!("{} address recognized. The content hasn’t been opened.",v.scheme.to_uppercase())}else{v.warnings.join("\n")},
                _=>"Use a public HTTPS or IPFS address without sign-in information.".into(),
            };
            body=body.child(caption(note,cx));
        }
        body
    }
}
