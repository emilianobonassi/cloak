//! The saved text stays independently readable. Keep the source intervals
//! separately so a spoken line can be corrected without rounding its timing.
use anyhow::{Result,Context as _,bail};
use serde::{Serialize,Deserialize};
use std::fmt::Write;

#[derive(Clone,Copy,Serialize,Deserialize,PartialEq)]
pub struct Cue(pub u32,pub u32);

fn millis(raw:&str)->Option<u32>{
    let (whole,part)=raw.trim().split_once([',','.'])?;
    let mut fields=whole.rsplit(':');
    let seconds=fields.next()?.parse::<u32>().ok()?;
    let minutes=fields.next()?.parse::<u32>().ok()?;
    let hours=fields.next().unwrap_or("0").parse::<u32>().ok()?;
    if fields.next().is_some()||minutes>=60||seconds>=60||part.is_empty()||part.len()>3{return None;}
    let ms=part.parse::<u32>().ok()?*10u32.pow(3-part.len()as u32);
    hours.checked_mul(3_600_000)?.checked_add((minutes*60+seconds)*1000+ms)
}

fn block(block:&str,vtt:bool)->Option<(Cue,String)>{
    let mut lines=block.lines();
    let first=lines.next()?.trim();
    let times=if first.contains("-->"){first}
        else if vtt||first.bytes().all(|b|b.is_ascii_digit()){lines.next()?}
        else{return None;};
    let (from,to)=times.split_once("-->")?;
    let (start,end)=(millis(from)?,millis(to.split_whitespace().next()?)?);
    let text=lines.map(str::trim).collect::<Vec<_>>().join(" ");
    if start>=end||text.is_empty()||text.contains("-->"){return None;}
    Some((Cue(start,end),text))
}

pub fn parse(input:&str,vtt:bool)->Result<Vec<(Cue,String)>>{
    let input=input.trim_start_matches('\u{feff}').replace("\r\n","\n").replace('\r',"\n");
    let mut blocks=input.trim().split("\n\n").map(str::trim).filter(|s|!s.is_empty());
    if vtt&&!blocks.next().is_some_and(|h|!h.contains("-->")&&h.split_whitespace().next()==Some("WEBVTT")){
        bail!("A WebVTT file needs a WEBVTT header and a blank line before the first caption.");
    }
    let mut out=Vec::new();
    for part in blocks{
        if vtt&&matches!(part.split_whitespace().next(),Some("NOTE"|"STYLE"|"REGION"))&&!part.contains("-->"){continue;}
        let (cue,words)=block(part,vtt).with_context(||format!("Check caption {}. Each needs start and end times, text and a blank line.",out.len()+1))?;
        if out.last().is_some_and(|(Cue(start,_),_)|*start>cue.0){
            bail!("Caption {} starts before the preceding caption.",out.len()+1);
        }
        out.push((cue,words));
    }
    Ok(out)
}

pub fn aligned(cues:&[Cue],text:&str)->bool{
    if cues.is_empty(){return false;}
    let mut lines=text.lines();
    cues.iter().all(|Cue(start,end)|start<end&&lines.next().and_then(super::timestamp)
        .is_some_and(|(time,words)|*start/1000==time&&!words.is_empty()&&!words.contains("-->")))&&lines.next().is_none()
}

pub fn export(cues:&[Cue],text:&str,vtt:bool)->Option<String>{
    if !aligned(cues,text){return None;}
    let mut output=if vtt{"WEBVTT\n\n".to_string()}else{String::new()};
    let sep=if vtt{'.'}else{','};
    let stamp=|ms:u32|format!("{:02}:{:02}:{:02}{sep}{:03}",ms/3_600_000,ms/60_000%60,ms/1000%60,ms%1000);
    for (i,(Cue(start,end),line)) in cues.iter().zip(text.lines()).enumerate(){
        let (_,words)=super::timestamp(line)?;
        if !vtt{writeln!(output,"{}",i+1).ok()?;}
        writeln!(output,"{} --> {}\n{words}\n",stamp(*start),stamp(*end)).ok()?;
    }
    Some(output)
}
