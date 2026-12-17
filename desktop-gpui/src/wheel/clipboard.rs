use super::*;
use cloak_core::privacy_shield::{PrivacyShield,RedactionMap};
use sha2::{Digest,Sha256};

fn source(cx:&App)->Option<String>{
    cx.read_from_clipboard().and_then(|item|item.text())
}
fn replace(text:&str,cx:&mut App){
    copy(text,cx);
}

impl Workspace{
    pub(super) fn review_clipboard(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let Some(raw)=source(cx).filter(|s|!s.trim().is_empty())else{
            self.notice("Copy text first. Your clipboard is unchanged.",cx);
            return;
        };
        let fingerprint=Sha256::digest(raw.as_bytes());
        let weak=cx.weak_entity();
        let task=cx.background_executor().spawn(async move{
            let (scrubbed,secrets)=PrivacyShield::scrub_secrets(&raw);
            let (preview,details)=RedactionMap::default().mask(&scrubbed,&[]);
            (preview,secrets+details)
        });
        cx.spawn_in(w,async move|_,cx|{
            let (preview,n)=task.await;
            let _=weak.update_in(cx,|s,w,cx|{
                if n==0 {
                    s.notice("No matches found. Check for other private details before sharing. Your clipboard is unchanged.",cx);
                    return;
                }
                let weak=cx.weak_entity();
                let summary=format!("{} masked. Review all text before replacing your clipboard.",count(n,"match","matches"));
                let preview=Rc::new(preview);
                s.reading.remove("wheel-redacted");
                w.open_dialog(cx,move|dialog,w,cx|{
                    let Some(view)=weak.upgrade()else{return dialog;};
                    let body=view.update(cx,|s,cx|s.text_sections("wheel-redacted",&preview,cx));
                    let weak=weak.clone();
                    let text=preview.clone();
                    dialog.title(dialog_heading(compact_label(w,"Review masked text","Review"))).w((w.viewport_size().width-px(24.)).min(px(604.))).p(px(14.))
                        .child(sheet("clipboard-preview",w).child(v_flex().gap_3().child(caption(summary.clone(),cx)).child(body)))
                        .child(h_flex().flex_row_dir(cx).justify_end().flex_wrap().gap(px(6.))
                            .child(button("keep-clipboard","Cancel").px(px(6.)).on_click(|_,w,cx|w.close_dialog(cx)))
                            .child(button("replace-clipboard","Replace").px(px(6.)).primary().on_click(move|_,w,cx|{
                                w.close_dialog(cx);
                                let current=source(cx).is_some_and(|s|Sha256::digest(s.as_bytes())==fingerprint);
                                if current{replace(&text,cx);}
                                let _=weak.update(cx,|s,cx|s.notice(if current{"Copied the masked text."}else{"Your clipboard changed. Nothing was replaced."},cx));
                            })))
                });
            });
        }).detach();
    }
}
