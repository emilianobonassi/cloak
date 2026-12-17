use super::*;
use std::collections::BTreeSet;

pub(super) struct Reader{
    list:Browse,
    pub(super) choosing:bool,
    pub(super) chosen:BTreeSet<usize>,
    pub(super) anchor:Option<ScrollAnchor>,
    quote:Option<(usize,ScrollAnchor)>,
}

impl Reader{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{list:Browse::new(w,cx),choosing:false,chosen:BTreeSet::new(),anchor:None,quote:None}
    }
    pub(super) fn clear(&mut self){self.quote=None;self.choosing=false;self.chosen.clear();self.list.reset();}
    fn matches(query:&str,line:&str)->bool{
        if line.trim().is_empty(){return false;}
        if query.is_empty(){return true;}
        let line=line.to_lowercase();
        query.split_whitespace().all(|term|line.contains(term))
    }
    fn includes(&self,query:&str,index:usize,line:&str)->bool{
        if self.chosen.is_empty(){Self::matches(query,line)}else{self.chosen.contains(&index)}
    }
    pub(super) fn extract(&self,text:&str,cx:&App)->String{
        let query=self.list.query(cx);
        if !self.choosing||self.chosen.is_empty()&&query.is_empty(){return text.to_owned();}
        text.lines().enumerate().filter_map(|(i,line)|self.includes(&query,i,line).then_some(line)).collect::<Vec<_>>().join("\n")
    }
    fn too_large(&self,text:&str,query:&str)->bool{
        const LIMIT:usize=64_000;
        if text.len()<=LIMIT{return false;}
        if self.chosen.is_empty()&&query.is_empty(){return text.chars().nth(LIMIT).is_some();}
        let mut size=0;
        for (i,line) in text.lines().enumerate(){
            if self.includes(query,i,line){
                size+=line.chars().count()+usize::from(size>0);
                if size>LIMIT{return true;}
            }
        }
        false
    }
    pub(super) fn timing(&self,readout:&media::Readout,cx:&App)->Vec<audio::captions::Cue>{
        if !audio::captions::aligned(&readout.cues,&readout.text){return vec![];}
        let query=self.list.query(cx);
        readout.text.lines().zip(&readout.cues).enumerate()
            .filter_map(|(i,(line,cue))|self.includes(&query,i,line).then_some(*cue)).collect()
    }
    pub(super) fn mark(&mut self,index:usize,on:bool){
        self.choosing=true;
        if on{self.chosen.insert(index);}else{self.chosen.remove(&index);}
    }
}

impl Workspace{
    pub fn local_reader(&mut self,w:&mut Window,cx:&mut Context<Self>){
        self.reset_voice_context(cx);
        self.media.pending=None;
        self.media.problem=None;
        let reader=&mut self.media.reader;
        reader.clear();
        if !reader.list.field.read(cx).value().is_empty(){reader.list.field.update(cx,|f,cx|f.set_value("",w,cx));}
        reader.anchor=(self.route.area==Area::Local&&matches!(self.route.key.as_str(),"voice"|"media"))
            .then(||ScrollAnchor::for_handle(self.scroll.clone()));
    }

    pub(crate) fn reader_anchor(&self)->Option<ScrollAnchor>{self.media.reader.anchor.clone()}
    pub(crate) fn reset_passages(&mut self){self.media.reader.clear();}

    pub(crate) fn quote_in_voice(&mut self,id:&str,quote:&str,w:&mut Window,cx:&mut Context<Self>){
        let Some(note)=self.desk.read(cx).files.data.voice_note(id)else{return;};
        let Some(start)=note.transcript.find(quote)else{self.notice("This quote is no longer present in the transcript.",cx);return;};
        let prefix=&note.transcript[..start];
        let first=prefix.bytes().filter(|b|*b==b'\n').count();
        let slot=prefix.rsplit_once('\n').map_or(0,|(lines,_)|lines.lines().filter(|line|!line.trim().is_empty()).count());
        let indexes=note.transcript.lines().enumerate().skip(first).take(quote.lines().count())
            .filter_map(|(i,line)|(!line.trim().is_empty()).then_some(i)).collect::<BTreeSet<_>>();
        let route=Area::Local.at("voice").detail(id.to_owned());
        if self.route!=route{self.go(route.clone(),w,cx);}else{self.local_reader(w,cx);}
        let reader=&mut self.media.reader;
        reader.choosing=true;reader.chosen=indexes;
        let weak=cx.weak_entity();
        let anchor=ScrollAnchor::for_handle(self.scroll.clone());
        reader.quote=Some((first,anchor.clone()));
        w.on_next_frame(move|w,cx|{anchor.scroll_to(w,cx);w.refresh();});
        cx.defer(move|cx|{let _=weak.update(cx,|s,cx|{
            if s.route==route&&s.media.reader.choosing{s.media.reader.list.reveal(slot);cx.notify();}
        });});
    }

    pub fn find_media(&mut self,w:&mut Window,cx:&mut Context<Self>)->bool{
        if self.route.area!=Area::Local||!matches!(self.route.key.as_str(),"voice"|"media"){return false;}
        let voice=self.route.key=="voice";
        let files=&self.desk.read(cx).files.data;
        let field=if let Some(id)=&self.route.detail{
            let has_text=if voice{files.voice_note(id).is_some()}
                else{self.media.scan.as_ref().and_then(|scan|scan.item(id)).is_some_and(|item|!item.readout.text.is_empty())};
            if !has_text{return false;}
            if !self.media.reader.choosing{
                self.media.reader.list.field.update(cx,|f,cx|f.set_value("",w,cx));
                self.media.reader.choosing=true;
            }
            &self.media.reader.list.field
        }else if voice&&!files.voice.is_empty(){&self.voice.list.field}
        else if !voice&&self.media.scan.as_ref().is_some_and(|s|!s.records.is_empty()||!s.skipped.is_empty()){&self.media.results.field}
        else if !voice&&self.media.scan.is_none()&&files.folders.len()>4{&self.media.folders.field}
        else{return false;};
        field.update(cx,|f,cx|{f.focus(w,cx);f.select_all(w,cx);});
        if let Some(anchor)=&self.media.reader.anchor{anchor.scroll_to(w,cx);}
        cx.notify();
        true
    }

    pub(crate) fn passage_reader(&self,id:&str,text:&str,audio_source:bool,cx:&Context<Self>)->Div{
        let v=&self.media.reader;
        let media=self.route.key=="media";
        let pending=media&&self.media.pending.is_some();
        let mut view=panel(cx).p_3().gap_2()
            .child(h_flex().flex_row_dir(cx).id("passage-title").anchor_scroll(v.anchor.clone()).flex_wrap().gap_2().child(section(if audio_source{"Transcript"}else{"Recognized text"}))
                .child(button("passage-toggle",if v.choosing{"Read all"}else{"Find or select"}).on_click(cx.listener(|s,_,w,cx|{
                    if s.media.reader.choosing{s.local_reader(w,cx);cx.notify();}
                    else{s.find_media(w,cx);}
                }))));
        let selected=v.chosen.len();
        let query=if v.choosing{v.list.query(cx)}else{String::new()};
        let lines=if v.choosing{text.lines().enumerate().filter(|(_,line)|Reader::matches(&query,line)).collect::<Vec<_>>()}else{vec![]};
        let (tools,shown)=v.list.page(&lines,self.narrow,cx);
        if v.choosing{view=view.child(tools);}
        let label=if selected>0{
            let mut label=format!("{} selected",count(selected,"line","lines"));
            let hidden=selected.saturating_sub(lines.iter().filter(|(i,_)|v.chosen.contains(i)).count());
            if hidden>0{label.push_str(&format!(" · {} hidden by search",number(hidden)));}
            label
        }else if query.is_empty(){"All text".into()}else{count(lines.len(),"matching line","matching lines")};
        let hint=if audio_source{"Check the transcript before using it."}else{"Compare the text with the original image."};
        view=view.child(caption(format!("{label} · {hint}"),cx));
        let action=|how|cx.listener(move|s,_,w,cx|{
            if media{s.use_media(how,w,cx);return;}
            let Some(id)=s.route.detail.as_deref() else{return;};
            let Some(note)=s.desk.read(cx).files.data.voice_note(id)else{return;};
            let source=note.attachment(s.media.reader.extract(&note.transcript,cx));
            let length=note.seconds;
            s.use_text(how,source,Some((length,Vec::new())),w,cx);
        });
        let busy=pending||text.trim().is_empty()||selected==0&&!query.is_empty()&&lines.is_empty();
        let large=v.too_large(text,&query);
        view=view.child(h_flex().flex_row_dir(cx).flex_wrap().gap_2()
            .child(button("passage-copy","Copy").disabled(busy).on_click(action(Use::Copy)))
            .child(button(if media{"media-ask"}else{"voice-chat"},"Ask in Chat").disabled(busy).on_click(action(Use::Chat)))
            .child(button("passage-translate","Translate").disabled(busy).on_click(action(Use::Translate)))
            .child(button("media-note","Inbox").disabled(busy||large).on_click(action(Use::Inbox)))
            .when(media&&audio_source,|r|r.child(button("media-voice-note","Voice note").disabled(busy).on_click(action(Use::Voice)))))
            .child(caption("Chat opens a draft. Other editors open separate copies for review.",cx))
            .when(large,|v|v.child(caption("Choose up to 64,000 characters for Inbox.",cx)));
        if !v.choosing{return view.child(divider(cx)).child(self.text_sections(id,text,cx));}

        let matches=lines.iter().map(|(i,_)|*i).collect::<Vec<_>>();
        view=view.child(h_flex().flex_row_dir(cx).flex_wrap().gap_1()
            .child(button("choose-matches",if query.is_empty(){"Select all"}else{"Select matches"}).ghost().disabled(matches.is_empty())
                .on_click(cx.listener(move|s,_,_,cx|{
                    s.media.reader.chosen.extend(matches.iter().copied());cx.notify();
                })))
            .when(selected>0,|r|r.child(button("clear-lines","Clear selection").ghost().on_click(cx.listener(|s,_,_,cx|{
                s.media.reader.chosen.clear();cx.notify();
            })))));
        let player=self.desk.read(cx).audio.player().filter(|p|p.item==id);
        let seekable=media&&audio_source&&audio::platform().is_ok();
        for &(index,line) in shown{
            let checked=v.chosen.contains(&index);
            let mut lead=h_flex().flex_row_dir(cx).flex_wrap().gap_1().items_center()
                .child(Checkbox::new(("choose-line",index)).checked(checked)
                    .accessibility_label(format!("Select line {} · {}",index+1,brief(line,56)))
                    .on_change(cx.listener(move|s,checked,_,cx|{
                        s.media.reader.mark(index,*checked);cx.notify();
                    })));
            let mut body=line;
            if let Some((time,words))=audio_source.then(||audio::timestamp(line)).flatten(){
                body=words;
                let label=audio::duration(time);
                if seekable{
                    lead=lead.child(button(("play-line",index),label.clone()).ghost().disabled(self.audio_busy(cx)&&player.is_none())
                        .accessibility_label(format!("Play from {label}")).on_click(cx.listener(move|s,_,w,cx|s.play_at(time,w,cx))));
                }else{lead=lead.child(caption(label,cx));}
            }else{lead=lead.child(caption(number(index+1),cx));}
            let content=div().min_w_0().text_sm().line_height(rems(1.37))
                .when_else(self.narrow,|v|v.w_full(),|v|v.flex_1())
                .when_else(body.len()>16_384,|v|v.child(self.text_sections(&format!("{id}-{index}"),body,cx)),
                    |v|v.child(gpui_kit::base::SelectableText::new(("line-words",index),body.to_string())));
            let target=v.quote.as_ref().filter(|(i,_)|index==*i).map(|(_,anchor)|anchor.clone());
            view=view.child(h_flex().id(("passage",index)).anchor_scroll(target).gap_2().p_2().rounded(px(7.)).w_full().min_w_0().items_start()
                .when(checked,|v|v.bg(cx.theme().sidebar_accent))
                .when_else(self.narrow,|v|v.flex_col(),|v|v.flex_row_dir(cx)).child(lead).child(content));
        }
        view
    }
}
