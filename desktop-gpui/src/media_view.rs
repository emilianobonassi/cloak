use crate::{Area,Workspace,audio,media::{self,Change,Scan,Item},inference::runtime,ui::*};
use cloak_core::PrivateInboxSource;
use gpui_kit::{Image as Picture,component::{checkbox::Checkbox,slider::{Slider,SliderState,SliderEvent}}};
use std::sync::Arc;

mod passages;
mod photo;
mod player;
use passages::Reader;

#[derive(Clone,Copy,PartialEq,Eq)]
enum Kind{All,Picture,Recording,Text,Duplicate,Skipped}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Use{Copy,Chat,Inbox,Translate,Voice,Photo,Transcribe}

use crate::inference::Pending;

pub struct MediaView{
    scan:Option<Scan>,
    folders:Browse,
    results:Browse,
    kind:Kind,
    transcribe:bool,
    pending:Option<Pending>,
    problem:Option<String>,
    reader:Reader,
    slider:Entity<SliderState>,
    scrubbing:bool,
    watch:Option<Subscription>,
}
impl MediaView{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{scan:None,folders:Browse::new(w,cx),results:Browse::new(w,cx),kind:Kind::All,transcribe:audio::speech_available(),
            pending:None,problem:None,reader:Reader::new(w,cx),slider:Self::slider(cx),scrubbing:false,watch:None}
    }
}

fn preview(image:&Arc<Picture>,height:f32)->impl IntoElement{
    div().w_full().h(px(height)).flex().items_center().justify_center()
        .child(img(image.clone()).h(px(height)).max_w_full().max_h(px(height)).object_fit(ObjectFit::Contain))
}
fn details(item:&Item)->String{
    if let Some((width,height))=item.readout.pixels{return format!("{width} × {height} px");}
    match item.seconds{
        Some(0)=>"Recording".into(),
        Some(length) if audio::platform().is_ok()=>audio::duration(length),
        Some(length)=>format!("Speech through {}",audio::duration(length)),
        None=>"Image".into(),
    }
}

impl Workspace{
    pub fn sync_media(&mut self,cx:&mut Context<Self>){
        if self.desk.read(cx).audio.player().is_none(){self.media.watch=None;self.media.scrubbing=false;}
        if let Some(scan)=&self.media.scan && self.desk.read(cx).files.data.folder(&scan.folder.generation).is_none(){
            self.media.pending=None;
            self.media.scan=None;
            self.media.reader.clear();
            if self.route.key=="media"{self.notice("Folder access ended. Search results were cleared.",cx);}
        }
    }
    fn clear_media(&mut self,cx:&mut Context<Self>){
        if let Some(scan)=self.media.scan.take()&&self.desk.read(cx).audio.player().is_some_and(|p|scan.item(&p.item).is_some()){
            self.desk.update(cx,|d,cx|{d.audio=crate::voice::Audio::Idle;cx.notify();});
        }
        self.media.pending=None;
        self.media.problem=None;
        self.media.reader.clear();
        cx.notify();
    }
    fn scan_media(&mut self,id:&str,w:&mut Window,cx:&mut Context<Self>){
        let Some(folder)=self.desk.read(cx).files.data.folder(id).cloned()else{return;};
        self.clear_media(cx);
        let language=self.media.transcribe.then_some(self.voice.language);
        let (scan,rx)=Scan::begin(folder,language);
        let ticket=scan.id.clone();
        self.media.results.field.update(cx,|f,cx|f.set_value("",w,cx));
        self.media.results.reset();self.media.kind=Kind::All;
        self.media.scan=Some(scan);
        cx.notify();
        cx.spawn(async move|weak,cx|{
            while let Ok(event)=rx.recv().await{
                let ok=weak.update(cx,|s,cx|{
                    let Some(scan)=s.media.scan.as_mut().filter(|scan|scan.id==ticket&&scan.job.is_some()) else{return false;};
                    match event{
                        Change::Found(n)=>scan.total=n,
                        Change::Next(name)=>scan.note=format!("Reading {} of {} · {}",number(scan.skipped.len()+scan.records.len()+1),number(scan.total),middle(&name,64)),
                        Change::Preview(item)=>{scan.push(item);scan.previewing=true;}
                        Change::Read(item)=>scan.update(item),
                        Change::Copy(prior,name)=>scan.copy(&prior,name),
                        Change::Skipped(name)=>if scan.previewing{scan.interrupted();}else{scan.skipped.push(name);},
                        Change::Done|Change::Error=>{
                            scan.note=if matches!(event,Change::Error){"Reconnect this folder in Files & Search.".into()}
                                else if scan.total==0{"No supported images or recordings found.".into()}
                                else{format!("{} · {} skipped",count(scan.records.len(),"item","items"),number(scan.skipped.len()))};
                            scan.job=None;
                        }
                    }
                    cx.notify();
                    scan.job.is_some()
                });
                if !matches!(ok,Ok(true)){return;}
            }
            let _=weak.update(cx,|s,cx|{
                if let Some(scan)=s.media.scan.as_mut().filter(|f|f.id==ticket)&&scan.job.take().is_some(){
                    scan.interrupted();
                    scan.note="Scan interrupted. Rescan to try again.".into();
                    cx.notify();
                }
            });
        }).detach();
    }
    fn scan_options(&self,cx:&Context<Self>)->Div{
        let available=audio::speech_available();
        let language=if self.voice.language=="auto"{"Detect".into()}else{self.voice.language.to_uppercase()};
        let mut options=v_flex().w_full().min_w_0().gap_1();
        if available{
            options=options.child(h_flex().w_full().flex_wrap().gap_2()
                .child(Checkbox::new("scan-speech").checked(self.media.transcribe).label("Transcribe audio")
                    .on_change(cx.listener(|s,on,_,cx|{s.media.transcribe=*on;cx.notify();})))
                .child(self.link("scan-language",format!("Whisper · {language}"),Area::Local.at("voice"),cx).ghost()
                    .accessibility_label("Set the spoken language in Voice Notes")));
        }else{options=options.child(caption("The offline voice pack is missing. Recordings are searchable by name.",cx));}
        if self.media.scan.is_some()&&available{options=options.child(caption("Changes apply on the next scan.",cx));}
        if audio::platform().is_err(){options=options.child(caption("Browse standard images by name. Image text, visual labels and playback require the Mac media helper.",cx));}
        options
    }

    pub fn media_page(&self,cx:&Context<Self>)->AnyElement{
        let page=page_scroll("media",&self.scroll,self.narrow,cx);
        let d=self.desk.read(cx);
        let mut body=self.collection_header("Media",cx);
        if !d.files.state.available(){return page.child(body).into_any_element();}
        if let Some(id)=&self.route.detail{
            body=body.child(h_flex().child(self.link("media-all","All media",Area::Local.at("media"),cx).ghost().icon(chevron(false,cx))));
            if let Some(scan)=&self.media.scan && let Some(item)=scan.item(id){
                return page.child(body.child(self.media_item(item,scan,cx))).into_any_element();
            }
            return page.child(body.child(caption("This preview was cleared. Scan an approved folder to view the source again.",cx))).into_any_element();
        }
        if let Some(scan)=&self.media.scan{
            return page.child(body.child(self.media_results(scan,cx))).into_any_element();
        }
        let native=audio::platform().is_ok();
        body=body.child(panel(cx).p_4().gap_2().child(icon(Glyph::Image).size(px(26.)))
            .child(section(if native{"Search inside images and recordings"}else{"Browse images and recordings"}))
            .child(div().text_sm().child(if native{"Choose an approved folder. Search text and visual labels, inspect a photo or jump to a moment in a transcript."}
                else{"Choose an approved folder. Find files by name, open a larger photo or check for duplicates."}))
            .child(caption(if native{"Images up to 32 MB · Audio and video up to 256 MB · Results stay in this window"}
                else{"Images up to 32 MB · WAV, FLAC or MP3 up to 256 MB · Results stay in this window"},cx))
            .child(self.scan_options(cx)))
            .child(h_flex().gap_2().flex_wrap()
                .child(button("allow-media","Add folder…").on_click(cx.listener(|s,_,_,cx|s.add_folder(false,cx))))
                .child(self.link("media-access","Local Access",Area::Local.at("access"),cx).ghost())
                .when(audio::platform().is_ok(),|v|v.child(button("media-inbox","Import image…").ghost().on_click(cx.listener(|s,_,w,cx|{s.go(Area::Local.at("inbox"),w,cx);s.import_note(w,cx);} ))))
                .child(self.link("media-voice","Voice Notes",Area::Local.at("voice"),cx).ghost()));
        let folders=&d.files.data.folders;
        if !folders.is_empty(){
            let query=self.media.folders.query(cx);
            let filtered=folders.iter().filter(|f|query.is_empty()||f.name.to_lowercase().contains(&query)).collect::<Vec<_>>();
            let (tools,shown)=self.media.folders.page(&filtered,self.narrow,cx);
            body=body.child(section("Available folders"));
            if folders.len()>4||!query.is_empty(){body=body.child(tools.id("media-search").anchor_scroll(self.reader_anchor()));}
            let mut list=panel(cx);
            for (ix,f) in shown.iter().enumerate(){
                let id=f.generation.clone();
                if ix>0{list=list.child(divider(cx));}
                list=list.child(row(f.name.clone(),middle(&f.path.to_string_lossy(),96),button(("media-scan",ix),"Scan").primary()
                    .accessibility_label(format!("Scan {}",f.name)).on_click(cx.listener(move|s,_,w,cx|s.scan_media(&id,w,cx))),self.narrow,cx));
            }
            body=body.when(!shown.is_empty(),|b|b.child(list));
        }
        page.child(body).into_any_element()
    }

    fn media_results(&self,scan:&Scan,cx:&Context<Self>)->Div{
        let id=scan.folder.generation.clone();
        let active=scan.job.is_some();
        let mut body=v_flex().w_full().min_w_0().gap_3()
            .child(section(scan.folder.name.clone()))
            .child(LiveRegion::new("scan-status",scan.note.clone()).text_sm().w_full())
            .when(!active,|v|v.child(self.scan_options(cx)))
            .child(h_flex().gap_2().flex_wrap()
                .when_else(active,|v|v.child(button("stop-media","Stop").on_click(cx.listener(|s,_,_,cx|{
                    if let Some(scan)=&mut s.media.scan && let Some(job)=scan.job.take(){
                        job.abort();scan.interrupted();scan.note=format!("Stopped after {} of {}.",number(scan.records.len()+scan.skipped.len()),number(scan.total));cx.notify();
                    }
                }))),|v|v.child(button("rescan","Rescan").on_click(cx.listener(move|s,_,w,cx|s.scan_media(&id,w,cx)))))
                .child(button("clear-media","Clear results").on_click(cx.listener(|s,_,_,cx|s.clear_media(cx)))));
        if scan.records.is_empty()&&(active||scan.skipped.is_empty()){return body;}
        let v=&self.media;
        let query=v.results.query(cx);
        let kinds=[(Kind::All,"All"),(Kind::Picture,"Images"),(Kind::Recording,"Recordings"),
            (Kind::Text,"With text"),(Kind::Duplicate,"Duplicates"),(Kind::Skipped,"Skipped")];
        body=body.child(h_flex().gap_1().flex_wrap().children(kinds.into_iter().enumerate()
            .filter(|(_, (kind,_))|match kind{Kind::Skipped=>!scan.skipped.is_empty(),Kind::Duplicate=>scan.duplicates(),_=>true})
            .map(|(i,(kind,label))|button(("media-kind",i),label).ghost().selected(kind==v.kind)
                .when(kind==v.kind,|b|b.icon(Glyph::Check).text_color(cx.theme().link))
                .on_click(cx.listener(move|s,_,_,cx|{s.media.kind=kind;s.media.results.reset();cx.notify();})))));
        if v.kind==Kind::Skipped{
            let files=scan.skipped.iter().filter(|name|name.to_lowercase().contains(&query)).collect::<Vec<_>>();
            let (tools,shown)=v.results.page(&files,self.narrow,cx);
            return body.child(caption("These files couldn’t be opened. Check the format, size and folder access.",cx)).child(tools.id("media-search").anchor_scroll(self.reader_anchor()))
                .when(!shown.is_empty(),|v|v.child(panel(cx).p_3().gap_2().children(shown.iter().map(|name|div().text_sm().child((*name).clone())))));
        }
        let filtered=scan.records.iter().filter(|item|{
            (match v.kind{
                Kind::Picture=>item.seconds.is_none(),Kind::Recording=>item.seconds.is_some(),
                Kind::Text=>!item.readout.text.is_empty(),Kind::Duplicate=>scan.copies(item)>1,_=>true,
            })&&item.matches(&query)
        }).collect::<Vec<_>>();
        let (tools,shown)=v.results.page(&filtered,self.narrow,cx);
        body=body.child(tools.id("media-search").anchor_scroll(self.reader_anchor()));
        let mut list=panel(cx);
        for (ix,item) in shown.iter().enumerate(){
            if ix>0 {list=list.child(divider(cx));}
            let lead=if let Some(image)=&item.readout.thumbnail{
                div().rounded(px(6.)).overflow_hidden().child(preview(image,94.))
            }else{
                v_flex().h(px(78.)).items_center().justify_center().gap_1()
                    .child(icon(if item.seconds.is_some(){Glyph::Headphones}else{Glyph::Image}).size(px(22.)))
            };
            let mut facts=details(item);
            let copies=scan.copies(item);
            if copies>1{facts.push_str(&format!(" · {} identical files",number(copies)));}
            if !item.readout.tags.is_empty(){facts.push_str(&format!(" · {}",item.readout.tags.iter().take(3).cloned().collect::<Vec<_>>().join(" · ")));}
            let content=v_flex().min_w_0().gap_1().when_else(self.narrow,|v|v.w_full(),|v|v.flex_1())
                .child(section(middle(&item.name,84))).child(caption(facts,cx))
                .when(scan.previewing&&scan.records.last().is_some_and(|last|last.id==item.id),|v|v.child(caption("Reading image text…",cx)))
                .when(!item.readout.text.is_empty(),|v|v.child(div().text_sm().child(crate::file_view::excerpt(&item.readout.text,&query,130))));
            list=list.child(h_flex().w_full().min_w_0().p_3().gap_3()
                .when_else(self.narrow,|v|v.flex_col().gap_2()
                    .when_else(base::LayoutDirection::global(cx).is_rtl(),|v|v.items_end(),|v|v.items_start()),|v|v.flex_row_dir(cx))
                .child(lead.w(px(132.)).flex_shrink_0().bg(cx.theme().sidebar))
                .child(content).child(self.link(("view-media",ix),"Open",Area::Local.at("media").detail(item.id.clone()),cx).accessibility_label(format!("Open {}",item.name))));
        }
        body.when(!shown.is_empty(),|v|v.child(list))
    }


    fn media_item(&self,item:&Item,scan:&Scan,cx:&Context<Self>)->Div{
        let recording=item.seconds.is_some();
        let mut body=v_flex().min_w_0().w_full().gap_3().child(section(item.name.clone()))
            .child(caption(format!("{} · {}",scan.folder.name,details(item)),cx));
        let copies=scan.copies(item);
        if copies>1{
            let others=scan.records.iter().filter(|v|v.id!=item.id&&v.digest==item.digest)
                .take(3).map(|v|middle(&v.name,84)).collect::<Vec<_>>().join(" · ");
            body=body.child(caption(format!("{} identical files · {others}",number(copies)),cx));
        }
        if let Some(problem)=&self.media.problem{body=body.child(LiveRegion::new("media-problem",problem.clone()).text_sm().w_full());}
        if self.media.pending.is_some(){
            body=body.child(h_flex().flex_wrap().gap_2().child(caption("Checking original…",cx))
                .child(button("cancel-media-read","Cancel").on_click(cx.listener(|s,_,_,cx|{s.media.pending=None;cx.notify();}))));
        }
        if recording{
            body=body.child(self.player(item,cx));
        }else{
            if let Some(image)=&item.readout.thumbnail{
                body=body.child(div().w_full().rounded(px(9.)).bg(cx.theme().sidebar).overflow_hidden()
                    .child(preview(image,if self.narrow{166.}else{206.})));
            }
            body=body.child(h_flex().flex_wrap().gap_2()
                .child(button("expand-media",if item.readout.regions.is_empty(){"Enlarge"}else{"Enlarge & select text"})
                    .disabled(self.media.pending.is_some()).on_click(cx.listener(|s,_,w,cx|s.use_media(Use::Photo,w,cx)))));
            if !item.readout.tags.is_empty(){body=body.child(caption(format!("Suggested labels · {}",item.readout.tags.join(" · ")),cx));}
        }
        if item.readout.text.is_empty(){
            let note=item.readout.note.unwrap_or(if recording{"No speech recognized."}else{"No readable text in this image."});
            body=body.child(caption(note,cx));
            if recording{
                let can_import=audio::speech_available()||self.voice.use_apple();
                body=body.child(h_flex().flex_wrap().gap_2()
                    .child(button("media-transcribe","Transcribe").disabled(!can_import||self.audio_busy(cx)||self.media.pending.is_some())
                        .on_click(cx.listener(|s,_,w,cx|s.use_media(Use::Transcribe,w,cx))))
                    .child(self.link("media-transcriber","Voice Notes",Area::Local.at("voice"),cx).ghost()))
                    .when(can_import,|v|v.child(caption("Uses your Voice Notes language and engine. Review the transcript there before saving.",cx)));
            }
            return body;
        }
        body.child(self.passage_reader(&item.id,&item.readout.text,recording,cx))
    }

    fn use_media(&mut self,action:Use,w:&mut Window,cx:&mut Context<Self>){
        let Some(id)=self.route.detail.clone()else{return;};
        let Some(scan)=&self.media.scan else{return;};
        let Some(item)=scan.item(&id)else{return;};
        let folder=scan.folder.generation.clone();
        if self.desk.read(cx).files.data.folder(&folder).is_none(){return;}
        let text=if matches!(action,Use::Photo|Use::Transcribe){String::new()}else{
            let text=self.media.reader.extract(&item.readout.text,cx);
            if text.trim().is_empty(){return;}
            text
        };
        let source=item.source(&folder,text);
        let file=item.file(&scan.folder);
        let audio=item.seconds.map(|seconds|(seconds,if action==Use::Voice{self.media.reader.timing(&item.readout,cx)}else{Vec::new()}));
        let worker=runtime().spawn(async move{
            match action{
                Use::Photo=>file.enlarge().await.map(|photo|(Some(photo),None)),
                Use::Transcribe=>file.verified().await.map(|bytes|(None,Some(bytes))),
                _=>file.verified().await.map(|_|(None,None)),
            }
        });
        let ticket=worker.id();
        self.media.problem=None;
        self.media.pending=Some(Pending(worker.abort_handle()));
        cx.notify();
        cx.spawn_in(w,async move|weak,cx|{
            let result=worker.await.unwrap_or_else(|_|Err(anyhow::anyhow!("Opening the original was interrupted.")));
            let _=weak.update_in(cx,|s,w,cx|{
                if !s.media.pending.as_ref().is_some_and(|p|p.0.id()==ticket){return;}
                s.media.pending=None;
                cx.notify();
                if s.route!=Area::Local.at("media").detail(id.clone())||s.desk.read(cx).files.data.folder(&folder).is_none(){return;}
                if w.has_active_dialog(cx){s.notice("Close the dialog and try again.",cx);return;}
                match result{
                    Err(error)=>s.media.problem=Some(error.to_string()),
                    Ok((Some(photo),_))=>s.expand_image(id,photo,w,cx),
                    Ok((_,Some(bytes)))=>{
                        if s.audio_busy(cx){s.notice("Finish the current audio first.",cx);return;}
                        let input=audio::Input::Bytes(media::ext(std::path::Path::new(&source.name)),bytes);
                        s.desk.update(cx,|d,cx|{
                            d.begin_audio(input,s.voice.use_apple(),s.voice.language.into(),None,cx);
                            if let crate::voice::Audio::Working(job)=&mut d.audio{
                                job.media=Some(folder);
                                job.note.title=brief(&source.name,160);
                            }
                        });
                        s.go(Area::Local.at("voice"),w,cx);
                    }
                    Ok(_)=>s.use_text(action,source,audio,w,cx),
                }
            });
        }).detach();
    }

    fn use_text(&mut self,action:Use,source:crate::chat::Source,audio:Option<(u32,Vec<audio::captions::Cue>)>,w:&mut Window,cx:&mut Context<Self>){
        match action{
            Use::Copy=>copy(source.text,cx),
            Use::Chat=>self.local_draft(String::new(),vec![source],w,cx),
            Use::Translate=>self.translation_draft(source.name,source.text,w,cx),
            Use::Inbox=>{
                let kind=if audio.is_some(){PrivateInboxSource::AudioTranscript}else{PrivateInboxSource::ImageOcr};
                let draft=crate::inbox::draft(kind,brief(&source.name,160),source.text,Some(source.name));
                self.note_editor(draft,false,w,cx);
            }
            Use::Voice=>{
                let mut note=crate::voice::Note::draft(brief(&source.name,160),"Media transcript".into());
                note.transcript=source.text;
                (note.seconds,note.cues)=audio.unwrap_or_default();
                self.transcript_editor(&note,false,w,cx);
            }
            Use::Photo|Use::Transcribe=>{}
        }
    }
}
