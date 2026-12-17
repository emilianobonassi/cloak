use super::*;
use crate::{audio::captions::{self,Cue},ui::brief};
use anyhow::{Result,Context as _,bail};
use std::path::Path;

impl Note{
    pub fn import(path:&Path)->Result<Self>{
        let name=path.file_name().and_then(|s|s.to_str()).unwrap_or_default().to_lowercase();
        let format=crate::media::ext(path);
        if name.starts_with('.')||name.contains(".env.")||cloak_core::is_refused_secret_file(path)
            ||!matches!(format.as_str(),"srt"|"vtt"|"md"|"txt"|"docx"|"odt"|"rtf"|"pdf"){
            bail!("Choose a visible SRT, VTT, TXT, Markdown, PDF, DOCX, ODT or RTF file.");
        }
        let input=crate::chat_view::read_source(path).context("Couldn’t read this transcript. Choose a document up to 8 MB or UTF-8 captions.")?;
        let title=path.file_stem().and_then(|s|s.to_str()).unwrap_or(&input.name);
        let kind=match format.as_str(){"srt"=>"SRT captions","vtt"=>"WebVTT captions",_=>"Document text"};
        let mut note=Self::draft(brief(title,160),kind.into());
        if matches!(format.as_str(),"srt"|"vtt"){
            for (cue,text) in captions::parse(&input.text,format=="vtt")?{
                note.add_line(cue.0/1000,&text,Some(cue));
            }
            if note.cues.is_empty(){bail!("This file has no spoken captions.");}
        }else{
            note.transcript=input.text.trim_start_matches('\u{feff}').trim().to_string();
            if note.transcript.is_empty(){bail!("No transcript text was found.");}
        }
        Ok(note)
    }

    pub fn access_key(&self)->&str{self.revision.as_deref().unwrap_or(&self.id)}
    pub fn timed(&self)->bool{captions::aligned(&self.cues,&self.transcript)}
    pub fn first_words(&self)->String{
        let first=self.transcript.lines().next().unwrap_or_default();
        let raw=audio::timestamp(first).map_or(first,|(_,body)|body);
        brief(if raw.is_empty(){"Voice note"}else{raw},60)
    }
    pub(super) fn add_line(&mut self,time:u32,text:&str,cue:Option<Cue>){
        if !self.transcript.is_empty(){self.transcript.push('\n');}
        self.transcript.push_str(&format!("[{}] {}",audio::duration(time),text.trim()));
        self.cues.extend(cue);
    }

    pub fn revise(&mut self,title:&str,body:&str,saved:bool){
        let body=body.trim();
        if self.transcript!=body{
            self.transcript=body.to_string();
            self.summary=None;
            if !self.timed(){self.cues.clear();}
        }
        self.title=title.trim().into();
        if self.title.is_empty(){self.title=self.first_words();}
        // Attachments include the title and body. Old versions lose access
        // without changing the stable link to this saved note.
        if saved{self.revision=Some(format!("voice-{}",fresh()));}
    }

    pub fn context(&self)->String{
        let mut parts=vec![self.source.clone()];
        if self.seconds>0{parts.push(format!("Source {}",audio::duration(self.seconds)));}
        if !self.cues.is_empty(){parts.push(crate::ui::count(self.cues.len(),"caption","captions"));}
        parts.push(crate::ui::count(self.transcript.chars().count(),"character","characters"));
        parts.join(" · ")
    }
}
