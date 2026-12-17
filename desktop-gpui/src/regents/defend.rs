//! A Defend export is input data only. Keep the projected fields and digest in
//! the current window, discard the document, and never invoke the named recipe.
use super::*;
use crate::library::source_file;
use gpui_kit::component::input::{Textarea,TextareaState};
use sha2::{Digest,Sha256};
use std::path::PathBuf;

const MAX:usize=256*1024;
#[derive(Default)]
pub(super) struct Defend{
    pub(super) chooser:Option<Task<()>>,
    paste:Option<Entity<TextareaState>>,
    latest:Option<Record>,
    prior:Option<Record>,
}
struct Record{
    item:Item,
    digest:String,
    opened:String,
}
enum Source{File(PathBuf),Text(String)}

impl Workspace{
    pub(super) fn regents_defend(&self,mut page:Div,cx:&Context<Self>)->Div{
        let state=&self.regents.defend;
        let busy=self.regents.lookups.reading.is_some() || state.chooser.is_some();
        let mut panel_=panel(cx).p_4().gap_2()
            .child(caption("Open a Defend JSON export up to 256 KB. After reading, Cloak keeps only the recorded result and file fingerprint in this window.",cx));
        if let Some(input)=&state.paste{
            let text=input.read(cx).value();
            let size=text.len();
            panel_=panel_.child(Textarea::new(input).aria_label("Repair record JSON").disabled(busy))
                .when(size>MAX,|v|v.child(caption("Choose a record up to 256 KB.",cx).text_color(cx.theme().danger)))
                .child(h_flex().flex_wrap().gap_2()
                    .child(button("defend-read","Read record").primary().disabled(text.trim().is_empty()||size>MAX||busy)
                        .on_click(cx.listener(move|s,_,w,cx|s.inspect_defend(Source::Text(text.to_string()),w,cx))))
                    .child(button("defend-clear","Clear").disabled(busy).on_click(cx.listener(|s,_,_,cx|{
                        s.regents.defend.paste=None;s.regents.lookups.stop();cx.notify();
                    }))));
        }else{
            panel_=panel_.child(h_flex().flex_wrap().gap_2()
                .child(button("defend-file","Choose file").primary().disabled(busy)
                    .on_click(cx.listener(|s,_,w,cx|s.pick_defend(w,cx))))
                .child(button("defend-paste","Paste JSON").disabled(busy)
                    .on_click(cx.listener(|s,_,w,cx|{
                        let field=cx.new(|cx|TextareaState::new(w,cx).auto_grow(4,10).placeholder("Paste a repair record"));
                        cx.subscribe(&field,|s,_,e,cx|if matches!(e,InputEvent::Change){s.regents.lookups.message=None;cx.notify();}).detach();
                        field.update(cx,|i,cx|i.focus(w,cx));
                        s.regents.defend.paste=Some(field);
                        s.regents.lookups.stop();cx.notify();
                    }))));
        }
        page=page.child(self.lookup_status(panel_,cx));
        for (i,r) in [&state.latest,&state.prior].into_iter().flatten().enumerate(){
            let hash=r.digest.clone();
            let which=if i==0{"Last opened"}else{"Previous"};
            page=page.child(panel(cx).p_4().gap_2()
                .child(caption(format!("{which} · {}",r.opened),cx))
                .child(self.text_sections(&r.digest,&format!("{}\n\n{}",r.item.title,r.item.detail),cx))
                .child(h_flex().gap_2().w_full().min_w_0().child(caption("SHA-256",cx).flex_shrink_0())
                    .child(caption(hash.clone(),cx).flex_1().min_w_0().truncate().text_ellipsis_middle())
                    .child(tool(("defend-fingerprint",i),Glyph::Copy,"Copy full fingerprint").on_click(cx.listener(move|s,_,_,cx|{
                        copy(hash.clone(),cx);s.notice("File fingerprint copied.",cx);
                    })))));
        }
        if state.latest.is_some(){
            page=page.child(h_flex().child(button("defend-forget","Clear results").disabled(busy).on_click(cx.listener(|s,_,_,cx|{
                s.regents.defend.latest=None;s.regents.defend.prior=None;cx.notify();
            }))));
        }
        page
    }

    fn pick_defend(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Read record".into())});
        self.regents.defend.chooser=Some(cx.spawn_in(w,async move|weak,cx|{
            let selection=picker.await;
            let _=weak.update_in(cx,|s,w,cx|{
                s.regents.defend.chooser=None;
                cx.notify();
                if s.route!=Area::Regents.at("defend"){return;}
                match selection{
                    Ok(Ok(Some(paths)))=>if let Some(path)=paths.into_iter().next(){s.inspect_defend(Source::File(path),w,cx);},
                    Ok(Ok(None))=>{}
                    _=>s.notice("Couldn’t open the file chooser. Try again or paste the record.",cx)
                }
            });
        }));
        cx.notify();
    }

    fn inspect_defend(&mut self,source:Source,w:&mut Window,cx:&mut Context<Self>){
        let root=self.desk.read(cx).host.root.clone();
        let read=async move{
            let text=match source{
                Source::File(path)=>tokio::task::spawn_blocking(move||{
                    source_file(&path,MAX as u64,&["json"]).ok().and_then(|bytes|String::from_utf8(bytes).ok())
                }).await.ok().flatten().ok_or("Choose a readable JSON file up to 256 KB.")?,
                Source::Text(input)=>input
            };
            let digest=hex::encode(Sha256::digest(text.as_bytes()));
            let request=regents_work::Request{op:regents_work::Operation::Defend,input:text,request_id:None};
            let mut reply=regents_work::run(cloak_core::SecurityProfile::LocalOnly,true,false,None,request,&root).await.map_err(|_|"Choose a Defend export with the check name, date, and both outcomes.")?;
            let item=reply.items.pop().ok_or("Couldn’t read this record.")?;
            Ok(Record{item,digest,opened:lookup::timestamp(&reply.updated)})
        };
        self.read_regents(lookup::Transport::Device,"Reading record…",read,|s,next,_,_|{
            let state=&mut s.regents.defend;
            state.paste=None;
            if let Some(previous)=state.latest.replace(next) && state.latest.as_ref().is_some_and(|n|n.digest!=previous.digest){
                state.prior=Some(previous);
            }
        },w,cx);
    }
}

