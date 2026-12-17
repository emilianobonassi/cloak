//! Review a chosen delivery in memory. The shelf keeps only the hash,
//! observation time, byte count and optional public job reference.
use super::*;
use cloak_core::{privacy_shield::{PrivacyShield,RedactionMap},taskmarket as tm};
use std::path::Path;
use uuid::Uuid;

#[derive(Clone,Serialize,Deserialize)]
pub(super) struct Checksum{
    digest:String,size:usize,checked:DateTime<Utc>,job:Option<Uuid>,
}

struct Inspection{
    file:Checksum,
    concerns:usize,
    preview:Option<String>,
    clipped:bool,
}

fn inspect(root:&Path,path:&Path,job:Option<Uuid>)->Result<Inspection,String>{
    let (_,bytes)=tm::read_safe_mcp_staging_bytes(root,path,4<<20,false)
        .map_err(|_|"Choose a readable document up to 4 MiB outside private app folders.".to_owned())?;
    let file=Checksum{digest:tm::sha256_hex_bytes(&bytes),size:bytes.len(),checked:Utc::now(),job};
    let report=tm::scan_submission_bytes_for_safety(&bytes);
    let mut clipped=false;
    let preview=std::str::from_utf8(&bytes).ok().filter(|t|!t.contains('\0')).and_then(|t|{
        let end=t.floor_char_boundary(16384);
        let clean=PrivacyShield::strip_invisible_smuggling_chars(&t[..end]);
        let (scrubbed,_)=PrivacyShield::scrub_secrets(&clean);
        let (masked,_)=RedactionMap::new().mask(&scrubbed,&[]);
        let mut chars=masked.chars().filter(|&c|!c.is_control()||matches!(c,'\n'|'\r'|'\t'));
        let preview=chars.by_ref().take(4000).collect::<String>();
        clipped=end<t.len()||chars.next().is_some();
        Some(preview)
    });
    Ok(Inspection{file,concerns:report.reasons.len(),preview,clipped})
}

pub(super) struct Delivery{
    expected:Entity<InputState>,
    job:Option<Uuid>,
    reference:Option<Checksum>,
    result:Option<Result<Inspection,String>>,
}

impl Delivery{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{expected:field("","64 hex digits",w,cx),job:None,reference:None,result:None}
    }
    pub(super) fn clear(&mut self){self.result=None;}
    pub(super) fn start(&mut self,job:Option<Uuid>,reference:Option<Checksum>,w:&mut Window,cx:&mut Context<Workspace>){
        self.result=None;
        self.job=reference.as_ref().and_then(|c|c.job).or(job);
        self.expected.update(cx,|v,cx|v.set_value(reference.as_ref().map(|c|c.digest.clone()).unwrap_or_default(),w,cx));
        self.reference=reference;
    }
}

impl Workspace{
    fn choose_delivery(&mut self,w:&mut Window,cx:&mut Context<Self>){
        if self.work.busy(){self.work.stop();cx.notify();return;}
        let picker=work_file("Review deliverable",cx);
        let root=self.desk.read(cx).host.root.clone();
        let target=&mut self.work.providers.imd.delivery;
        target.clear();
        let job=target.job;
        self.read_work(w,cx,async move{
            let Some(path)=picker.await? else{return Ok(None)};
            smol::unblock(move||inspect(&root,&path,job)).await.map(Some)
        },|s,result,_,_|s.work.providers.imd.delivery.result=result.transpose());
    }
    pub(super) fn delivery_view(&self,body:Div,cx:&Context<Self>)->Div{
        let d=&self.work.providers.imd.delivery;
        let input=d.expected.read(cx).value();
        let raw=input.trim();
        let expected=raw.strip_prefix("0x").or_else(||raw.strip_prefix("0X")).unwrap_or(raw);
        let valid=expected.len()==64&&expected.bytes().all(|c|c.is_ascii_hexdigit());
        let busy=self.work.busy();
        let mut card=panel(cx).p_3().gap_2().child(section("Review a delivery"))
            .child(caption("Choose a local file up to 4 MiB. Cloak reads it here without running, copying or uploading it.",cx));
        if let Some(job)=d.job{
            card=card.child(caption("Public job reference · for your records",cx))
                .child(self.text_sections("imd-job-id",&job.to_string(),cx));
        }
        card=card.child(caption("Expected SHA-256 · optional",cx))
            .child(Input::new(&d.expected).text_align(TextAlign::Left).id("imd-expected").aria_label("Expected SHA-256").small().w_full());
        if let Some(reference)=&d.reference&&expected.eq_ignore_ascii_case(&reference.digest){
            card=card.child(caption(format!("Saved checksum · {} · {} bytes",stamp(reference.checked),number(reference.size)),cx));
        }else if !raw.is_empty()&&!valid{
            card=card.child(caption("Enter 64 hexadecimal digits or clear the field to skip comparison.",cx).text_color(cx.theme().danger));
        }
        let choose=button("imd-file",if busy{"Cancel"}else{"Choose file…"}).primary()
            .on_click(cx.listener(|s,_,w,cx|s.choose_delivery(w,cx)));
        let mut actions=line().child(choose).children(d.job.and_then(|j|self.back_to_job(j,cx)));
        if !busy&&(d.result.is_some()||d.job.is_some()||!raw.is_empty()){
            actions=actions.child(button("imd-reset","Clear").on_click(cx.listener(|s,_,w,cx|{
                s.work.providers.imd.delivery.start(None,None,w,cx);cx.notify();
            })));
        }
        let body=body.child(card.child(actions));
        let info=match &d.result{
            Some(Ok(i))=>i,
            Some(Err(e))=>return body.child(caption(e.clone(),cx).text_color(cx.theme().danger)),
            None=>return body,
        };
        let file=&info.file;
        let differs=valid&&!expected.eq_ignore_ascii_case(&file.digest);
        let state=if !valid{"File checksum"}else if differs{"Checksums differ"}else{"Checksums match"};
        let saved=file.clone();
        let save=button("imd-save-hash","Save checksum").disabled(self.work.providers.shelf.busy)
            .on_click(cx.listener(move|s,_,_,cx|{
                let job=saved.job.map(|id|format!("Job {} · ",middle(&id.to_string(),14))).unwrap_or_default();
                let label=format!("{job}SHA-256 · {} · {} bytes",middle(&saved.digest,18),number(saved.size));
                s.store_copy(label,shelf::Document::Checksum(saved.clone()),cx);
            }));
        let mut result=panel(cx).p_3().gap_2().child(section(state).when(differs,|v|v.text_color(cx.theme().danger)))
            .child(caption(format!("{} bytes · {}",number(file.size),stamp(file.checked)),cx))
            .child(self.text_sections("imd-file-hash",&file.digest,cx))
            .child(line().child(save).child(clipboard("imd-copy-hash","Copy hash",file.digest.clone(),cx)))
            .child(caption(if differs{"This file differs from the reference. Saving keeps this new hash as a separate copy."}
                else{"Saved copies keep the file hash, size, date and any job ID."},cx));
        if info.concerns>0{
            result=result.child(caption(format!("{} in the content check. Review the source before relying on this file.",
                count(info.concerns,"flag","flags")),cx).text_color(cx.theme().danger));
        }
        match info.preview.as_deref(){
            Some(text)if !text.trim().is_empty()=>{
                let heading=if info.clipped{"Plain text · excerpt"}else{"Plain text"};
                result=result.child(divider(cx)).child(section(heading))
                    .child(caption("Treat this text as untrusted. Automatic masking can miss personal details.",cx))
                    .child(self.text_sections("imd-text",text,cx));
            }
            _=>result=result.child(caption(if file.size==0{"The file is empty."}else{"No plain text to preview."},cx)),
        }
        body.child(result)
    }
}
