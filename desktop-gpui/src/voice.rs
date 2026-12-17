mod transcript;
use crate::{Desk,audio::{self,Input,Update},chat::{fresh,Source},files::{Collection,Origin},inference::runtime,ui::Context};
use chrono::{DateTime,Utc};
use serde::{Deserialize,Serialize};
use smol::channel::{Receiver,Sender,unbounded};
use std::process::Stdio;
use tokio::{io::AsyncWriteExt,task::AbortHandle};

#[derive(Clone,Serialize,Deserialize,PartialEq)]
pub struct Note{
    pub id:String,
    pub title:String,
    pub transcript:String,
    pub when:DateTime<Utc>,
    pub seconds:u32,
    pub source:String,
    pub summary:Option<Summary>,
    #[serde(default,skip_serializing_if="Vec::is_empty")] pub cues:Vec<audio::captions::Cue>,
    #[serde(default,skip_serializing_if="Option::is_none")] revision:Option<String>,
}

#[derive(Clone,Serialize,Deserialize,PartialEq)]
pub struct Summary{
    pub model:String,
    pub text:String,
    pub actions:Vec<Action>,
}
#[derive(Clone,Serialize,Deserialize,PartialEq)]
pub struct Action{
    pub text:String,
    pub quote:String,
    pub review:Decision,
    #[serde(default,skip_serializing_if="Option::is_none")] pub inbox:Option<uuid::Uuid>,
    #[serde(default,skip_serializing_if="Option::is_none")] pub original:Option<String>,
}
impl Action{
    fn suggested(&self)->&str{self.original.as_deref().unwrap_or(&self.text)}
}
#[derive(Clone,Copy,Serialize,Deserialize,PartialEq,Eq)]
pub enum Decision{Pending,Kept,Hidden}

impl Note{
    pub fn draft(title:String,source:String)->Self{
        Self{id:format!("voice-{}",fresh()),title,source,when:Utc::now(),seconds:0,transcript:String::new(),summary:None,cues:Vec::new(),revision:None}
    }
    pub fn attachment(&self,text:String)->Source{
        Source{name:self.title.clone(),text,from_project:None,origin:Some(Origin{id:self.access_key().into(),location:None})}
    }
    pub fn matches(&self,q:&str)->bool{
        q.is_empty()||self.title.to_lowercase().contains(q)||self.transcript.to_lowercase().contains(q)
            ||self.summary.as_ref().is_some_and(|s|s.text.to_lowercase().contains(q)||s.actions.iter().any(|a|a.review!=Decision::Hidden&&a.text.to_lowercase().contains(q)))
    }
    pub fn export(&self)->String{
        let mut body=format!("# {}\n\n",self.title);
        if let Some(s)=&self.summary{
            body.push_str(&format!("## Summary · {}\n\n{}\n\n",s.model,s.text));
            for a in &s.actions{if a.review!=Decision::Hidden {
                let label=if a.review==Decision::Kept{"Saved"}else{"Suggested"};
                body.push_str(&format!("- {label} · {}\n  > {}\n",a.text,a.quote.replace('\n',"\n  > ")));
            }}
            if !s.actions.is_empty(){body.push('\n');}
        }
        body.push_str(&format!("## Transcript\n\n{}\n",self.transcript));body
    }

    pub fn parse_summary(&self,model:&str,text:&str)->Option<(Summary,usize)>{
        #[derive(Deserialize)]
        struct Suggestion{action:String,quote:String}
        #[derive(Deserialize)]
        struct Response{summary:String,#[serde(default)] actions:Vec<Suggestion>}
        let raw=text.get(text.find('{')?..=text.rfind('}')?)?;
        let result:Response=serde_json::from_str(raw).ok()?;
        let mut summary=Summary{model:model.into(),text:result.summary.trim().into(),actions:Vec::new()};
        if summary.text.is_empty(){return None;}
        let total=result.actions.len();
        for s in result.actions{
            let (action,quote)=(s.action.trim(),s.quote.trim());
            if action.is_empty()||quote.is_empty()||!self.transcript.contains(quote)
                ||summary.actions.iter().any(|a|a.suggested().eq_ignore_ascii_case(action)||a.quote==quote){continue;}
            let existing=self.summary.as_ref().and_then(|old|old.actions.iter().find(|a|a.suggested()==action&&a.quote==quote));
            summary.actions.push(existing.cloned().unwrap_or_else(||Action{text:action.into(),quote:quote.into(),review:Decision::Pending,inbox:None,original:None}));
        }
        let omitted=total-summary.actions.len();
        Some((summary,omitted))
    }
}
impl Collection{
    pub fn allows_voice(&self,id:&str)->bool{self.voice.iter().any(|n|n.access_key()==id)}
    pub fn voice_note(&self,id:&str)->Option<&Note>{self.voice.iter().find(|v|v.id==id)}
    pub fn review_voice(&mut self,id:&str,action:&Action,decision:Decision,title:Option<String>){
        let Some(note)=self.voice.iter_mut().find(|v|v.id==id)else{return;};
        let Some(item)=note.summary.as_mut().and_then(|s|s.actions.iter_mut().find(|a|*a==action)) else{return;};
        if item.review==Decision::Kept{return;}
        if decision==Decision::Kept{
            let Some(title)=title.filter(|s|!s.is_empty())else{return;};
            if item.review!=Decision::Pending||item.quote.is_empty()||!note.transcript.contains(&item.quote){return;}
            let copy=crate::inbox::draft(cloak_core::PrivateInboxSource::AudioTranscript,title.clone(),item.quote.clone(),Some("Voice Notes".into()));
            if title!=item.text{item.original=Some(std::mem::replace(&mut item.text,title));}
            item.inbox=Some(copy.id);
            self.inbox.insert(0,copy);
        }
        item.review=decision;
    }
}

#[derive(Default)]
pub enum Audio{
    #[default] Idle,
    Working(Active),
    Ready(Note),
    Failed(String),
}
pub struct Active{
    pub id:String,
    pub status:String,
    pub live:bool,
    pub playing:bool,
    pub recording:bool,
    pub finish:Option<Sender<()>>,
    pub note:Note,
    pub target:Option<String>,
    pub media:Option<String>,
    pub player:Option<Player>,
    cancel:AbortHandle,
}
pub struct Player{
    pub item:String,
    pub at:u32,
    pub length:u32,
    pub paused:bool,
    controls:Sender<String>,
}
impl Player{
    pub fn seek(&self,seconds:u32){
        let _=self.controls.try_send(seconds.min(self.length).to_string());
    }
    pub fn pause(&self,paused:bool){
        let _=self.controls.try_send(if paused{"pause"}else{"play"}.into());
    }
}
impl Audio{
    pub fn player(&self)->Option<&Player>{
        if let Self::Working(active)=self{active.player.as_ref()}else{None}
    }
}
impl Drop for Active{fn drop(&mut self){self.cancel.abort();}}

impl Desk{
    pub fn finish_dictation(&mut self,cx:&mut Context<Self>){
        if let Audio::Working(job)=&mut self.audio && let Some(stop)=job.finish.take(){
            let _=stop.try_send(());job.status="Finishing…".into();cx.notify();
        }
    }

    pub fn begin_audio(&mut self,input:Input,apple:bool,lang:String,target:Option<String>,cx:&mut Context<Self>){
        if matches!(self.audio,Audio::Working(_)|Audio::Ready(_)){return;}
        let live=matches!(input,Input::Recording);
        let (title,source)=match &input {
            Input::Recording=>("".into(),"Microphone"),
            Input::Sample=>("Library hours".into(),"Sample"),
            Input::File(p)=>(crate::ui::brief(&p.file_stem().unwrap_or_default().to_string_lossy(),160),"Imported"),
            Input::Bytes(_,_)|Input::Scan(..)=>("".into(),"Media"),
        };
        if live&&!audio::speech_available(){
            self.audio=Audio::Failed("Install the offline voice pack to use the microphone.".into());cx.notify();return;
        }
        let note=Note::draft(title,format!("{source} · {}",if apple{"Apple Speech"}else{"Whisper"}));
        let (tx,rx)=unbounded();
        let (stop,finish)=unbounded();
        let job=runtime().spawn(async move{
            let result=audio::recognize(input,apple,&lang,finish,&tx).await;
            let _=tx.try_send(Update::Complete(result));
        });
        let id=fresh();
        self.audio=Audio::Working(Active{id:id.clone(),status:if live{"Opening microphone…"}else{"Reading recording…"}.into(),live,recording:false,playing:false,
            finish:live.then_some(stop),target,media:None,player:None,cancel:job.abort_handle(),note});
        self.listen_audio(id,rx,cx);
    }

    fn listen_audio(&self,id:String,rx:Receiver<Update>,cx:&mut Context<Self>){
        cx.notify();
        cx.spawn(async move|weak,cx|{
            while let Ok(event)=rx.recv().await{
                if !matches!(weak.update(cx,|d,cx|d.audio_event(&id,event,cx)),Ok(true)){return;}
            }
            let _=weak.update(cx,|d,cx|d.audio_event(&id,Update::Complete(Err(anyhow::anyhow!("Recording interrupted."))),cx));
        }).detach();
    }

    fn audio_event(&mut self,id:&str,event:Update,cx:&mut Context<Self>)->bool{
        let Audio::Working(job)=&mut self.audio else{return false;};
        if job.id!=id{return false;}
        match event {
            Update::Progress(message)=>job.status=message,
            Update::Waveform{..}=>{}
            Update::Duration(length)=>if let Some(p)=&mut job.player{p.length=length;},
            Update::Position{time,paused}=>if let Some(p)=&mut job.player{
                p.at=time.min(p.length);
                p.paused=paused;
                job.status=if paused{"Paused"}else{"Playing"}.into();
            },
            Update::Recording(t) if job.finish.is_some()=>{job.recording=true;job.status=format!("Recording · {}",audio::duration(t));}
            Update::Recording(_)=>{}
            Update::Part{time,text,cue}=>{
                if job.target.is_none(){
                    job.note.add_line(time,&text,cue);
                }else{
                    if !job.note.transcript.is_empty(){job.note.transcript.push('\n');}
                    job.note.transcript.push_str(text.trim());
                }
            }
            Update::Complete(result)=>{
                let Audio::Working(job)=std::mem::take(&mut self.audio)else{return false;};
                match result{
                    Err(e)=>self.audio=Audio::Failed(e.to_string()),
                    Ok(_) if job.playing=>{}
                    Ok(_) if job.note.transcript.trim().is_empty()=>self.audio=Audio::Failed("No speech found. Try a clearer recording.".into()),
                    Ok(_) if job.target.is_some()=>{
                        if let Some(chat)=job.target.as_ref().filter(|id|self.chats.items.get(*id).is_some_and(|c|!c.deleting)){
                            self.edit_chat(chat,true,cx,|c|{
                                if !c.draft.is_empty()&&!c.draft.ends_with(char::is_whitespace){c.draft.push(' ');}
                                c.draft.push_str(&job.note.transcript);
                            });
                        }
                    }
                    Ok(seconds)=>{
                        let mut note=job.note.clone();
                        note.seconds=seconds;
                        if note.title.is_empty(){note.title=note.first_words();}
                        if !note.timed(){note.cues.clear();}
                        self.audio=Audio::Ready(note);
                    }
                }
                cx.notify();return false;
            }
        }
        cx.notify();true
    }
    pub fn play_media(&mut self,folder:&crate::project::Project,item:&crate::media::Item,offset:u32,cx:&mut Context<Self>){
        if matches!(self.audio,Audio::Working(_)|Audio::Ready(_))||self.files.data.folder(&folder.generation).is_none(){return;}
        let (controls,commands)=unbounded();
        let (tx,rx)=unbounded();
        let player=Player{item:item.id.clone(),at:offset,length:0,paused:false,controls};
        let recording=item.file(folder);
        let job=runtime().spawn(async move{
            let result=recording.play(offset,commands,&tx).await;
            let _=tx.try_send(Update::Complete(result));
        });
        let id=fresh();
        self.audio=Audio::Working(Active{id:id.clone(),status:"Opening recording…".into(),live:false,
            playing:true,recording:false,finish:None,note:Note::draft(String::new(),String::new()),target:None,
            media:Some(folder.generation.clone()),player:Some(player),cancel:job.abort_handle()});
        self.listen_audio(id,rx,cx);
    }

    pub fn speak(&mut self,text:String,cx:&mut Context<Self>){
        if !cfg!(target_os="macos")||matches!(self.audio,Audio::Working(_)|Audio::Ready(_)){return;}
        let job=runtime().spawn(async move{
            let mut speech=tokio::process::Command::new("/usr/bin/say").args(["-f","-"]).env_clear().kill_on_drop(true)
                .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
            if let Some(mut io)=speech.stdin.take(){io.write_all(text.as_bytes()).await?;}
            if !speech.wait().await?.success(){anyhow::bail!("Couldn’t read this aloud.");}
            Ok(0)
        });
        self.playback(job,None,cx);
    }
    pub fn playback(&mut self,job:tokio::task::JoinHandle<anyhow::Result<u32>>,media:Option<String>,cx:&mut Context<Self>){
        let id=fresh();
        self.audio=Audio::Working(Active{id:id.clone(),status:if media.is_some(){"Playing recording"}else{"Reading aloud"}.into(),live:false,playing:true,recording:false,finish:None,
            target:None,media,player:None,cancel:job.abort_handle(),note:Note::draft(String::new(),String::new())});
        cx.notify();
        cx.spawn(async move|weak,cx|{
            let result=job.await.unwrap_or_else(|_|Err(anyhow::anyhow!("Playback interrupted.")));
            let _=weak.update(cx,|d,cx|d.audio_event(&id,Update::Complete(result),cx));
        }).detach();
    }
}
