//! Read only selected local exports. Native SQLite inventory is aggregate
//! only, using an immutable read-only connection to avoid sidecar writes.
use super::*;
use cloak_core::storage;
use rusqlite::{Connection,OpenFlags};
use serde_json::Value;

pub(super) struct Issue{
    pub(super) source:String,
    pub(super) detail:&'static str,
}
#[derive(Default)]
pub(super) struct Inventory{
    pub(super) rows:Vec<Arc<Conversation>>,
    pub(super) files:usize,
    pub(super) bytes:u64,
    pub(super) messages:usize,
    pub(super) drafts:usize,
    pub(super) links:usize,
    pub(super) attachments:usize,
    pub(super) duplicates:usize,
    pub(super) locked_mac:usize,
    pub(super) database:Option<Database>,
    pub(super) issues:Vec<Issue>,
    pub(super) kinds:std::collections::BTreeSet<Format>,
    saving:[bool;2],
}

pub(super) struct Database{
    pub(super) chats:usize,
    pub(super) messages:usize,
    pub(super) links:usize,
    saving:bool,
}

fn database(path:&Path)->anyhow::Result<Database>{
    let mut url=url::Url::from_file_path(path).map_err(|_|anyhow::anyhow!("Invalid location"))?;
    url.set_query(Some("immutable=1&mode=ro"));
    let flags=OpenFlags::SQLITE_OPEN_READ_ONLY|OpenFlags::SQLITE_OPEN_URI|OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db=Connection::open_with_flags(url.as_str(),flags)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY; PRAGMA query_only=ON")?;
    db.query_row("SELECT count(*),count(continued_from),
        (SELECT count(*) FROM chat_messages),EXISTS(SELECT 1 FROM chat_saving)
        FROM chats",[],|row|Ok(Database{
            chats:row.get(0)?,links:row.get(1)?,messages:row.get(2)?,saving:row.get(3)?,
        })).map_err(Into::into)
}

fn named_export(name:&str)->bool{
    if matches!(name,"train.jsonl"|"valid.jsonl"){return true;}
    let Some(stem)=name.strip_suffix(".json")else{return false};
    Uuid::parse_str(stem).is_ok()||matches!(stem,"chats"|"conversations"|"chat-history"|"saved-chats"|"chat"|"conversation"|"trace")
        ||["chat-","conversation-","cloak-chat","cloak-trace"].iter().any(|p|stem.starts_with(p))
}

fn list(folder:&Path,top:bool,files:&mut Vec<PathBuf>,out:&mut Inventory,stop:&AtomicBool){
    let Ok(entries)=std::fs::read_dir(folder)else{out.issue("Folder",0,"Couldn’t read this directory");return};
    for item in entries{
        if stop.load(Ordering::Relaxed){return;}
        let Ok(entry)=item else{out.issue("Folder",0,"Couldn’t read a file entry");continue};
        let name=entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with('.')||name.contains(".env"){continue;}
        let kind=entry.file_type().ok();
        if top&&matches!(name.as_str(),"conversations"|"traces")&&kind.is_some_and(|ty|ty.is_dir()){
            list(&entry.path(),false,files,out,stop);
        }else if name.ends_with(".conversation")||name=="chat-history.sqlite3"||named_export(&name){
            if kind.is_some_and(|ty|ty.is_file()){files.push(entry.path());}
            else{out.issue(&name,0,"Choose a regular file instead of a link or directory");}
        }
    }
}

impl Inventory{
    fn issue(&mut self,file:&str,n:usize,detail:&'static str){
        let mut source=middle(file,52);
        if n>0{source.push_str(&format!(" · Item {}",number(n)));}
        self.issues.push(Issue{source,detail});
    }
    pub(super) fn preference(&self)->&'static str{
        let incomplete=self.locked_mac>0||self.rows.iter().any(|c|c.legacy.as_ref().unwrap().saving.is_none());
        match self.saving{
            [false,true]if incomplete=>"On where reported",
            [true,false]if incomplete=>"Off where reported",
            [false,true]=>"On",[true,false]=>"Off",[true,true]=>"Mixed",_=>"Unknown",
        }
    }
    fn entry(&mut self,name:&str,i:usize,item:Result<Conversation,&'static str>){
        match item{
            Ok(chat)=>{
                if let Some(flag)=chat.legacy.as_ref().and_then(|r|r.saving){self.saving[flag as usize]=true;}
                self.rows.push(Arc::new(chat));
            }
            Err(why)=>self.issue(name,i,why),
        }
    }
    fn read(&mut self,path:&Path,stop:&AtomicBool){
        let name=path.file_name().and_then(|v|v.to_str()).unwrap_or("Export");
        let lower=name.to_ascii_lowercase();
        if lower.starts_with('.')||lower.contains(".env")||cloak_core::is_refused_secret_file(path){
            self.issue("Selection",0,"Choose a visible Cloak export");return;
        }
        let Some(meta)=std::fs::symlink_metadata(path).ok().filter(|m|m.is_file())else{
            self.issue(name,0,"File unavailable");return;
        };
        self.files+=1;self.bytes=self.bytes.saturating_add(meta.len());
        if lower=="chat-history.sqlite3"{
            for suffix in ["-wal","-journal"]{
                let mut sidecar=path.as_os_str().to_owned();sidecar.push(suffix);
                if std::fs::symlink_metadata(sidecar).is_ok_and(|m|m.len()>0){
                    self.issue(name,0,"History has pending updates. Close the old app before checking this copy.");return;
                }
            }
            match database(path){
                Ok(d)=>{
                    self.saving[d.saving as usize]=true;
                    if let Some(db)=&mut self.database{db.chats+=d.chats;db.messages+=d.messages;db.links+=d.links;}
                    else{self.database=Some(d);}
                }
                Err(_)=>self.issue(name,0,"Unrecognized or unreadable chat database"),
            }
            return;
        }
        let mac=lower.ends_with(".conversation");
        if mac{
            // The normal store is encrypted. A decoded JSON copy can use
            // the original extension. Never try to open an encryption key.
            use std::io::Read;
            let mut header=[0u8;128];
            let Ok(Some((mut f,_)))=storage::open_regular_file_no_follow(path,"chat")else{
                self.issue(name,0,"Couldn’t inspect this conversation");return;
            };
            let n=f.read(&mut header).unwrap_or_default();
            if n==0{self.issue(name,0,"Empty or unreadable conversation");return;}
            let bytes=header[..n].strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(&header[..n]);
            if bytes.iter().find(|c|!c.is_ascii_whitespace())!=Some(&b'{'){
                self.locked_mac+=1;return;
            }
        }
        let lines=lower.ends_with(".jsonl");
        if !mac&&!lines&&!lower.ends_with(".json"){self.issue(name,0,"Choose a conversation, chat database, JSON or JSONL export");return;}
        let Ok(bytes)=crate::library::source_file(path,128<<20,&["json","jsonl","conversation"])else{
            self.issue(name,0,"Choose a readable export up to 128 MiB");return;
        };
        let raw=bytes.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(&bytes);
        if lines{
            for(i,row)in raw.split(|ch|*ch==b'\n').enumerate(){
                if stop.load(Ordering::Relaxed){return;}
                if row.iter().all(u8::is_ascii_whitespace){continue;}
                let decoded=serde_json::from_slice::<Value>(row).map_err(|_|"Invalid JSON line").and_then(|v|decode::recipe(&v));
                self.entry(name,i+1,decoded);
            }
            return;
        }
        let Ok(data)=serde_json::from_slice::<Value>(raw)else{
            if mac&&std::str::from_utf8(raw).is_err(){self.locked_mac+=1;}
            else{self.issue(name,0,"Incomplete or invalid JSON");}
            return;
        };
        let saving=data["saving"].as_bool();
        if let Some(s)=saving{self.saving[s as usize]=true;}
        if let Some(rows)=data.as_array().or_else(||data["chats"].as_array()).or_else(||data["conversations"].as_array()){
            if rows.first().is_some_and(|r|r["role"]=="meta"&&r["source"]=="cloak"){
                let stem=path.file_stem().and_then(|v|v.to_str()).unwrap_or_default();
                self.entry(name,0,decode::trace(rows,stem));
            }else{
                for (i,v) in rows.iter().enumerate(){
                    if stop.load(Ordering::Relaxed){return;}
                    self.entry(name,i+1,decode::chat(v,saving));
                }
            }
        }else{
            let item=decode::chat(&data,saving);
            self.entry(name,0,item);
        }
    }
}

pub(super) fn scan(path:&Path,stop:&AtomicBool)->Result<Inventory,String>{
    storage::reject_symlink_path(path).map_err(|_|"Choose the original folder or file instead of a link.")?;
    let mut out=Inventory::default();
    let mut files=Vec::new();
    if path.is_dir(){list(path,true,&mut files,&mut out,stop);}else{files.push(path.to_owned());}
    files.sort_unstable();
    for path in files{
        if stop.load(Ordering::Relaxed){return Err("Scan cancelled.".into());}
        out.read(&path,stop);
    }
    let before=out.rows.len();
    let mut seen=HashSet::new();
    out.rows.retain(|c|seen.insert(c.id.clone()));
    out.duplicates=before-out.rows.len();
    out.rows.sort_unstable_by(|a,b|b.updated.cmp(&a.updated).then_with(||a.id.cmp(&b.id)));
    for c in &out.rows{
        let meta=c.legacy.as_ref().unwrap();
        out.messages+=meta.messages();
        out.drafts+=usize::from(!c.draft.trim().is_empty()||!meta.draft_files.is_empty());
        out.links+=usize::from(meta.continued.is_some());
        out.attachments+=meta.files();
        out.kinds.insert(meta.format);
    }
    Ok(out)
}
