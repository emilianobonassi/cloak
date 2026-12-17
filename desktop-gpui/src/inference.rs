use anyhow::{Context as _, Result, bail};
use cloak_core::{
    memory_governor::{HeavyModelKind, MemoryGovernor},
    models::{self, InstalledModelStatus},
};
use serde::{Deserialize, Serialize};
use smol::channel::{Receiver, Sender, unbounded};
use std::{path::{Path, PathBuf}, sync::{Arc, OnceLock}, time::{Duration, Instant}};
#[cfg(target_os="macos")]
use std::process::Stdio;
use tokio::sync::watch;
#[cfg(target_os="macos")]
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, process::{Child, Command}};

pub struct Pending(pub tokio::task::AbortHandle);
impl Drop for Pending{fn drop(&mut self){self.0.abort();}}

pub fn runtime() -> &'static tokio::runtime::Runtime {
    static WORK: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    WORK.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(3)
        .thread_name("cloak-work").enable_all().build().expect("desktop work queue"))
}


pub struct Models {
    pub root:PathBuf,
    custom_folder:bool,
    pub failed:std::collections::HashSet<String>,
    adapters:std::collections::HashMap<String,PathBuf>,
    pub items:Vec<Arc<InstalledModelStatus>>,
    roots:std::collections::HashMap<String,PathBuf>,
    workers:std::collections::HashMap<String,PathBuf>,
    pub ram:Option<u64>,
    pub suggested:Vec<String>,
    pub backend:models::GpuBackend,
}

fn installed_worker(name:&str)->Option<PathBuf> {
    [crate::bin(name).ok()?,crate::resources().ok()?.join("worker").join(name),Path::new("/Applications/Cloak.app/Contents/Resources/worker").join(name)]
        .into_iter().find(|path|path.is_file())
}

impl Models {
    pub fn scan(data:&Path)->Self {
        let root=data.join("models");
        let shared=directories::BaseDirs::new().filter(|_|cfg!(target_os="macos")).map(|d| d.data_dir().join("Regents Cloak/models"));
        // The packaged Mac workers can only read the two libraries in model.entitlements.
        let custom_folder=cfg!(target_os="macos")
            && !shared.as_ref().is_some_and(|path|root.starts_with(path))
            && !crate::host::Host::default_folder().is_some_and(|path|root.starts_with(path.join("workspace-v1/models")));
        let mut roots=std::collections::HashMap::new();
        let mut adapters=std::collections::HashMap::new();
        let mut workers=std::collections::HashMap::new();
        let specs=if cfg!(target_os="macos"){models::bundled_answer_catalog()}else{models::load_curated_catalog(None)}.unwrap_or_default();
        let ram=models::detect_system_memory_gib();
        let suggested=ram.map(|r|models::recommended_for_hardware(&specs,r<<30,12858)
            .into_iter().filter(|s|s.memory_gib<=r as f64*0.75).map(|s|s.id).collect()).unwrap_or_default();
        let mut items=Vec::new();
        for spec in specs {
            let mut item=models::inspect_model_on_disk(&root,spec.clone());
            let mut location=root.clone();
            if !item.installed && let Some(shared)=&shared {
                let present=models::inspect_model_on_disk(shared,spec.clone());
                if present.installed {
                    item=present;
                    location=shared.clone();
                }
            }
            if let Some(adapter)=&spec.unfiltered_lora{
                let here=models::inspect_adapter_on_disk(&root,adapter.clone());
                let (status,source)=if !here.installed && let Some(shared)=&shared
                    && let other=models::inspect_adapter_on_disk(shared,adapter.clone()) && other.installed {
                    (other,shared)
                }else{(here,&root)};
                if status.installed {
                    adapters.insert(adapter.id.clone(),source.join(&adapter.id).join(&adapter.file.path));
                }
                item.unfiltered=Some(status);
            }
            let worker=if cfg!(target_os="macos"){
                if spec.is_gguf {
                    installed_worker("cloak-devt-llama").or_else(||if location!=root{installed_worker("cloak-rewriter-llama")}else{None})
                } else {
                    match spec.engine.as_str(){
                        "nano"=>installed_worker("cloak-devt-nano").or_else(||(location!=root).then(||installed_worker("cloak-worker-nano")).flatten()),
                        "vmlx"=>installed_worker("cloak-devt-vmlx").or_else(||(location!=root).then(||installed_worker("cloak-worker-vmlx")).flatten()),
                        _=>None,
                    }
                }
            }else if spec.is_gguf {cloak_door::llama_runtime::locate_llama_server()}else{None};
            if let Some(worker)=worker {workers.insert(spec.id.clone(),worker);}
            roots.insert(spec.id.clone(),location);
            items.push(Arc::new(item));
        }
        items.sort_by_key(|m|(!m.installed,!workers.contains_key(&m.spec.id),m.spec.manifest_name!="small-lead-gguf-grammar",m.spec.total_bytes));
        Self{root,custom_folder,items,roots,workers,ram,suggested,adapters,failed:Default::default(),backend:models::detect_gpu_backend()}
    }

    pub fn ready(&self) -> impl Iterator<Item=&Arc<InstalledModelStatus>> {
        self.items.iter().filter(|m|self.runnable(m))
    }

    pub fn folder_issue(&self,id:&str)->Option<&'static str>{
        let local=self.adapter_path(id).map_or_else(||self.location(id)==self.root,|p|p.starts_with(&self.root));
        (self.custom_folder&&local).then_some("The Mac runtime can’t read this custom folder. Open Dev T without --data-dir and import the files in Models.")
    }
    pub fn runnable(&self,m:&InstalledModelStatus)->bool{
        m.installed && self.has_engine(&m.spec.id) && self.folder_issue(&m.spec.id).is_none() && !self.failed.contains(&m.spec.id)
    }

    pub fn structured(&self,id:&str)->bool{
        cfg!(target_os="macos")&&self.workers.get(id).and_then(|p|p.file_name()).is_some_and(|n|n=="cloak-devt-llama")
    }
    pub fn has_engine(&self,id:&str)->bool {self.workers.contains_key(id)}
    pub fn location(&self,id:&str)->&Path {self.roots.get(id).unwrap_or(&self.root)}
    pub fn get(&self,id:&str)->Option<&Arc<InstalledModelStatus>> {self.items.iter().find(|m|m.spec.id==id)}

    pub fn label(&self, id:&str) -> String {
        self.get(id).map(|m|m.spec.display_name.clone()).unwrap_or_else(||if id.is_empty(){"Choose model".into()}else{id.into()})
    }

    pub fn answer_label(&self,reported:&str)->String{
        if reported.is_empty(){return "an unidentified model".into();}
        self.items.iter().find(|m|m.spec.manifest_name==reported||m.spec.id==reported)
            .map_or_else(||reported.to_owned(),|m|m.spec.display_name.clone())
    }

    pub fn adapter_path(&self,adapter_id:&str)->Option<&Path> {self.adapters.get(adapter_id).map(PathBuf::as_path)}

    pub fn choose(&self, id:&str,with_adapter:bool) -> Option<LocalModel> {
        let item = self.ready().find(|m| m.spec.id == id)?.clone();
        let adapter=if with_adapter{
            let a=item.spec.unfiltered_lora.as_ref()?;
            if self.failed.contains(&a.id)||self.folder_issue(&a.id).is_some(){return None;}
            Some(self.adapter_path(&a.id)?.to_path_buf())
        }else{None};
        Some(LocalModel { dir:models::installed_model_dir(self.location(id),&item.spec), worker:self.workers.get(id)?.clone(), item, adapter, profile:None })
    }
}

/// The executable subset of a pin. Hosts, file paths and tuning advice never enter a request.
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq)]
#[serde(rename_all="camelCase")]
pub struct ModelProfile{
    pub model:String,
    revision:String,
    pub context_tokens:u32,
    temperature:Option<f32>,
    top_p:Option<f32>,
    seed:Option<u32>,
}

impl ModelProfile{
    pub fn from_pin(spec:&models::CatalogModelSpec,p:&crate::catalog::pins::ExecutionProfile)->Result<Self,&'static str>{
        let seed=p.seed.map(u32::try_from).transpose().map_err(|_|"Use a seed between 0 and 4,294,967,294.")?;
        let profile=Self{model:spec.id.clone(),revision:spec.revision.clone(),context_tokens:p.context_length,temperature:p.temperature,top_p:p.top_p,seed};
        profile.validate(spec)?;
        Ok(profile)
    }

    fn validate(&self,spec:&models::CatalogModelSpec)->Result<(),&'static str>{
        if self.model!=spec.id||self.revision!=spec.revision{return Err("This model version changed. Review the pin before using it again.");}
        if !(2048..=spec.context_tokens).contains(&self.context_tokens){return Err("Choose a context between 2,048 and the model limit.");}
        if self.temperature.is_some_and(|v|!(0.0..=2.0).contains(&v)){return Err("Temperature must be between 0 and 2.");}
        if self.top_p.is_some_and(|v|!(0.<v&&v<=1.)){return Err("Top P must be above 0 and no more than 1.");}
        if self.seed==Some(u32::MAX){return Err("Use a seed between 0 and 4,294,967,294.");}
        Ok(())
    }
    pub fn summary(&self)->String{
        tuning_summary(self.context_tokens,self.temperature,self.top_p,self.seed.map(u64::from))
    }
}
pub fn tuning_summary(context:u32,temp:Option<f32>,top:Option<f32>,seed:Option<u64>)->String{
    let mut text=format!("{} context tokens",crate::ui::number(context as usize));
    if let Some(t)=temp{text+=&format!(" · Temperature {t}");}
    if let Some(p)=top{text+=&format!(" · Top P {p}");}
    if let Some(seed)=seed{text+=&format!(" · Seed {seed}");}
    text
}

#[derive(Clone)]
pub struct LocalModel {
    dir: PathBuf,
    worker: PathBuf,
    item: Arc<InstalledModelStatus>,
    adapter:Option<PathBuf>,
    pub profile:Option<ModelProfile>,
}

impl LocalModel {
    pub fn with_profile(mut self,profile:Option<&ModelProfile>)->Result<Self,&'static str>{
        if let Some(p)=profile{
            p.validate(&self.item.spec)?;
            if !self.item.spec.is_gguf||self.adapter.is_some()||cfg!(target_os="macos")&&self.worker_name()!="cloak-devt-llama"{
                return Err("Use the bundled GGUF engine without an adapter for custom settings.");
            }
            self.profile=Some(p.clone());
        }
        Ok(self)
    }
    pub fn context(&self)->u64{u64::from(self.profile.as_ref().map_or(self.item.spec.context_tokens,|p|p.context_tokens))}
    pub fn id(&self)->&str {&self.item.spec.id}
    pub fn revision(&self)->&str{&self.item.spec.revision}
    pub fn dir(&self)->&Path {&self.dir}
    pub fn adapter(&self)->Option<&Path>{self.adapter.as_deref()}
    pub fn adapter_id(&self)->Option<&str>{ self.adapter.as_ref().and(self.item.spec.unfiltered_lora.as_ref()).map(|a|a.id.as_str()) }
    pub fn worker_name(&self)->&str {self.worker.file_name().and_then(|n|n.to_str()).unwrap_or("Local runtime")}
    pub fn same_source(&self,other:&Self)->bool {
        self.id()==other.id() && self.dir==other.dir && self.adapter==other.adapter && self.worker==other.worker && (cfg!(target_os="macos")||self.context()==other.context())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub images: Vec<String>,
}

impl Message {
    pub fn new(role: &str, content: impl Into<String>) -> Self {
        Self { role: role.into(), content: content.into(), images: Vec::new() }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

#[derive(Deserialize)]
struct Completion {
    #[serde(default)]
    model:String,
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Usage,
}

#[derive(Deserialize)]
struct Choice { message: VisibleAnswer, finish_reason: String }

#[derive(Deserialize)]
struct VisibleAnswer { content: String }

pub struct Answer {
    pub reported:String,
    pub text: String,
    pub usage: Usage,
    pub limited: bool,
}

impl Completion {
    fn visible(self) -> Result<Answer> {
        let first = self.choices.into_iter().next().context("The model returned no answer.")?;
        let text = first.message.content.trim().to_owned();
        if text.is_empty() { bail!("The model stopped before it produced an answer."); }
        Ok(Answer { text, reported:self.model, usage: self.usage, limited: first.finish_reason == "length" })
    }
}

pub enum Progress {
    Activity(String),
    Partial(String),
    Finished(Result<Answer>),
    Operation{call_id:String,name:String,ok:bool},
    ReviewRequest(Box<crate::cloud_chat::Prepared>),
    Charged{receipt:uuid::Uuid,usage:Option<(u64,u64)>,charge:crate::cloud_chat::Charge,proof:Option<String>,model:Option<String>},
    Evidence{sources:Vec<crate::chat::Source>,review:Option<crate::project::Review>},
}

pub struct Request {
    pub schema:Option<serde_json::Value>,
    pub checks:Vec<crate::files::Citation>,
    pub model: LocalModel,
    pub agent: Option<crate::agent::Assignment>,
    pub messages: Vec<Message>,
    pub events: Sender<Progress>,
    pub stop: Receiver<()>,
}

impl Request {
    pub fn activity(&self, value: impl Into<String>) { let _ = self.events.try_send(Progress::Activity(value.into())); }
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Serialize,Deserialize)]
pub enum Retention { AfterReply, #[default] NinetySeconds, FiveMinutes, FifteenMinutes }

impl Retention {
    pub const CHOICES:[Self;4]=[Self::AfterReply,Self::NinetySeconds,Self::FiveMinutes,Self::FifteenMinutes];
    pub fn label(self)->&'static str{
        match self{Self::AfterReply=>"After each reply",Self::NinetySeconds=>"90 seconds",
            Self::FiveMinutes=>"5 minutes",Self::FifteenMinutes=>"15 minutes"}
    }
    fn duration(self)->Duration {
        Duration::from_secs(match self{Self::AfterReply=>0,Self::NinetySeconds=>90,Self::FiveMinutes=>300,Self::FifteenMinutes=>900})
    }
}

enum Job { Run(Request), Unload }

/// A snapshot of the worker itself. A memory lease alone doesn't mean it finished loading.
#[derive(Clone)]
pub struct ResidentInfo {
    pub model:LocalModel,
    pub loaded_at:Option<chrono::DateTime<chrono::Local>>,
    pub reported:Option<String>,
}

pub struct Engine {
    status:watch::Receiver<Option<ResidentInfo>>,
    queue: Sender<Job>,
    idle:watch::Sender<Duration>,
    pub memory: Arc<MemoryGovernor>,
}

impl Engine {
    pub fn new(retention:Retention,cx:&mut crate::gpui::Context<crate::Desk>) -> Self {
        let (changes,status)=watch::channel(None);
        let mut updates=status.clone();
        cx.spawn(async move |weak,cx|{
            while updates.changed().await.is_ok() {
                if weak.update(cx,|_,cx|cx.notify()).is_err(){break;}
            }
        }).detach();
        let (queue, jobs) = unbounded();
        let (idle,timeout)=watch::channel(retention.duration());
        let memory = Arc::new(MemoryGovernor::new(Some(retention.duration())));
        if let Some(ram)=models::detect_system_memory_gib(){
            memory.set_memory_budget(cloak_core::memory_governor::physical_usable_budget_bytes(ram<<30,None),0,0,0);
        }
        runtime().spawn(Self::serve(jobs, memory.clone(),changes,timeout));
        Self { queue, memory, status, idle }
    }

    pub fn resident(&self)->Option<ResidentInfo>{self.status.borrow().clone()}

    pub fn submit(&self, work: Request) { let _ = self.queue.try_send(Job::Run(work)); }

    pub fn unload(&self){let _=self.queue.try_send(Job::Unload);}

    pub fn set_retention(&self,retention:Retention) {
        self.memory.set_heavy_idle_timeout(Some(retention.duration()));
        self.idle.send_replace(retention.duration());
    }

    async fn serve(jobs:Receiver<Job>,memory:Arc<MemoryGovernor>,changes:watch::Sender<Option<ResidentInfo>>,
        mut idle:watch::Receiver<Duration>) {
        let mut resident: Option<Resident> = None;
        let kind = HeavyModelKind::LocalChat;
        loop {
            let next=if let Some(session)=&mut resident{
                // Changing the window or dropping a queued request must not reset idle time.
                let deadline=session.last_used+*idle.borrow_and_update();
                if Instant::now()>=deadline { Ok(Job::Unload) } else {
                    tokio::select!{
                        biased;
                        _=session.exit()=>Ok(Job::Unload),
                        wake=idle.changed()=>if wake.is_err(){break;}else{continue;},
                        _=tokio::time::sleep_until(deadline.into())=>Ok(Job::Unload),
                        job=jobs.recv()=>job,
                    }
                }
            }else{jobs.recv().await};
            let mut work = match next {
                Ok(Job::Unload) => {
                    if resident.take().is_some() {
                        memory.clear_heavy(Some(kind));
                        changes.send_replace(None);
                    }
                    continue;
                }
                Ok(Job::Run(work)) => work,
                Err(_) => break,
            };
            if work.stop.is_closed() || work.stop.try_recv().is_ok() { continue; }
            if !work.checks.is_empty(){
                work.activity("Checking the original passages");
                let checks=std::mem::take(&mut work.checks);
                if let Err(error)=smol::unblock(move||checks.iter().try_for_each(|item|item.check())).await{
                    let _=work.events.try_send(Progress::Finished(Err(error)));
                    continue;
                }
                if work.stop.is_closed() || work.stop.try_recv().is_ok(){continue;}
            }
            let spec = &work.model.item.spec;
            if resident.as_ref().is_some_and(|m|!m.info.model.same_source(&work.model)) {
                resident = None;
                memory.clear_heavy(Some(kind));
                changes.send_replace(None);
            }
            let lease = memory.acquire_heavy(kind, spec.id.clone(), (spec.memory_gib * 1073741824.) as u64, Instant::now());
            if lease.blocked_by_in_flight.is_some() || lease.awaiting_work_preemption || lease.lease_id==0 {
                let _=work.events.try_send(Progress::Finished(Err(anyhow::anyhow!("{} needs about {} GiB. Free some memory or choose a smaller model.",spec.display_name,spec.memory_gib))));
                changes.send_replace(resident.as_ref().map(|m|m.info.clone()));
                continue;
            }
            let info=if let Some(session)=&mut resident {
                session.info.model=work.model.clone();
                session.info.clone()
            }else{ResidentInfo{model:work.model.clone(),loaded_at:None,reported:None}};
            changes.send_replace(Some(info));
            let answer = tokio::select! {
                biased;
                _ = work.stop.recv() => Err(anyhow::anyhow!("Stopped")),
                outcome = tokio::time::timeout(Duration::from_secs(900), Resident::run(&mut resident, &work, &changes)) => {
                    outcome.unwrap_or_else(|_| Err(anyhow::anyhow!("The model took too long to respond. Try a shorter question.")))
                },
            };
            memory.release_heavy_with_token(kind, &spec.id, lease.lease_id, Instant::now());
            if let (Ok(reply),Some(session))=(&answer,&mut resident){
                session.last_used=Instant::now();
                session.info.reported=(!reply.reported.is_empty()).then(||reply.reported.clone());
            }else{
                resident = None;
                memory.clear_heavy(Some(kind));
            }
            changes.send_replace(resident.as_ref().map(|m|m.info.clone()));
            let _ = work.events.try_send(Progress::Finished(answer));
        }
    }
}

struct Resident {
    last_used:Instant,
    info:ResidentInfo,
    backend: Backend,
}

impl Resident {
    async fn exit(&mut self){
        // Child::wait closes stdin, which also ends an otherwise reusable worker.
        loop{
            #[cfg(target_os="macos")]
            let alive=matches!(self.backend.child.try_wait(),Ok(None));
            #[cfg(not(target_os="macos"))]
            let alive=self.backend.server.status().running;
            if !alive{return;}
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    async fn run(session: &mut Option<Self>, work: &Request, changes:&watch::Sender<Option<ResidentInfo>>) -> Result<Answer> {
        let spec = &work.model.item.spec;
        if session.is_none() {
            work.activity(format!("Loading {} on this device", spec.display_name));
            let backend = Backend::open(&work.model).await?;
            let info=ResidentInfo{model:work.model.clone(),loaded_at:Some(chrono::Local::now()),reported:None};
            changes.send_replace(Some(info.clone()));
            *session=Some(Self{info,backend,last_used:Instant::now()});
        }
        work.activity("Reading your message");
        let backend=&mut session.as_mut().unwrap().backend;
        if let Some(job)=&work.agent {crate::agent::run(job,work,backend).await}
        else {backend.answer(work,work.schema.as_ref()).await}
    }
}

#[cfg(target_os="macos")]
pub(crate) struct Backend { child: Child, _stage:Option<tempfile::TempDir> }

#[cfg(target_os="macos")]
impl Backend {
    async fn open(model: &LocalModel) -> Result<Self> {
        // macOS refuses App Sandbox launches inside Documents. Stage our signed helper
        // in a private temporary directory for this one resident process.
        let mut stage=None;
        let path=if model.worker.starts_with("/Applications"){model.worker.clone()}else{
            let dir=tempfile::Builder::new().prefix("cloak-worker-").tempdir_in("/private/tmp")?;
            let name=model.worker.file_name().context("Missing worker name.")?;
            let source=model.worker.parent().context("Missing runtime folder.")?;
            let path=dir.path().join(name);
            std::fs::copy(&model.worker,&path)?;
            let parts:&[&str]=match model.item.spec.engine.as_str(){
                "nano"=>&["nano","inkling-safe.json"],
                "vmlx"=>&["mlx-swift_Cmlx.bundle/Contents/Resources/default.metallib"],
                _=>&[],
            };
            for part in parts{
                let to=dir.path().join(part);
                if let Some(parent)=to.parent(){std::fs::create_dir_all(parent)?;}
                std::fs::copy(source.join(part),to).context("The local runtime is incomplete.")?;
            }
            stage=Some(dir);
            path
        };
        let mut cmd=Command::new(path);
        cmd.arg("--name").arg(&model.item.spec.manifest_name).arg("--dir").arg(&model.dir);
        if let Some(lora)=&model.adapter{cmd.arg("--lora").arg(lora);}
        let child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true)
            .env_clear().spawn().context("The local model worker couldn’t start. Check the app installation.")?;
        let mut worker = Self { child, _stage:stage };
        loop {
            match worker.frame().await.context("The model couldn’t load. Check that the worker can read the folder, that it contains only the listed files, and that memory is available.")? {
                (b'Y', _) => return Ok(worker),
                (b'E'|b'K', _) => continue,
                _ => bail!("The installed worker is incompatible with this version of Cloak."),
            }
        }
    }

    async fn frame(&mut self) -> Result<(u8,Vec<u8>)> {
        let output = self.child.stdout.as_mut().context("Lost the model connection.")?;
        let kind = output.read_u8().await?;
        let len = output.read_u32().await? as usize;
        if len > 8 << 20 { bail!("The local response was too large to display."); }
        let mut bytes = vec![0;len];
        output.read_exact(&mut bytes).await?;
        Ok((kind,bytes))
    }

    pub(crate) async fn answer(&mut self, work:&Request, schema:Option<&serde_json::Value>) -> Result<Answer> {
        #[derive(Serialize)]
        struct Conversation<'a> {
            messages: &'a [Message],
            #[serde(skip_serializing_if="Option::is_none")]
            response_schema: Option<String>,
            #[serde(skip_serializing_if="Option::is_none")]
            tuning:Option<&'a ModelProfile>,
        }
        let response_schema=schema.filter(|_|work.model.worker.file_name().is_some_and(|s|s=="cloak-devt-llama")).map(ToString::to_string);
        let data = serde_json::to_vec(&Conversation { messages: &work.messages,response_schema,tuning:work.model.profile.as_ref() })?;
        if data.len() > 8<<20 { bail!("This conversation exceeds 8 MB. Start a new chat or remove an attachment."); }
        let input = self.child.stdin.as_mut().context("Lost the model connection.")?;
        input.write_u8(b'L').await?;
        input.write_u32(data.len() as u32).await?;
        input.write_all(&data).await?;
        input.flush().await?;
        let mut next = Instant::now();
        loop {
            let (kind, bytes) = self.frame().await.context("The local model closed unexpectedly. Try sending again.")?;
            match kind {
                b'P' if Instant::now() >= next => {
                    // The worker reports a complete visible prefix. Private reasoning is never forwarded.
                    let _ = work.events.try_send(Progress::Partial(String::from_utf8(bytes)?));
                    next = Instant::now() + Duration::from_millis(45);
                }
                b'A' if bytes.len()>=2 => match u16::from_be_bytes([bytes[0],bytes[1]]) {
                    200 => return serde_json::from_slice::<Completion>(&bytes[2..])?.visible(),
                    413 => bail!("This conversation is longer than the model can read. Fork an earlier turn or start a new chat."),
                    422 => bail!("The model reached its limit before answering. Try a shorter question."),
                    499 => bail!("Stopped"),
                    _ => bail!("The model couldn’t answer. Check the selected model and attachments."),
                }
                b'E' | b'K' | b'P' => {}
                _ => bail!("The model returned an unreadable reply."),
            }
        }
    }
}

#[cfg(not(target_os="macos"))]
pub(crate) struct Backend { server: cloak_door::llama_runtime::ManagedLlamaRuntime, url: String }

#[cfg(not(target_os="macos"))]
impl Backend {
    async fn open(model: &LocalModel) -> Result<Self> {
        use cloak_door::llama_runtime::{ManagedLlamaConfig,ManagedLlamaRuntime};
        let item = &model.item;
        let spec = &item.spec;
        let mut config = ManagedLlamaConfig::new(&spec.id, &spec.display_name,
            item.weights_path.clone().context("Missing model weights.")?);
        config.binary_override = Some(model.worker.clone());
        config.ctx_size = model.context() as u32;
        config.mmproj_path = item.mmproj_path.clone();
        config.lora_path = model.adapter.clone();
        config.parallel_slots = 1;
        let server = ManagedLlamaRuntime::new();
        server.start(config).await?;
        let url = server.base_url().context("The local server didn’t start.")?;
        Ok(Self { server, url })
    }

    pub(crate) async fn answer(&mut self, work:&Request, schema:Option<&serde_json::Value>) -> Result<Answer> {
        let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).build()?;
        // llama-server is launched with the display name as its wire alias.
        let alias=self.server.status().model_name.context("The model server closed. Try sending again.")?;
        let mut data = serde_json::json!({"messages":work.messages, "model":alias, "stream":true, "stream_options":{"include_usage":true}});
        if let Some(p)=&work.model.profile{
            if let Some(temp)=p.temperature{data["temperature"]=temp.into();}
            if let Some(top)=p.top_p{data["top_p"]=top.into();}
            if let Some(seed)=p.seed{data["seed"]=seed.into();}
        }
        if let Some(schema)=schema{
            data["response_format"]=serde_json::json!({"type":"json_schema","json_schema":{"name":"project","schema":schema}});
            data["temperature"]=serde_json::json!(0);
        }
        let mut response=client.post(format!("{}/v1/chat/completions",self.url.trim_end_matches('/')))
            .json(&data).send().await?.error_for_status()?;
        let streaming=response.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v|v.to_str().ok())
            .and_then(|v|v.split(';').next()).is_some_and(|mime|mime.trim().eq_ignore_ascii_case("text/event-stream"));
        if !streaming{
            let answer=response.json::<Completion>().await?.visible()?;
            if !answer.reported.is_empty() && answer.reported!=alias{bail!("The local server reported a different model.");}
            return Ok(answer);
        }
        let mut stream=cloak_door::chat_stream::ChatStream::new(Some(alias));
        let mut text=String::new();
        let mut next=Instant::now();
        while let Some(bytes)=response.chunk().await?{
            let added=stream.push(&bytes)?;
            if !stream.tool_calls().is_empty(){bail!("The local server returned an unexpected tool request.");}
            text.push_str(&added);
            if stream.is_done(){break;}
            if work.agent.is_none() && schema.is_none() && !added.is_empty() && Instant::now()>=next{
                // Only visible content belongs in a chat or a connected app. Keep
                // partial prefixes consistent with the final trimmed string.
                let _=work.events.try_send(Progress::Partial(text.trim().to_owned()));
                next=Instant::now()+Duration::from_millis(45);
            }
        }
        if !stream.is_done(){bail!("The local reply ended before it finished. Try sending again.");}
        let text=text.trim().to_owned();
        if text.is_empty(){bail!("The model stopped before it produced an answer.");}
        let usage=stream.normalized_usage().map(|tokens|Usage{
            prompt_tokens:tokens.prompt_tokens.unwrap_or_default(),
            completion_tokens:tokens.completion_tokens.unwrap_or_default(),
        }).unwrap_or_default();
        Ok(Answer{text,reported:stream.observed_model().unwrap_or_default().to_owned(),usage,limited:stream.finish_reason()==Some("length")})
    }
}

#[cfg(not(target_os="macos"))]
impl Drop for Backend {
    fn drop(&mut self) { self.server.stop(); }
}
