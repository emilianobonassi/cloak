use super::*;
use crate::{Desk,chat::fresh};

#[derive(Clone,Copy,PartialEq)]
pub(super) enum Entry{Draft,Preview,Saved}

impl Entry{
    fn current(self,old:&Note,desk:&Desk)->bool{
        if !desk.files.state.available(){return false;}
        let saved=desk.files.data.voice_note(&old.id);
        match self{
            Self::Saved=>saved==Some(old),
            Self::Preview=>saved.is_none()&&matches!(&desk.audio,Audio::Ready(note) if note==old),
            Self::Draft=>saved.is_none(),
        }
    }
}

pub(super) fn editor_room(w:&Window)->Pixels{
    let h=w.viewport_size().height;
    (h*0.62).min(h-px(136.)-w.rem_size()*2.5).max(px(80.))
}

impl Workspace{
    pub(super) fn import_voice(&mut self,document:bool,cx:&mut Context<Self>){
        let ticket=fresh();
        self.voice.problem=None;
        self.voice.importing=Some(ticket.clone());cx.notify();
        let label=if document{"Read transcript"}else{"Transcribe"};
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some(label.into())});
        cx.spawn(async move|weak,cx|{
            let selection=picker.await;
            let Ok(Some(path))=weak.update(cx,|s,cx|{
                if s.voice.importing.as_ref()!=Some(&ticket){return None;}
                let path=match selection{
                    Ok(Ok(Some(mut paths)))=>paths.pop(),
                    Ok(Ok(None))=>None,
                    _=>{s.voice.problem=Some("Couldn’t open the file picker.".into());None}
                };
                if document&&path.is_some(){return path;}
                s.voice.importing=None;
                if let Some(path)=path{s.open_audio(path,cx);}
                cx.notify();
                None
            })else{return;};
            let result=smol::unblock(move||Note::import(&path)).await;
            let _=weak.update(cx,|s,cx|{
                if s.voice.importing.as_ref()!=Some(&ticket){return;}
                s.voice.importing=None;
                match result{
                    Ok(note) if !s.audio_busy(cx)=>{
                        s.desk.update(cx,|d,cx|{d.audio=Audio::Ready(note);cx.notify();});
                        s.scroll.set_offset(point(px(0.),px(0.)));
                    }
                    Ok(_)=>s.voice.problem=Some("Review the active audio before importing this transcript again.".into()),
                    Err(e)=>s.voice.problem=Some(e.to_string()),
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn store_voice(&mut self,mode:Entry,old:&Note,updated:Option<Note>,w:&mut Window,cx:&mut Context<Self>)->bool{
        if !mode.current(old,self.desk.read(cx)){return false;}
        let id=old.id.clone();
        let note=updated.unwrap_or_else(||old.clone());
        self.desk.update(cx,|d,cx|{
            if mode==Entry::Preview{d.audio=Audio::Idle;}
            d.change_files(cx,|data|{
                if let Some(current)=data.voice.iter_mut().find(|n|n.id==id){*current=note;}
                else{data.voice.insert(0,note);}
            });
        });
        if mode==Entry::Saved{
            self.local_reader(w,cx);
            self.reading.clear();
            self.scroll.set_offset(point(px(0.),px(0.)));
        }else{
            self.voice.list.field.update(cx,|f,cx|f.set_value("",w,cx));
            self.voice.list.reset();
            self.voice.group=Group::All;
            self.go(Area::Local.at("voice").detail(id),w,cx);
        }
        true
    }

    pub(crate) fn transcript_editor(&self,n:&Note,from_preview:bool,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let mode=if from_preview{Entry::Preview}else if desk.read(cx).files.data.voice_note(&n.id).is_some(){Entry::Saved}else{Entry::Draft};
        let weak=cx.weak_entity();let first=Cell::new(true);
        let note=Rc::new(n.clone());
        let title=cx.new(|cx|InputState::new(w,cx).placeholder("Title").default_value(note.title.clone()));
        let body=cx.new(|cx|TextareaState::new(w,cx).placeholder("Transcript").default_value(note.transcript.clone()));
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){body.update(cx,|f,cx|f.focus(w,cx));}
            let stale=!mode.current(&note,desk.read(cx));
            let name=title.read(cx).value();
            let text=body.read(cx).value();
            let renamed=note.title!=name.trim();
            let changed=note.transcript!=text.trim();
            let long=name.trim().chars().count()>200;
            let invalid=text.trim().is_empty()||long||mode==Entry::Saved&&!changed&&!renamed;
            let recover=stale&&mode==Entry::Saved&&desk.read(cx).files.data.voice_note(&note.id).is_some();
            let loses_summary=changed&&note.summary.is_some();
            let loses_cues=!note.cues.is_empty()&&!audio::captions::aligned(&note.cues,text.trim());
            let compact=w.viewport_size().height<w.rem_size()*23.;
            let hint=if compact{
                if recover{"Changed elsewhere. Save a copy."}
                else if stale{"Unavailable. Copy your edits."}
                else if long{"Title limit · 200 characters."}
                else if loses_summary&&loses_cues{"Clears timing and summary."}
                else if loses_summary{"Clears summary and task ideas."}
                else if loses_cues{"Removes subtitle export."}
                else if mode==Entry::Saved&&(changed||renamed){"Removes Chat attachments."}
                else{"Title is optional."}
            }else if recover{"This note changed elsewhere. Save a separate copy to keep your edits. The newer version stays unchanged."}
                else if stale{"This note was removed or already saved. Copy your edits before closing."}
                else if long{"Shorten the title to 200 characters."}
                else if mode==Entry::Saved&&(changed||renamed){"Saving withdraws earlier Chat attachments. Separate copies stay unchanged."}
                else{"Give this transcript a title or use its first line."};
            let space=(editor_room(w)-w.rem_size()*if compact{4.4}else{7.}).clamp(w.rem_size()*3.6,px(282.));
            let mut form=v_flex().w_full().min_w_0().gap_1()
                .child(Input::new(&title).id("voice-title").text_align(TextAlign::Left).aria_label("Voice note title").w_full())
                .child(Textarea::new(&body).h(space).accessibility_id("voice-body").text_align(TextAlign::Left).aria_label("Transcript"))
                .child(caption(hint,cx));
            if !compact&&!stale&&loses_summary{
                form=form.child(caption("Saving a changed transcript removes its summary and suggestions. Inbox copies stay saved.",cx));
            }
            if !compact&&!stale&&!note.cues.is_empty(){
                form=form.child(caption(if loses_cues{"The time labels or line count changed. Saving now removes subtitle export."}
                    else{"Keep the time labels and one line per caption to preserve exact timings."},cx));
            }
            let (weak,title,body,old)=(weak.clone(),title.clone(),body.clone(),note.clone());
            let label=if mode==Entry::Saved{"Edit voice note"}else{"Review transcript"};
            dialog.title(dialog_heading(compact_label(w,label,"Transcript"))).p(px(14.)).w((w.viewport_size().width-px(22.)).min(px(695.)))
                .child(sheet("voice-edit",w).when(compact,|v|v.max_h((w.viewport_size().height-px(176.)).max(px(90.)))).child(form))
                .child(h_flex().flex_row_dir(cx).gap_2().flex_wrap().justify_end()
                    .child(button("back-transcript","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("save-voice",if recover{"Save copy"}else{"Save"}).primary().disabled(stale&&!recover||invalid).on_click(move|_,w,cx|{
                        let mut updated=(*old).clone();
                        updated.revise(&title.read(cx).value(),&body.read(cx).value(),mode==Entry::Saved);
                        let _=weak.update(cx,|s,cx|{
                            if recover{
                                if s.desk.read(cx).files.data.voice_note(&old.id).is_none(){return;}
                                let mut copy=Note::draft(updated.title,"Edited copy".into());
                                copy.transcript=updated.transcript;copy.cues=updated.cues;copy.seconds=updated.seconds;
                                if s.store_voice(Entry::Draft,&copy,None,w,cx){w.close_dialog(cx);}
                            }else if s.store_voice(mode,&old,Some(updated),w,cx){w.close_dialog(cx);}
                        });
                    })))
        });
    }
}
