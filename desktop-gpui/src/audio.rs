pub mod captions;
use captions::Cue;
use crate::{bin,library::source_file};
use anyhow::{Result,Context as _,bail};
use base64::{Engine as _,engine::general_purpose::STANDARD};
use serde::Deserialize;
use smol::channel::{Sender,Receiver};
use std::{path::{Path,PathBuf},process::Stdio,time::Duration};
use tokio::{io::{AsyncBufReadExt,AsyncWriteExt,BufReader},process::Command};

#[cfg(not(target_os="macos"))]
pub const AUDIO:&[&str]=&["wav","flac","mp3"];
#[cfg(target_os="macos")]
pub const AUDIO:&[&str]=&["wav","mp3","m4a","aiff","aif","aac","flac","caf","mp4","mov","m4v"];
pub const BYTES:u64=256<<20;
const RATE:usize=32_000;

#[derive(Deserialize)]
pub struct Frame{
    pub state:String,
    #[serde(default)] pub text:String,
    #[serde(default)] pub seconds:f64,
    #[serde(default)] pub end:Option<f64>,
    #[serde(default)] pub data:Option<String>,
    #[serde(default)] pub tags:Vec<String>,
}

pub enum Input{
    Sample,
    Recording,
    File(PathBuf),
    Bytes(String,Vec<u8>),
    Scan(String,Vec<u8>,bool),
}

pub enum Update {
    Recording(u32),
    Progress(String),
    Duration(u32),
    Position{time:u32,paused:bool},
    Waveform{peaks:Vec<u16>,available:bool},
    Part{time:u32,text:String,cue:Option<Cue>},
    Complete(Result<u32>),
}

pub fn duration(n:u32)->String{
    if n>=3600 { format!("{}:{:02}:{:02}",n/3600,n/60%60,n%60) }
    else {format!("{}:{:02}",n/60,n%60)}
}
pub fn speech_available()->bool{
    crate::resources().is_ok_and(|p|p.join("cloak-voice-base.bin").is_file())&&bin(executable()).is_ok_and(|p|p.is_file())
}
fn executable()->&'static str {if cfg!(windows){"cloak-transcribe.exe"}else{"cloak-transcribe"}}

pub fn platform()->Result<Command>{
    let file=bin("cloak-platform")?;
    if !cfg!(target_os="macos")||!file.is_file(){bail!("The Mac media helper isn’t installed.");}
    let mut cmd=Command::new(file);
    cmd.env_clear().stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    Ok(cmd)
}

fn wav(pcm:&[u8])->Vec<u8>{
    let n=pcm.len() as u32;
    let mut bytes=Vec::with_capacity(pcm.len()+44);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36+n).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend_from_slice(&16_000u32.to_le_bytes());
    bytes.extend_from_slice(&(RATE as u32).to_le_bytes());
    bytes.extend_from_slice(b"\x02\0\x10\0data");
    bytes.extend_from_slice(&n.to_le_bytes());
    bytes.extend_from_slice(pcm);
    bytes
}

async fn whisper(input:Vec<u8>,lang:&str,offset:u32,tx:&Sender<Update>)->Result<u32>{
    if !speech_available(){bail!("The offline voice pack is missing. Reopen Cloak with the voice pack installed.");}
    let mut command=Command::new(bin(executable())?);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child=command.env_clear().arg("-m").arg(crate::resources()?.join("cloak-voice-base.bin"))
        .args(["-l",lang,"-np","-t","3","-osrt","-of","-","-f","-"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn()
        .context("Couldn’t start local speech recognition.")?;
    let mut pipe=child.stdin.take().context("Unable to open audio input.")?;
    pipe.write_all(&input).await.context("Couldn’t send this recording to Whisper.")?;
    drop(pipe);
    let output=child.wait_with_output().await?;
    if !output.status.success(){bail!("Whisper couldn’t transcribe this recording.");}
    let mut last=offset;
    for (Cue(start,end),text) in captions::parse(&String::from_utf8_lossy(&output.stdout),false)
        .context("Whisper returned unreadable timings. Try a shorter recording.")?{
        if matches!(text.as_str(),"[BLANK_AUDIO]"|"[ Silence ]"){continue;}
        let cue=Cue(offset.saturating_add(start),offset.saturating_add(end));
        last=last.max(cue.1);
        let _=tx.try_send(Update::Part{time:cue.0/1000,text,cue:Some(cue)});
    }
    Ok(last.div_ceil(1000))
}

fn speech_locale(language:&str)->&str{if language=="en"{"en-US"}else{language}}

pub async fn check_speech(language:&str)->Result<()>{
    let mut command=platform()?;
    command.args(["speech-status",speech_locale(language)]);
    let output=tokio::time::timeout(Duration::from_secs(15),command.output()).await.context("The Apple Speech check timed out.")??;
    let reply:Frame=serde_json::from_slice(&output.stdout).context("Apple Speech did not report language availability.")?;
    if !output.status.success()||reply.state!="ready"{bail!("{}",reply.text);}
    Ok(())
}

async fn native(path:Option<&Path>,apple:bool,lang:&str,scan:Option<bool>,finish:Receiver<()>,tx:&Sender<Update>)->Result<u32>{
    let mut command=platform()?;
    match path {
        Some(path) if apple=>{command.args(["transcribe",lang]).arg(path);}
        Some(path)=>{command.arg("decode").arg(path);}
        None=>{command.arg("record").stdin(Stdio::piped());}
    }
    let mut child=command.spawn().context("Couldn’t open the Mac media helper.")?;
    let mut source=BufReader::new(child.stdout.take().context("No audio stream.")?).lines();
    if let Some(mut pipe)=child.stdin.take(){
        // Stop capture immediately even while the preceding chunk is still being transcribed.
        tokio::spawn(async move{
            let _=finish.recv().await;
            let _=pipe.write_all(b"stop\n").await;
        });
    }
    let mut samples=Vec::new();
    let mut waveform=scan.map(|_|Peaks::default());
    let mut transcribe=scan.unwrap_or(true);
    let mut total=0;
    let mut last=0;
    let mut ended=None;
    loop{
        let Some(line)=source.next_line().await? else{break;};
        let frame:Frame=serde_json::from_str(&line)?;
        match frame.state.as_str(){
            "error"=>bail!("{}",frame.text),
            "recording"=>{let _=tx.try_send(Update::Recording(0));}
            "segment"=>{
                let start=(frame.seconds*1000.).round()as u32;
                let cue=frame.end.map(|t|(t*1000.).round()as u32).filter(|end|*end>start).map(|end|Cue(start,end));
                let text=frame.text.split_whitespace().collect::<Vec<_>>().join(" ");
                if !text.is_empty(){let _=tx.try_send(Update::Part{time:start/1000,text,cue});}
            }
            "pcm"=>{
                let start=samples.len();
                STANDARD.decode_vec(frame.data.unwrap_or_default(),&mut samples)?;
                if let Some(wave)=waveform.as_mut(){wave.add(&samples[start..]);}
                if !transcribe{total+=samples.len();samples.clear();continue;}
                let now=(total+samples.len())/RATE;
                if now>last&&path.is_none(){
                    let _=tx.try_send(Update::Recording(now as u32));
                }
                last=now;
                if samples.len()>=RATE*90{
                    if path.is_some(){let _=tx.try_send(Update::Progress(format!("Transcribing through {}…",duration(now as u32))));}
                    // Look for a quiet gap to separate chunks during long recordings.
                    let min=RATE*75;
                    let end=samples[min..].chunks_exact(640).enumerate().min_by_key(|(_,b)|{
                        b.chunks_exact(2).map(|v|i16::from_le_bytes([v[0],v[1]]).unsigned_abs() as u32).sum::<u32>()
                    }).map_or(samples.len(),|(i,_)|min+i*640);
                    let bytes=wav(&samples[..end]);
                    samples.drain(..end);
                    if let Err(error)=whisper(bytes,lang,(total/(RATE/1000))as u32,tx).await{
                        if scan.is_none(){return Err(error);}
                        transcribe=false;
                    }
                    total+=end;
                }
            }
            "finished"=>{ended=Some(frame.seconds);break;}
            _=>{}
        }
    }
    if !child.wait().await?.success()||ended.is_none(){bail!("The recording was interrupted.");}
    let size=total+samples.len();
    if transcribe&&!samples.is_empty(){
        let _=tx.try_send(Update::Progress("Transcribing with Whisper…".into()));
        if let Err(error)=whisper(wav(&samples),lang,(total/(RATE/1000))as u32,tx).await{
            if scan.is_none(){return Err(error);}
            transcribe=false;
        }
    }
    if let Some(wave)=waveform{
        let _=tx.try_send(Update::Waveform{peaks:wave.finish(),available:transcribe});
    }
    Ok(ended.unwrap_or_default().max(size as f64/RATE as f64).round()as u32)
}
pub async fn recognize(input:Input,apple:bool,lang:&str,finish:Receiver<()>,tx:&Sender<Update>)->Result<u32>{
    if matches!(input,Input::Recording){return native(None,false,lang,None,finish,tx).await;}
    let scan=match &input{Input::Scan(_,_,on)=>Some(*on&&speech_available()),_=>None};
    let (name,data)=match input {
        Input::Sample=>("wav".into(),include_bytes!("../assets/LibraryHours.wav").to_vec()),
        Input::File(path)=>smol::unblock(move||{
            let ext=path.extension().and_then(|s|s.to_str()).unwrap_or_default().to_lowercase();
            source_file(&path,BYTES,AUDIO).map(|bytes|(ext,bytes))
        }).await.map_err(|e|match e.downcast_ref::<std::io::Error>().map(|e|e.kind()){
            Some(std::io::ErrorKind::PermissionDenied)=>anyhow::anyhow!("Choose the original recording in a readable folder, outside links or junctions."),
            Some(std::io::ErrorKind::InvalidData)=>anyhow::anyhow!("Choose a recording up to 256 MB."),
            _=>anyhow::anyhow!("Couldn’t read that recording. Check its location and format, then open it again."),
        })?,
        Input::Bytes(ext,data)|Input::Scan(ext,data,_)=>(ext,data),
        Input::Recording=>unreachable!(),
    };
    if !cfg!(target_os="macos")||(!apple&&platform().is_err()){
        if scan==Some(false){
            let _=tx.try_send(Update::Waveform{peaks:vec![],available:false});
            return Ok(0);
        }
        return whisper(data,lang,0,tx).await;
    }
    let mut file=tempfile::Builder::new().suffix(&format!(".{name}")).tempfile()?;
    std::io::Write::write_all(&mut file,&data)?;
    drop(data);
    let locale=if apple{speech_locale(lang)}else{lang};
    tokio::time::timeout(Duration::from_secs(1800),native(Some(file.path()),apple,locale,scan,finish,tx))
        .await.context("Audio processing took too long. Try a shorter clip.")?
}

/// Reduce the actual mono PCM to amplitude peaks while decoding. Only the final
/// row of peaks survives the scan. The encrypted note contains no audio samples.
#[derive(Default)]
struct Peaks {chunks:Vec<u16>,bytes:usize}
impl Peaks {
    fn add(&mut self,mut data:&[u8]){
        const STEP:usize=RATE/16;
        while !data.is_empty(){
            if self.bytes==0{self.chunks.push(0);}
            let (chunk,rest)=data.split_at(data.len().min(STEP-self.bytes));
            let peak=chunk.chunks_exact(2).map(|v|i16::from_le_bytes([v[0],v[1]]).unsigned_abs()).max().unwrap_or(0);
            if let Some(last)=self.chunks.last_mut(){*last=(*last).max(peak);}
            self.bytes=(self.bytes+chunk.len())%STEP;
            data=rest;
        }
    }

    fn finish(self)->Vec<u16>{
        self.chunks.chunks(self.chunks.len().div_ceil(96).max(1)).map(|c|c.iter().copied().max().unwrap_or(0)).collect()
    }
}

/// Parse the bracketed format used by Whisper, Apple Speech and saved voice notes.
pub fn timestamp(line:&str)->Option<(u32,&str)>{
    let (stamp,body)=line.trim_start().strip_prefix('[')?.split_once(']')?;
    let mut fields=stamp.rsplit(':');
    let seconds=fields.next()?.parse::<u32>().ok()?;
    let minutes=fields.next()?.parse::<u32>().ok()?;
    let hours=fields.next().unwrap_or("0").parse::<u32>().ok()?;
    if fields.next().is_some()||minutes>=60||seconds>=60{return None;}
    let time=hours.checked_mul(3600)?.checked_add(minutes*60+seconds)?;
    Some((time,body.trim_start()))
}

