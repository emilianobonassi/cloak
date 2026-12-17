use crate::{Desk, ui::{Context,count,number},catalog::{downloads,size},inference::runtime,websites};
use std::{collections::{BTreeMap,HashMap},path::{Path,PathBuf},sync::{Arc,LazyLock},time::{Duration,Instant},io::{Read,Write},fs::{self,File}};
use anyhow::{Context as _,Result,bail,ensure};
use cloak_core::storage;
use serde::{Deserialize,Serialize};
use smol::channel::{Sender,Receiver};
use tokio::io::AsyncWriteExt;
use chrono::{Utc,DateTime};

pub static PACKS:LazyLock<Vec<Pack>>=LazyLock::new(||serde_json::from_str(include_str!("../../reference/offline-datasets.json")).expect("Bundled pack catalog"));

#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
pub struct Pack{
    pub id:String,pub name:String,pub tiers:Vec<Tier>,pub files:Vec<Asset>,pub website_url:String,
}
#[derive(Deserialize)]
pub struct Tier{pub label:String,pub level:usize,pub summary:String}
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
pub struct Asset{
    pub id:String,pub filename:String,pub url:String,pub bytes:u64,pub min_level:usize,
}
#[derive(Serialize,Deserialize,Clone)]
pub struct Receipt {
    pub bytes:u64,pub sha256:String,pub saved:DateTime<Utc>,pub parts:usize,
    pub url:String,
}

impl Asset{
    /// Publisher release digests, from the Kiwix .meta4 files and Tinfoil Kit v1.0.0 assets.
    pub fn pin(&self)->Option<(u64,&'static str)>{
        Some(match self.filename.as_str(){
            "TinfoilKit.tar.gz"=>(12_213_157,"e715cab2a2e656e105b47558ddf2bbc8c0a90ecac1734298b340c5bd9d543885"),
            "wikipedia_en_medicine_mini_2026-10.zim"=>(174_350_854,"c66f27274775870cec7e0c230c7e7626d367633b1f26c4a74499c249ddac0822"),
            "security.stackexchange.com_en_all_2026-10.zim"=>(439_776_865,"71746ebfe884cbd9a50be1d591ab7987403aa287a1a693c5deafa129e7f6962d"),
            "wikipedia_en_top_nopic_2026-09.zim"=>(2_745_850_723,"8369b95b6b2179051b56ebed0d43fd3646020d03367eb03d7fc34d84090c501b"),
            "ifixit_en_all_2025-12.zim"=>(3_570_695_757,"9bb5f3408707fd0300c6ef47a425c3217187f144cd9154a928183816aa72eead"),
            "unix.stackexchange.com_en_all_2026-10.zim"=>(1_316_253_305,"793f0fbaf64e9eb8d2fd59fec80f62cf94acb22ca94c87eb25ae145dd589e551"),
            "wikipedia_en_all_nopic_2026-06.zim"=>(52_690_706_555,"441a56d9e05b2d98f8ae9acb7986a513ed47904d73852c92dc6b7d50baa122e5"),
            _=>return None
        })
    }
    pub fn expected(&self)->u64{self.pin().map_or(self.bytes,|v|v.0)}
    pub fn name(&self)->String{
        match self.id.as_str(){
            "kiwix-wikimed"=>"WikiMed · English",
            "kiwix-security-se"=>"Security Stack Exchange",
            "kiwix-wiki-top"=>"Top Wikipedia articles",
            "kiwix-ifixit"=>"iFixit guides",
            "kiwix-unix-se"=>"Unix & Linux Stack Exchange",
            "kiwix-wiki-all"=>"Wikipedia · English",
            "cl-courts"=>"US courts","cl-people"=>"Judges","cl-citations"=>"Citation map",
            "cl-clusters"=>"Opinion groups","cl-opinions"=>"Opinions",
            "tinfoilkit-v1"=>"Tinfoil Kit 1.0.0",
            "devdocs-javascript"=>"JavaScript","devdocs-typescript"=>"TypeScript","devdocs-go"=>"Go",
            "devdocs-node"=>"Node.js","devdocs-sqlite"=>"SQLite","devdocs-cpp"=>"C++",
            "devdocs-postgresql~17"=>"PostgreSQL 17","devdocs-python~3.13"=>"Python 3.13",
            "devdocs-http"=>"HTTP","devdocs-css"=>"CSS","devdocs-html"=>"HTML","devdocs-jq"=>"jq",
            _=>{
                let item=self.filename.trim_end_matches(".json");
                let mut chars=item.chars();
                return chars.next().map_or_else(String::new,|c|format!("{}{}",c.to_uppercase(),chars.as_str()));
            }
        }.into()
    }
    pub fn path(&self,root:&Path)->PathBuf{root.join(&self.id).join(&self.filename)}
    pub fn text(&self,root:&Path)->PathBuf{root.join(&self.id).join("Search")}
    fn part(&self,root:&Path)->PathBuf{root.join(format!(".{}.part",self.id))}
    fn validator(&self,root:&Path)->PathBuf{root.join(format!(".{}.validator",self.id))}
    pub fn zim(&self)->bool{self.filename.ends_with(".zim")}
    pub fn source(&self)->String{url::Url::parse(&self.url).ok().and_then(|u|u.host_str().map(str::to_string)).unwrap_or_default()}
}

pub struct Packs {
    pub root:PathBuf,
    pub installed:HashMap<String,Receipt>,
    pub unfinished:HashMap<String,u64>,
    pub active:Option<Transfer>,
    pub message:Option<(String,String)>,
}
pub struct Transfer{
    pub set:String,pub removing:bool,pub network:bool,pub status:String,stop:Sender<()>,
}
impl Transfer{
    pub fn stop(&self){let _=self.stop.try_send(());}
    pub fn stopping(&self)->bool{!self.stop.is_empty()||self.stop.is_closed()}
}
impl Drop for Transfer{fn drop(&mut self){self.stop();}}
pub enum Job{Remove(&'static Asset,bool),Download(Vec<&'static Asset>),Check(&'static Asset),Import(&'static Asset,PathBuf)}

fn digest(path:&Path,stop:&Receiver<()>,notify:impl Fn(u64))->Result<String>{
    let (mut source,meta)=storage::open_regular_file_no_follow(path,"Offline pack")?.context("The file is missing.")?;
    let mut sha=ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf=vec![0;1<<20];
    let mut total=0;
    let mut progress=Instant::now();
    loop{
        ensure!(stop.is_empty(),"Stopped.");
        let n=source.read(&mut buf)?;
        if n==0{break;}
        total+=n as u64;
        sha.update(&buf[..n]);
        if progress.elapsed()>Duration::from_millis(180){notify(total);progress=Instant::now();}
    }
    ensure!(meta.len()==total,"The file changed during verification.");
    Ok(hex::encode(sha.finish().as_ref()))
}

impl Packs{
    pub fn new(data:&Path)->Self{
        let mut a=Self{root:data.join("packs"),installed:HashMap::new(),unfinished:HashMap::new(),active:None,message:None};
        a.refresh();a
    }
    pub fn refresh(&mut self){
        self.installed.clear();
        self.unfinished.clear();
        for a in PACKS.iter().flat_map(|p|&p.files){
            let path=self.root.join(&a.id).join(".receipt.json");
            if let Ok(Some(bytes))=storage::read_bounded_regular_file_if_present(&path,4096,"pack receipt")
                && let Ok(r)=serde_json::from_slice::<Receipt>(&bytes)
                && r.url==a.url && fs::symlink_metadata(a.path(&self.root)).is_ok_and(|m|m.is_file()&&m.len()==r.bytes){
                self.installed.insert(a.id.clone(),r);
            }else if let Ok(meta)=fs::symlink_metadata(a.part(&self.root))&&meta.is_file(){
                self.unfinished.insert(a.id.clone(),meta.len());
            }
        }
    }
}

impl Desk{
    pub fn run_pack(&mut self,set:&str,job:Job,cx:&mut Context<Self>){
        let network=matches!(job,Job::Download(_));
        if self.packs.active.is_some()||network&&!downloads(&self.prefs){return;}
        let root=self.packs.root.clone();
        let installed=self.packs.installed.clone();
        let (stop,cancel)=smol::channel::bounded(1);
        let (say,rx)=smol::channel::unbounded();
        self.packs.message=None;
        let removing=match &job{Job::Remove(a,false)=>Some(a.text(&root)),_=>None};
        self.packs.active=Some(Transfer{removing:matches!(job,Job::Remove(..)),set:set.into(),status:"Preparing…".into(),network,stop});
        let set=set.to_owned();
        let handle=runtime().spawn(async move{
            storage::make_owner_only_dir(&root)?;
            let progress=|t:String|{let _=say.try_send(t);};
            match job{
                Job::Remove(a,partial)=>{
                    let item=if partial{a.part(&root)}else{root.join(&a.id)};
                    storage::reject_symlink_path(&item)?;
                    trash::delete(item).context("Couldn’t move this copy to the Trash.")?;
                    if partial{let _=fs::remove_file(a.validator(&root));}
                    Ok(format!("Moved {} to the Trash.",a.name()))
                }
                Job::Check(a)=>{
                    let r=installed.get(&a.id).context("Choose an installed pack.")?;
                    progress(format!("Checking {}",a.name()));
                    let sha=digest(&a.path(&root),&cancel,|n|progress(format!("Checked {} / {}",size(n),size(r.bytes))))?;
                    ensure!(r.sha256==sha&&a.pin().is_none_or(|p|p.1==sha),"This copy changed. Check the original download.");
                    Ok(format!("{} matches the saved SHA-256.",a.name()))
                }
                Job::Import(a,path)=>{
                    let (mut src,meta)=storage::open_regular_file_no_follow(&path,"Import")?.context("Choose a readable file.")?;
                    ensure!(path.file_name().is_some_and(|n|n==a.filename.as_str()),"Choose the original file named {}.",a.filename);
                    let mut file=tempfile::NamedTempFile::new_in(&root)?;
                    let mut buf=vec![0;1<<20];
                    let mut bytes=0;
                    while cancel.is_empty(){
                        let n=src.read(&mut buf)?;
                        if n==0{break;}
                        file.write_all(&buf[..n])?;
                        bytes+=n as u64;
                        if bytes%(64<<20)==0{progress(format!("Copied {} / {}",size(bytes),size(meta.len())));}
                    }
                    ensure!(cancel.is_empty(),"Stopped.");
                    let path=file.into_temp_path();
                    install(a,&root,&path,&cancel,&progress)?;
                    Ok(format!("{} is available offline.",a.name()))
                }
                Job::Download(list)=>{
                    let client=reqwest::Client::builder().https_only(true).connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(45)).build()?;
                    let total=list.len();
                    for (i,a) in list.into_iter().enumerate(){
                        if installed.contains_key(&a.id){continue;}
                        let status=|note|progress(format!("{} of {} · {} · {note}",i+1,total,a.name()));
                        let cancel=cancel.clone();
                        tokio::select!{
                            biased;
                            _=cancel.recv()=>{bail!("Paused.");}
                            result=download(a,&root,&client,&status)=>result?,
                        }
                        install(a,&root,&a.part(&root),&cancel,&status)?;
                    }
                    Ok(format!("{} saved for offline use.",count(total,"file","files")))
                }
            }
        });
        cx.spawn(async move|weak,cx|{
            while let Ok(status)=rx.recv().await{
                if weak.update(cx,|d,cx|{
                    if let Some(t)=&mut d.packs.active{t.status=status;}
                    cx.notify();
                }).is_err(){return;}
            }
            let result=handle.await;
            let _=weak.update(cx,|d,cx|{
                let paused=d.packs.active.take().is_some_and(|a|!a.stop.is_empty());
                let note=match result{
                    Ok(Ok(note))=>{
                        if let Some(path)=removing && let Some(id)=d.files.data.folders.iter().find(|f|f.path==path).map(|f|f.generation.clone()){
                            d.change_files(cx,|c|c.remove_folder(&id));
                        }
                        note
                    },
                    Ok(Err(_)) if paused&&network=>"Paused. Choose the same pack to continue.".into(),
                    Ok(Err(e)) if e.is::<reqwest::Error>()=>"Can’t reach the publisher. Try again or import the file.".into(),
                    Ok(Err(e))=>e.to_string(),
                    Err(_)=>"Couldn’t read the pack.".into(),
                };
                d.packs.refresh();
                d.packs.message=Some((set,note));
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

async fn download(a:&Asset,root:&Path,client:&reqwest::Client,progress:&impl Fn(String))->Result<()>{
    use reqwest::header::{RANGE,IF_RANGE,ETAG,LAST_MODIFIED,CONTENT_RANGE};
    let path=a.part(root);
    let hint=a.validator(root);
    storage::reject_symlink_path(&path)?;
    let saved=storage::read_bounded_regular_file_if_present(&hint,4096,"download version")?.and_then(|b|String::from_utf8(b).ok());
    let mut offset=fs::symlink_metadata(&path).map_or(0,|m|m.len());
    let mut request=client.get(&a.url).header("Accept-Encoding","identity");
    if let Some(saved)=saved.filter(|s|!s.is_empty())&& offset>0{
        request=request.header(RANGE,format!("bytes={offset}-")).header(IF_RANGE,saved);
    }
    progress("Connecting…".into());
    let transfer=crate::traffic::PACKS.begin();
    let mut response=request.send().await?;
    if response.status().as_u16()==416{
        response=client.get(&a.url).header("Accept-Encoding","identity").send().await?;
    }
    let mut file=match response.status().as_u16(){
        206=>{
            let range=response.headers().get(CONTENT_RANGE).and_then(|v|v.to_str().ok()).unwrap_or("");
            ensure!(range.starts_with(&format!("bytes {offset}-")),"The file changed. Restart this download.");
            tokio::fs::OpenOptions::new().append(true).open(&path).await?
        }
        200=>{
            offset=0;
            let tag=response.headers().get(ETAG).filter(|s|!s.as_bytes().starts_with(b"W/")).or_else(||response.headers().get(LAST_MODIFIED));
            let f=tokio::fs::File::create(&path).await?;
            storage::set_owner_only_file_permissions(&path)?;
            storage::write_owner_only_atomically(&hint,tag.map_or(&[][..],|v|v.as_bytes()))?;
            f
        }
        status=>bail!("The publisher returned HTTP {status}. Try again or import {}.",a.filename)
    };
    let total=response.content_length().map(|len|len.saturating_add(offset));
    let mut tick=Instant::now();
    while let Some(bytes)=response.chunk().await?{
        transfer.received(bytes.len());
        file.write_all(&bytes).await?;
        offset+=bytes.len() as u64;
        if tick.elapsed()>Duration::from_millis(160){
            progress(format!("{} / {}",size(offset),size(total.unwrap_or(a.expected()))));
            tick=Instant::now();
        }
    }
    file.flush().await?;
    file.sync_all().await?;
    ensure!(offset>0&&total.is_none_or(|len|len==offset),"Download incomplete. Choose this pack to resume.");
    Ok(())
}
fn install(a:&Asset,root:&Path,source:&Path,stop:&Receiver<()>,notify:&impl Fn(String))->Result<()>{
    let stage=tempfile::Builder::new().prefix(".install-").tempdir_in(root)?;
    let bytes=fs::metadata(source)?.len();
    notify("Calculating SHA-256…".into());
    let sha256=digest(source,stop,|n|notify(format!("Checking {} / {}",size(n),size(bytes))))?;
    if let Some((len,pin))=a.pin(){
        ensure!(len==bytes&&pin==sha256,"The file doesn’t match the published SHA-256. It wasn’t installed.");
    }
    let parts=prepare(a,source,stage.path(),stop,notify)?;
    ensure!(stop.is_empty(),"Stopped.");
    let receipt=Receipt{bytes,sha256,saved:Utc::now(),parts,url:a.url.clone()};
    storage::write_owner_only_atomically(&stage.path().join(".receipt.json"),&serde_json::to_vec(&receipt)?)?;
    let dest=root.join(&a.id);
    ensure!(!dest.exists(),"Move the previous copy out of Offline Packs before replacing it.");
    fs::rename(source,stage.path().join(&a.filename))?;
    if let Err(e)=fs::rename(stage.path(),&dest){
        let _=fs::rename(stage.path().join(&a.filename),source);
        return Err(e.into());
    }
    let _=fs::remove_file(a.validator(root));
    Ok(())
}

fn prepare(a:&Asset,source:&Path,stage:&Path,stop:&Receiver<()>,notify:&impl Fn(String))->Result<usize>{
    let file=File::open(source)?;
    if a.zim(){zim::Zim::new(source).context("Can’t read this ZIM archive.")?;return Ok(0);}
    let output=stage.join("Search");
    storage::make_owner_only_dir(&output)?;
    let mut parts=0;
    let mut pending=String::new();
    let mut save=|text:&mut String|->Result<()>{
        while !text.is_empty(){
            parts+=1;
            let end=if text.len()<=1<<20{text.len()}else{
                let prefix=&text[..text.floor_char_boundary(1<<20)];
                prefix.rfind('\n').filter(|i|*i>0).unwrap_or(prefix.len())
            };
            storage::write_owner_only_atomically(&output.join(format!("{}-{parts:04}.txt",a.id)),&text.as_bytes()[..end])?;
            text.drain(..end);
        }
        Ok(())
    };
    notify("Preparing offline text…".into());
    if a.filename.ends_with(".json"){
        let documents:BTreeMap<String,String>=serde_json::from_reader(std::io::BufReader::new(file)).context("This DevDocs archive couldn’t be read.")?;
        let total=number(documents.len());
        for (n,(name,html)) in documents.into_iter().enumerate(){
            ensure!(stop.is_empty(),"Stopped.");
            if n%60==0{notify(format!("Preparing {} / {total} articles",number(n+1)));}
            if let Ok(article)=websites::extract(&html,&name,None){
                pending.push_str(&format!("\n# {} / {name}\n\n{}\n",a.name(),article.text));
                if pending.len()>=300<<10{save(&mut pending)?;}
            }
        }
    }else if a.filename.ends_with(".bz2"){
        let mut rows=table(file);
        let names=rows.headers().context("The CSV header couldn’t be read.")?.clone();
        if a.bytes>50<<20{return Ok(0);}
        for item in rows.records(){
            ensure!(stop.is_empty(),"Stopped.");
            let r=item.context("An entry in this table couldn’t be read.")?;
            pending.push_str(&record(&names,&r));
            pending.push_str("\n\n");
            if pending.len()>=300<<10{save(&mut pending)?;}
        }
    }else{
        let mut tar=tar::Archive::new(flate2::read::GzDecoder::new(file));
        for entry in tar.entries()?{
            ensure!(stop.is_empty(),"Stopped.");
            let mut file=entry?;
            let name=file.path()?.to_path_buf();
            if !file.header().entry_type().is_file()||file.size()>2<<20||!matches!(name.extension().and_then(|s|s.to_str()),Some("md"|"txt"|"html"))
                ||!cloak_core::rag::is_allowed_rag_file(&name){continue;}
            let mut text=String::new();
            if file.read_to_string(&mut text).is_ok(){
                if name.extension().is_some_and(|s|s=="html"){text=websites::extract(&text,"Tinfoil Kit",None).map(|p|p.text.to_string()).unwrap_or_default();}
                pending.push_str(&format!("\n# {}\n\n{text}\n",name.display()));
                if pending.len()>=300<<10{save(&mut pending)?;}
            }
        }
    }
    save(&mut pending)?;
    ensure!(parts>0||a.id=="tinfoilkit-v1","No readable entries found. Check the file and try again.");
    Ok(parts)
}

fn table(file:File)->csv::Reader<bzip2::read::BzDecoder<File>>{
    csv::ReaderBuilder::new().flexible(true).from_reader(bzip2::read::BzDecoder::new(file))
}
fn record(header:&csv::StringRecord,row:&csv::StringRecord)->String{
    header.iter().zip(row).filter(|(_,value)|!value.is_empty()).map(|(key,value)|format!("{key} · {value}")).collect::<Vec<_>>().join("\n")
}

pub struct Article{pub title:String,pub text:Arc<str>}

pub fn read(path:PathBuf,query:String,stop:Receiver<()>)->Result<Vec<Article>>{
    let mut list=Vec::new();
    let (file,_)=storage::open_regular_file_no_follow(&path,"Pack")?.context("Reopen the pack folder.")?;
    let q=query.trim().to_lowercase();
    if path.extension().is_some_and(|ext|ext=="zim"){
        let z=zim::Zim::new(&path)?;
        let mut seen=std::collections::HashSet::new();
        let index=z.article_list_by_title()?.context("This archive has no title index.")?;
        for i in 0..index.len()?{
            if !stop.is_empty()||list.len()==20{break;}
            let Some(id)=index.get(i)? else{continue;};
            let entry=z.get_by_url_index(id)?;
            let title=if entry.title.is_empty(){entry.url.clone()}else{entry.title.clone()};
            if !title.to_lowercase().contains(&q){continue;}
            let entry=z.resolve(entry)?;
            if !seen.insert(entry.url.clone()){continue;}
            let Some(blob)=z.entry_content(&entry)? else{continue;};
            if blob.len()?>4<<20{continue;}
            let bytes=blob.to_vec()?;
            if let Ok(html)=std::str::from_utf8(&bytes) && let Ok(article)=websites::extract(html,&title,None){
                list.push(Article{title,text:article.text});
            }
        }
    }else{
        let mut csv=table(file);
        let names=csv.headers()?.clone();
        for (i,result) in csv.records().enumerate(){
            if !stop.is_empty()||list.len()==20{break;}
            let r=result?;
            if !r.iter().any(|value|value.to_lowercase().contains(&q)){continue;}
            let title=["name","full_name","case_name","name_last","id"].into_iter().find_map(|key|names.iter().position(|s|s==key).and_then(|ix|r.get(ix))).map(str::to_string).unwrap_or_else(||format!("Row {}",number(i+1)));
            list.push(Article{title,text:record(&names,&r).into()});
        }
    }
    Ok(list)
}
