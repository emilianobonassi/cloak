use crate::{audio::{self,Input,Update},chat::{Source,fresh},files::{Origin,Location},inference::runtime,project::{Project,hash},ui::{Image,ImageFormat}};
use anyhow::{bail,Result,Context as _};
use base64::{Engine as _,engine::general_purpose::STANDARD};
use smol::channel::{Receiver,Sender,unbounded};
use std::{collections::HashMap,path::Path,sync::Arc,process::Stdio,time::Duration};
use tokio::{io::{AsyncBufReadExt,AsyncWriteExt,BufReader},task::AbortHandle};

pub const IMAGES:&[&str]=&["png","jpg","jpeg","tif","tiff","webp","bmp","heic","heif","gif"];
pub const MAX_IMAGE:u64=32<<20;

pub fn ext(p:&Path)->String{p.extension().and_then(|s|s.to_str()).unwrap_or_default().to_lowercase()}
pub fn image(p:&Path)->bool{IMAGES.contains(&ext(p).as_str())}
pub fn limit(name:&str)->Option<u64>{
    let path=Path::new(name);
    if path.components().any(|s|s.as_os_str().to_string_lossy().to_lowercase().contains(".env."))||cloak_core::is_refused_secret_file(path){return None;}
    if image(path){Some(MAX_IMAGE)}else if audio::AUDIO.contains(&ext(path).as_str()){Some(audio::BYTES)}else{None}
}

#[derive(Clone,Default)]
pub struct Readout{
    pub text:String,
    pub tags:Vec<String>,
    pub thumbnail:Option<Arc<Image>>,
    pub pixels:Option<(u32,u32)>,
    pub regions:Vec<[f32;4]>,
    pub waveform:Vec<u16>,
    pub cues:Vec<audio::captions::Cue>,
    pub note:Option<&'static str>,
}

fn decode(data:Vec<u8>,large:bool)->Result<Readout>{
    use ::image::{ImageReader,ImageDecoder,DynamicImage,Limits,codecs::jpeg::JpegEncoder};
    let mut reader=ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
    let mut limits=Limits::default();
    limits.max_alloc=Some(128<<20);
    reader.limits(limits);
    let mut decoder=reader.into_decoder()?;
    if decoder.total_bytes()>128<<20{bail!("This image is too large to preview.");}
    let orientation=decoder.orientation()?;
    let mut photo=DynamicImage::from_decoder(decoder)?;
    photo.apply_orientation(orientation);
    let (width,height)=(photo.width(),photo.height());
    let size=if large{2560}else{320};
    if width.max(height)>size{photo=photo.thumbnail(size,size);}
    let mut bytes=vec![];
    JpegEncoder::new_with_quality(&mut bytes,if large{90}else{80}).encode_image(&photo.into_rgb8())?;
    Ok(Readout{pixels:Some((width,height)),thumbnail:Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg,bytes))),
        note:Some("Text recognition is unavailable on this device."),..Default::default()})
}

#[derive(serde::Deserialize)]
struct Photo{
    #[serde(flatten)] frame:audio::Frame,
    #[serde(default)] width:u32,
    #[serde(default)] height:u32,
    #[serde(default)] regions:Vec<[f32;4]>,
    #[serde(default)] recognized:bool,
}
impl Photo{
    fn readout(self)->Readout{
        let frame=self.frame;
        let thumbnail=frame.data.and_then(|s|STANDARD.decode(s).ok()).filter(|x|!x.is_empty())
            .map(|data|Arc::new(Image::from_bytes(ImageFormat::Jpeg,data)));
        let pixels=(self.width>0&&self.height>0).then_some((self.width,self.height));
        let note=(!self.recognized&&frame.text.is_empty()).then_some("Text recognition was unavailable for this image.");
        Readout{text:frame.text,tags:frame.tags,thumbnail,pixels,note,regions:self.regions,..Default::default()}
    }
}

async fn inspect(data:Vec<u8>,large:bool,mut preview:Option<(&Sender<Change>,Item)>)->Result<Readout>{
    let Ok(mut helper)=audio::platform()else{return smol::unblock(move||decode(data,large)).await;};
    helper.arg("image").arg(if large{"large"}else if preview.is_some(){"scan"}else{"text"});
    let mut child=helper.stdin(Stdio::piped()).spawn()?;
    if let Some(mut pipe)=child.stdin.take(){pipe.write_all(&data).await?;}
    drop(data);
    let mut events=BufReader::new(child.stdout.take().context("No image stream.")?).lines();
    while let Some(line)=events.next_line().await?{
        let photo:Photo=serde_json::from_str(&line)?;
        if photo.frame.state=="preview"{
            if let Some((tx,mut item))=preview.take(){
                item.readout=photo.readout();
                item.readout.note=Some("Reading image text…");
                let _=tx.send(Change::Preview(item)).await;
            }
        }else if photo.frame.state=="image"&&child.wait().await?.success(){
            return Ok(photo.readout());
        }else{break;}
    }
    bail!("Unreadable image.")
}
pub fn selected_text(bytes:Vec<u8>)->Result<String>{
    let item=runtime().block_on(async{tokio::time::timeout(Duration::from_secs(120),inspect(bytes,false,None)).await})??;
    if item.text.trim().is_empty(){bail!("No readable text in this image.");}
    Ok(item.text)
}

pub struct Item{
    pub id:String,
    pub name:String,
    pub digest:String,
    pub readout:Readout,
    pub seconds:Option<u32>,
}

impl Item{
    pub fn matches(&self,query:&str)->bool{
        if query.is_empty(){return true;}
        let index=format!("{} {} {}",self.name,self.readout.tags.join(" "),self.readout.text).to_lowercase();
        query.split_whitespace().all(|q|index.contains(q))
    }
    pub fn source(&self,folder:&str,text:String)->Source{
        Source{name:self.name.clone(),text,from_project:None,
            origin:Some(Origin{id:folder.into(),location:Some(Location::Media{path:self.name.clone(),digest:self.digest.clone()})})}
    }
    pub fn file(&self,project:&Project)->File{
        File{project:project.clone(),path:self.name.clone(),digest:self.digest.clone()}
    }
    async fn read(project:Project,name:String,language:Option<&str>,tx:&Sender<Change>,seen:&mut HashMap<(bool,String),String>)->Result<Change>{
        let path=name.clone();
        let (data,digest)=smol::unblock(move||->Result<_>{
            let bytes=project.media_bytes(&path)?;
            let digest=hash(&bytes);
            Ok((bytes,digest))
        }).await?;
        let path=Path::new(&name);
        let id=fresh();
        let key=(image(path),digest.clone());
        if let Some(prior)=seen.get(&key){return Ok(Change::Copy(prior.clone(),name));}
        let (readout,seconds)=if key.0{
            let thumbnail=Self{id:id.clone(),name:name.clone(),digest:digest.clone(),seconds:None,readout:Readout::default()};
            (tokio::time::timeout(Duration::from_secs(120),inspect(data,false,Some((tx,thumbnail)))).await??,None)
        }else{
            let (tx,rx)=unbounded();
            let (_,finish)=unbounded();
            let input=Input::Scan(ext(path),data,language.is_some());
            let length=audio::recognize(input,false,language.unwrap_or("auto"),finish,&tx).await?;
            let mut readout=Readout::default();
            while let Ok(update)=rx.try_recv(){
                match update{
                    Update::Part{time,text,cue}=>{
                        readout.cues.extend(cue);
                        if !readout.text.is_empty(){readout.text.push('\n');}
                        readout.text.push_str(&format!("[{}] {}",audio::duration(time),text.trim()));
                    }
                    Update::Waveform{peaks,available}=>{
                        readout.waveform=peaks;
                        if !available{
                            readout.text.clear();readout.cues.clear();
                            readout.note=Some(if !audio::speech_available(){"The offline voice pack is missing."}
                                else if language.is_none(){"Transcription was off for this scan."}
                                else{"Transcription couldn’t finish. Try a shorter recording."});
                        }
                    }
                    _=>{}
                }
            }
            (readout,Some(length))
        };
        seen.insert(key,id.clone());
        Ok(Change::Read(Self{id,name,digest,readout,seconds}))
    }
}

pub enum Change{
    Found(usize),
    Next(String),
    Read(Item),
    Preview(Item),
    Copy(String,String),
    Skipped(String),
    Done,
    Error,
}

pub struct Scan{
    pub id:String,
    pub folder:Project,
    pub records:Vec<Item>,
    pub total:usize,
    pub skipped:Vec<String>,
    pub note:String,
    pub job:Option<AbortHandle>,
    pub previewing:bool,
    thumbnails:usize,
    copies:HashMap<String,usize>,
}
impl Drop for Scan{fn drop(&mut self){if let Some(job)=self.job.take(){job.abort();}}}

impl Scan{
    pub fn begin(folder:Project,language:Option<&'static str>)->(Self,Receiver<Change>){
        let (tx,rx)=smol::channel::bounded(8);
        let root=folder.clone();
        let job=runtime().spawn(async move{
            let start=smol::unblock(move||->Result<_>{
                let active=root.reopen(root.path.clone())?;
                let paths=active.files_up_to(audio::BYTES)?.into_iter().filter(|name|limit(name).is_some()).collect::<Vec<_>>();
                Ok((active,paths))
            }).await;
            let Ok((active,paths))=start else{let _=tx.send(Change::Error).await;return;};
            let _=tx.send(Change::Found(paths.len())).await;
            let mut seen=HashMap::new();
            for name in paths{
                if tx.send(Change::Next(name.clone())).await.is_err(){return;}
                let change=Item::read(active.clone(),name.clone(),language,&tx,&mut seen).await.unwrap_or(Change::Skipped(name));
                if tx.send(change).await.is_err(){return;}
            }
            let _=tx.send(Change::Done).await;
        });
        (Self{id:fresh(),folder,records:vec![],total:0,skipped:vec![],note:"Finding media…".into(),
            job:Some(job.abort_handle()),previewing:false,thumbnails:0,copies:HashMap::new()},rx)
    }

    pub fn item(&self,id:&str)->Option<&Item>{self.records.iter().find(|item|item.id==id)}
    pub fn copies(&self,item:&Item)->usize{self.copies.get(&item.digest).copied().unwrap_or(1)}
    pub fn duplicates(&self)->bool{self.copies.values().any(|n|*n>1)}
    pub fn update(&mut self,completed:Item){
        if self.previewing&&let Some(last)=self.records.last_mut()&&last.id==completed.id{
            let photo=last.readout.thumbnail.take();
            last.readout=completed.readout;
            if last.readout.thumbnail.is_none(){last.readout.thumbnail=photo;}
            self.previewing=false;
        }else{self.push(completed);}
    }
    pub fn interrupted(&mut self){
        if self.previewing&&let Some(last)=self.records.last_mut(){
            last.readout.note=Some("Image text was interrupted. Rescan to try again.");
        }
        self.previewing=false;
    }
    pub fn copy(&mut self,source:&str,name:String){
        if let Some(prior)=self.item(source){
            self.push(Item{id:fresh(),name,digest:prior.digest.clone(),readout:prior.readout.clone(),seconds:prior.seconds});
        }
    }
    pub fn push(&mut self,mut item:Item){
        let copies=self.copies.entry(item.digest.clone()).or_insert(0);
        *copies+=1;
        // Keep every search hit. Larger collections can open a photo on demand.
        if *copies==1&&let Some(image)=&item.readout.thumbnail{
            let size=image.bytes.len();
            if self.thumbnails+size>32<<20{item.readout.thumbnail=None;}
            else{self.thumbnails+=size;}
        }
        self.records.push(item);
    }
}

/// A delayed action opens the same approved file and verifies its content.
pub struct File{project:Project,path:String,digest:String}
impl File{
    pub async fn verified(self)->Result<Vec<u8>>{
        smol::unblock(move||->Result<_>{
            let project=self.project.reopen(self.project.path.clone())?;
            let bytes=project.media_bytes(&self.path)?;
            if hash(&bytes)!=self.digest{bail!("Media changed.");}
            Ok(bytes)
        }).await.context("The file changed or moved. Scan the folder again.")
    }

    pub async fn enlarge(self)->Result<Readout>{
        let data=self.verified().await?;
        tokio::time::timeout(Duration::from_secs(60),inspect(data,true,None)).await
            .context("This image took too long to open.")?.context("Couldn’t expand this image.")
    }

    pub async fn play(self,offset:u32,commands:Receiver<String>,tx:&Sender<Update>)->Result<u32>{
        let bytes=self.verified().await?;
        let mut player=audio::platform()?.arg("player").arg(bytes.len().to_string()).arg(offset.to_string())
            .stdin(Stdio::piped()).spawn().context("Couldn’t open the Mac playback helper.")?;
        let mut pipe=player.stdin.take().context("No player input.")?;
        pipe.write_all(&bytes).await.context("Couldn’t load this recording.")?;
        drop(bytes);
        let mut events=BufReader::new(player.stdout.take().context("No player output.")?).lines();
        loop{
            tokio::select!{
                command=commands.recv()=>{
                    let Ok(command)=command else{break;};
                    pipe.write_all(format!("{command}\n").as_bytes()).await.context("Playback stopped.")?;
                }
                line=events.next_line()=>{
                    let Some(line)=line? else{bail!("Playback was interrupted.");};
                    let event:audio::Frame=serde_json::from_str(&line)?;
                    let update=match event.state.as_str(){
                        "duration"=>Update::Duration(event.seconds.ceil() as u32),
                        "paused"|"playing"=>Update::Position{time:event.seconds as u32,paused:event.state=="paused"},
                        "finished"=>break,
                        "error"=>bail!("Couldn’t play this audio track. Try an audio-only file."),
                        _=>continue,
                    };
                    if tx.try_send(update).is_err(){return Ok(0);}
                }
            }
        }
        drop(pipe);
        if !player.wait().await?.success(){bail!("Couldn’t play this recording.");}
        Ok(0)
    }
}

