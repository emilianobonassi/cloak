//! Own the packaged companion for one foreground window. Only the typed device
//! and inbox operations below are offered. The owner can stop it at any time.
use super::*;
use base64::{Engine as _,engine::general_purpose::STANDARD};
use chrono::{DateTime,Utc};
use rand::RngCore as _;
use serde::{Deserialize,de::DeserializeOwned};
use serde_json::{Value,json};
use sha2::{Digest,Sha256};
use std::{path::PathBuf,process::Stdio,time::Duration};
use tokio::{
    io::{AsyncBufReadExt,AsyncReadExt,AsyncWriteExt,BufReader},
    process::{ChildStdin,ChildStdout,Command},
    sync::{OwnedMutexGuard,mpsc},
};
use zeroize::Zeroizing;

type Result<T>=std::result::Result<T,&'static str>;

const STORE:&str="mobile/pairing.sealed";
const MISSING:&str="The phone service is missing or could not be verified. Install the complete desktop app.";
const STORAGE:&str="Couldn’t open the saved device records. Check local storage.";
const STOPPED:&str="The phone service stopped. Check your settings before opening it again.";

pub(super) struct Installation {
    pub saved:bool,
    pub bundled:bool,
}

pub(super) fn inspect(root:&Path)->Installation{
    Installation{saved:root.join(STORE).is_file(),bundled:helper().is_ok()}
}

fn helper()->Result<PathBuf>{
    crate::remote_models::helper("handoff/cloak-handoff").map_err(|_|MISSING)
}

#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
pub(super) struct Device {
    id:String,
    pub name:String,
    device_kind:String,
}
impl Device{
    pub fn label(&self)->String{
        let kind=if self.device_kind=="desktop"{"Desktop"}else{"Phone"};
        // The pairing identifier is internal. Use a separate short display suffix.
        format!("{kind} · {}",hex::encode(&Sha256::digest(self.id.as_bytes())[..4]))
    }
    pub fn removal(&self)->Action{Action::Remove(self.id.clone())}
}

#[derive(Deserialize)]
struct Message{role:String,text:String}
#[derive(Deserialize)]
pub(super) struct Transfer{
    pub id:Uuid,
    title:String,
    messages:Vec<Message>,
}
impl Transfer {
    pub fn title(&self)->&str{
        if self.title.trim().is_empty(){"Conversation from phone"}else{&self.title}
    }
    pub fn label(&self)->String{count(self.messages.len(),"message","messages")}
    pub fn text(&self)->String{
        let mut text=String::new();
        for message in &self.messages{
            if !text.is_empty(){text.push_str("\n\n");}
            text.push_str(if message.role=="assistant"{"Assistant\n"}else{"User\n"});
            text.push_str(&message.text);
        }
        text
    }
}
#[derive(Deserialize)]
pub(super) struct Snapshot{
    #[serde(default)]
    pub devices:Vec<Device>,
    #[serde(default)]
    pub inbox:Vec<Transfer>,
    pub outbox:usize,
    pub pending:Option<String>,
    #[serde(rename="requestID")]
    pub request:Option<String>,
    #[serde(default)]
    pub inviting:bool,
}
impl Snapshot {
    pub fn pending(&self)->Option<(&str,&str)>{
        Some((self.pending.as_deref()?,self.request.as_deref()?))
    }
    pub fn transfer(&self,id:Uuid)->Option<&Transfer>{self.inbox.iter().find(|t|t.id==id)}
    pub fn device(&self,id:&str)->Option<&Device>{self.devices.iter().find(|d|d.id==id)}
}

#[derive(Clone)]
pub(super) enum Action{
    Refresh,Invite,Cancel,Approve(String),Remove(String),Acknowledge(Uuid),
}

impl Action {
    pub fn available(&self,state:&Snapshot)->bool{
        match self{
            Self::Refresh=>true,
            Self::Invite=>!state.inviting&&state.pending.is_none()&&state.devices.len()<8,
            Self::Cancel=>state.inviting||state.pending.is_some(),
            Self::Approve(id)=>state.pending().is_some_and(|(_,request)|request==id),
            Self::Remove(id)=>state.device(id).is_some(),
            Self::Acknowledge(id)=>state.transfer(*id).is_some(),
        }
    }

    fn request(&self)->Value{
        match self{
            Self::Refresh=>json!({"command":"status"}),
            Self::Invite=>json!({"command":"invite"}),
            Self::Cancel=>json!({"command":"revoke","id":"pending"}),
            Self::Approve(id)=>json!({"command":"approve","id":id}),
            Self::Remove(id)=>json!({"command":"revoke","id":id}),
            Self::Acknowledge(id)=>json!({"command":"ack","id":id}),
        }
    }
}

pub(super) struct Code{
    pub qr:Arc<qrcode::QrCode>,
    pub until:DateTime<Utc>,
}
pub(super) struct Update {
    pub status:Snapshot,
    pub fingerprint:String,
    pub invitation:Option<Code>,
    pub complete:bool,
    pub note:Option<&'static str>,
}
pub(super) struct Client{
    commands:mpsc::Sender<Action>,
    abort:tokio::task::AbortHandle,
}
impl Drop for Client{fn drop(&mut self){self.abort.abort();}}
impl Client{
    pub fn open(root:PathBuf,library:Archive,lease:Lease,config:Config)->Result<(Self,smol::channel::Receiver<Result<Update>>)>{
        let permit=lease.try_lock_owned().map_err(|_|"Another window is using the phone service. Stop it there first.")?;
        let (commands,queue)=mpsc::channel(1);
        let (events,inbox)=smol::channel::bounded(3);
        let worker=crate::inference::runtime().spawn(async move{
            if let Err(reason)=serve(permit,root,library,config,queue,&events).await{
                let _=events.send(Err(reason)).await;
            }
        });
        Ok((Self{commands,abort:worker.abort_handle()},inbox))
    }
    pub fn send(&self,action:Action)->bool{self.commands.try_send(action).is_ok()}
}

struct Pipe{
    input:ChildStdin,
    output:BufReader<ChildStdout>,
}
#[derive(Deserialize)]
struct Empty{}
#[derive(Deserialize)]
struct Failure{error:Option<serde::de::IgnoredAny>}

impl Pipe {
    async fn request<T:DeserializeOwned>(&mut self,input:&str)->Result<Option<T>>{
        let mut line=Zeroizing::new(Vec::new());
        let exchange=async{
            self.input.write_all(input.as_bytes()).await?;
            self.input.write_all(b"\n").await?;
            self.input.flush().await?;
            (&mut self.output).take(24<<20).read_until(b'\n',&mut line).await
        };
        tokio::time::timeout(Duration::from_secs(12),exchange).await.map_err(|_|STOPPED)?.map_err(|_|STOPPED)?;
        if line.last()!=Some(&b'\n'){return Err(STOPPED);}
        if serde_json::from_slice::<Failure>(&line).map_err(|_|STOPPED)?.error.is_some(){return Ok(None);}
        serde_json::from_slice(&line).map(Some).map_err(|_|STOPPED)
    }

    async fn status(&mut self)->Result<Snapshot>{
        self.request(r#"{"command":"status"}"#).await?.ok_or(STORAGE)
    }

    async fn invite(&mut self,config:&Config,fingerprint:&str)->Result<Option<Code>>{
        #[derive(Deserialize)]
        #[serde(rename_all="camelCase")]
        struct Invite{url:String,expires_at:DateTime<Utc>,spki_pin:String}
        let mut request=Action::Invite.request();
        if config.mode!=Mode::Tailscale{return Ok(None);}
        request["server"]=json!(&config.origin);
        request["fingerprint"]=json!(fingerprint);
        let Some(invite)=self.request::<Invite>(&request.to_string()).await?else{return Ok(None);};
        let url=Zeroizing::new(invite.url);
        if invite.spki_pin.is_empty()||invite.expires_at<=Utc::now(){return Err(STOPPED);}
        let qr=Arc::new(qrcode::QrCode::new(url.as_bytes()).map_err(|_|"Couldn’t display this code. Try a shorter device name.")?);
        Ok(Some(Code{qr,until:invite.expires_at}))
    }

    // Finish unsupported calls without passing prompts, screen, model, app or
    // wallet requests to any desktop service.
    async fn unavailable(&mut self)->Result<()>{
        #[derive(Deserialize)]
        struct Ticket{ticket:String}
        #[derive(Deserialize)]
        struct Delivery{request:Option<Ticket>}
        for (name,field) in [("companion","companionResponse"),("screens","response")]{
            for _ in 0..32{
                let cmd=json!({"command":format!("{name}-next")});
                let Some(response)=self.request::<Delivery>(&cmd.to_string()).await?else{return Err(STOPPED);};
                let Some(request)=response.request else{break;};
                let reply=json!({"command":format!("{name}-reply"),"id":request.ticket,(field):{"code":503}});
                self.request::<Empty>(&reply.to_string()).await?.ok_or(STOPPED)?;
            }
        }
        Ok(())
    }
}


// The library serializes creation alongside the desk’s other encrypted writes.
// Never replace a missing key when the helper has existing records.
async fn open_request(archive:&Archive,root:&Path,create:bool)->Result<(Zeroizing<String>,String)>{
    let folder=root.join("mobile");
    archive.run(move|library|{
        let mut prepare=||->anyhow::Result<_>{
            for item in ["pairing.sealed","pairing.sealed.tls.key","pairing.sealed.tls.crt"]{
                cloak_core::storage::reject_symlink_path(&folder.join(item))?;
            }
            let ids=library.ids("mobile")?;
            let saved=ids.iter().any(|id|id=="pairing");
            if !create&&!saved{anyhow::bail!("No saved records");}
            let key=if ids.iter().any(|id|id=="key"){
                Zeroizing::new(library.read::<Vec<u8>>("mobile","key")?)
            }else if create&&!saved{
                let mut key=Zeroizing::new(vec![0u8;32]);
                rand::rngs::OsRng.try_fill_bytes(&mut key).map_err(|_|anyhow::anyhow!("Randomness unavailable"))?;
                library.write("mobile","key",&*key)?;
                key
            }else{anyhow::bail!("Missing pairing key")};
            if key.len()!=32{anyhow::bail!("Unreadable pairing key");}
            let mut public=Sha256::new();
            public.update(b"cloak-companion-public-fp-v1:");
            public.update(key.as_slice());
            let mut request=Zeroizing::new(String::from(r#"{"command":"open","key":""#));
            STANDARD.encode_string(key.as_slice(),&mut request);
            request.push_str("\"}");
            Ok((request,hex::encode(&public.finalize()[..8])))
        };
        prepare().map_err(|_|STORAGE)
    }).recv().await.map_err(|_|STORAGE)?
}

async fn serve(
    _permit:OwnedMutexGuard<()>,root:PathBuf,archive:Archive,config:Config,
    mut commands:mpsc::Receiver<Action>,events:&smol::channel::Sender<Result<Update>>,
)->Result<()>{
    let executable=tokio::task::spawn_blocking(helper).await.map_err(|_|MISSING)??;
    let (open,fingerprint)=open_request(&archive,&root,config.mode==Mode::Tailscale).await?;
    let mut command=Command::new(executable);
    command.current_dir(root.join("mobile")).env_clear().arg(root.join(STORE)).arg(&config.name)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    match config.mode{
        Mode::Tailscale=>{
            command.env("CLOAK_HANDOFF_TAILSCALE_ONLY","1")
                .env("CLOAK_HANDOFF_TAILSCALE_ORIGIN",&config.origin);
        }
        Mode::Saved=>{command.env("CLOAK_HANDOFF_BIND","none");}
    }
    let mut child=command.spawn().map_err(|_|MISSING)?;
    let mut wake=child.stderr.take().ok_or(STOPPED)?;
    let mut pipe=Pipe{
        input:child.stdin.take().ok_or(STOPPED)?,
        output:BufReader::new(child.stdout.take().ok_or(STOPPED)?),
    };
    let opened=pipe.request::<Empty>(&open).await?;
    drop(open);
    opened.ok_or("Couldn’t open the phone service. Check the saved records and close other copies of Cloak.")?;

    let mut action=Some(Action::Refresh);
    let mut wakeup=[0u8;64];
    loop{
        let complete=action.is_some();
        let mut note=None;
        let mut invitation=None;
        if let Some(op)=action.take()&& !matches!(op,Action::Refresh){
            let stale="The device list changed. Review the latest details.";
            if !op.available(&pipe.status().await?){note=Some(stale);}
            else if matches!(op,Action::Invite){
                invitation=pipe.invite(&config,&fingerprint).await?;
                if invitation.is_none(){note=Some("Couldn’t create the invitation. Check the Tailscale address.");}
            }else if pipe.request::<Empty>(&op.request().to_string()).await?.is_none(){
                note=Some("Couldn’t confirm the change. Review the current devices.");
            }else{
                note=Some(match op{
                    Action::Approve(_)=>"Device paired.",
                    Action::Cancel=>"Invitation closed.",
                    Action::Remove(_)=>"Pairing removed from this desk.",
                    Action::Acknowledge(_)=>"Conversation removed from the device inbox.",
                    _=>unreachable!(),
                });
            }
        }
        let status=pipe.status().await?;
        let period=if status.inviting||status.pending.is_some(){1}else if status.inbox.is_empty(){8}else{20};
        if events.send(Ok(Update{status,fingerprint:fingerprint.clone(),invitation,complete,note})).await.is_err(){
            return Ok(());
        }
        let next=tokio::time::sleep(Duration::from_secs(period));
        tokio::pin!(next);
        loop{
            tokio::select!{
                command=commands.recv()=>{
                    let Some(op)=command else{return Ok(());};
                    action=Some(op);
                    break;
                }
                _=child.wait()=>return Err(STOPPED),
                result=wake.read(&mut wakeup)=>{
                    if result.map_err(|_|STOPPED)?==0{return Err(STOPPED);}
                    pipe.unavailable().await?;
                }
                _=&mut next,if config.mode==Mode::Tailscale=>break,
            }
        }
    }
}

