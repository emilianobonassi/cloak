use crate::{chat::fresh,guest::Image,inference::runtime,project::{Change,Project,Review,hash}};
use anyhow::{Context as _,Result,bail};
use serde::{Deserialize,Serialize};
use smol::channel::{Receiver,Sender,unbounded};

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
pub enum Recipe {#[default] Find,Words,Javascript,Script,Hashes,Notebook}

impl Recipe {
    pub fn label(self)->&'static str {
        match self {
            Self::Find=>"Find text",Self::Words=>"Word count",Self::Javascript=>"Check syntax",
            Self::Script=>"Run JavaScript",Self::Hashes=>"File hashes",Self::Notebook=>"Run notebook",
        }
    }

    pub fn node(self)->bool {matches!(self,Self::Javascript|Self::Script)}

    pub fn command(self,term:&str,names:&[String])->Vec<String>{
        let mut parts=match self {
            Self::Find=>vec!["grep","-nF","-e",term],
            Self::Words=>vec!["wc","-w"],
            Self::Hashes=>vec!["sha256sum"],
            Self::Javascript=>vec!["node","--check"],
            Self::Script=>vec!["node"],
            Self::Notebook=>vec!["notebook","session.py"],
        }.into_iter().map(str::to_string).collect::<Vec<_>>();
        let paths=names.iter().map(|name|format!("./{name}"));
        if self.node() {
            parts.extend(paths.filter(|p|javascript(p)).take(1));
        } else {parts.extend(paths);}
        parts
    }
}

pub fn javascript(path:&str)->bool {
    matches!(path.rsplit('.').next(),Some("js"|"mjs"|"cjs"))
}

pub fn command_line(argv:&[String])->String {
    argv.iter().map(|v|{
        if !v.is_empty() && v.chars().all(|c|c.is_ascii_alphanumeric() || "./_-".contains(c)){v.to_owned()}
        else{format!("'{}'",v.replace('\'',"'\\''"))}
    }).collect::<Vec<_>>().join(" ")
}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Receipt {
    pub snapshot:String,
    pub image:String,
    pub elapsed:u64,
    pub code:i32,
    pub timeout:bool,
    pub output:String,
    pub truncated:bool,
}

impl Receipt {
    pub fn label(&self,recipe:Recipe)->String {
        if self.timeout {return "Timed out".into();}
        match (recipe,self.code) {
            (Recipe::Find,0)=>"Found".into(),
            (Recipe::Find,1)=>"No match".into(),
            (Recipe::Javascript,0)=>"Syntax valid".into(),
            (_,0)=>"Completed".into(),
            (_,n) if n<0=>"Interrupted".into(),
            (_,n)=>format!("Failed · Exit {n}"),
        }
    }
}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub enum Outcome {
    Complete(Receipt),
    Stopped,
    Unavailable(String),
}

#[derive(Clone,Debug,Serialize,Deserialize)]
pub struct Report {
    pub binding:String,
    pub recipe:Recipe,
    pub original:Option<(Vec<String>,Receipt)>,
    #[serde(default)] pub sources_changed:bool,
    #[serde(default,skip_serializing_if="Vec::is_empty")] pub fingerprints:Vec<(String,String)>,
    pub argv:Vec<String>,
    pub outcome:Outcome,
    pub when:chrono::DateTime<chrono::Utc>,
}

impl Report {
    pub fn label(&self)->String {
        match &self.outcome {
            Outcome::Complete(after)=>{
                let result=after.label(self.recipe);
                if let Some((_,before))=&self.original {format!("Original · {}    Proposed · {result}",before.label(self.recipe))}else{format!("Proposed · {result}")}
            }
            Outcome::Stopped=>"Check stopped".into(),
            Outcome::Unavailable(_)=>"Check incomplete".into(),
        }
    }

    pub fn text(&self)->String {
        let mut text=format!("{} · {}\nLinux · No network · /work\n\n",self.recipe.label(),self.when.to_rfc3339());
        if self.sources_changed {text.push_str("Project files changed after this snapshot was prepared.\n\n");}
        let result=|stage:&str,command:&[String],receipt:&Receipt|format!(
            "{stage} · {}\n{}\nExit {} · {} ms\n{}{}\nSnapshot {}\nGuest image {}\n\n",
            receipt.label(self.recipe),command_line(command),receipt.code,if receipt.elapsed==0{"<1".to_owned()}else{receipt.elapsed.to_string()},
            receipt.output,if receipt.truncated {"\n[Output shortened]\n"}else{"\n"},receipt.snapshot,receipt.image);
        if let Some((command,r))=&self.original {text.push_str(&result("Original",command,r));}
        match &self.outcome {
            Outcome::Complete(r)=>text.push_str(&result("Proposed",&self.argv,r)),
            Outcome::Stopped=>text.push_str("Stopped before the check finished.\n"),
            Outcome::Unavailable(e)=>text.push_str(e),
        }
        if !self.fingerprints.is_empty(){
            text.push_str("\nSelected files · SHA-256\n");
            for (name,digest)in &self.fingerprints{text.push_str(&format!("{name}\n{digest}\n"));}
        }
        text.push_str(&format!("\nKernel {}\nLinux service {}\nReview {}",crate::guest::KERNEL,crate::guest::SERVICE,self.binding));
        text
    }
}

#[derive(Serialize)]
struct File {
    path:String,
    text:String,
    hash:String,
}

#[derive(Serialize)]
pub struct Job {
    version:u8,
    pub run:String,
    pub snapshot:String,
    argv:Vec<String>,
    files:Vec<File>,
}

impl Job {
    pub fn notebook(source:String,inputs:Vec<(String,String)>)->Result<Self>{
        let files=[("session.py".into(),include_str!("../../desktop-checks/session.py").to_string()),("notebook.py".into(),source)]
            .into_iter().chain(inputs).map(|(path,text)|File{hash:hash(&text),path,text}).collect::<Vec<_>>();
        let snapshot=hash(serde_json::to_vec(&files)?);
        Ok(Self{version:1,run:fresh(),snapshot,argv:Recipe::Notebook.command("",&[]),files})
    }

    fn new(changes:&[Change],before:bool,argv:Vec<String>)->Result<Self>{
        let files=changes.iter().filter_map(|change|{
            let (name,v)=if before {(&change.path,change.before.as_ref()?)}else{(change.destination.as_ref().unwrap_or(&change.path),change.after.as_ref()?)};
            Some(File{path:name.clone(),text:v.text.clone(),hash:hash(v.text.as_bytes())})
        }).collect::<Vec<_>>();
        if files.is_empty(){bail!("Select at least one file to copy.");}
        let snapshot=hash(serde_json::to_vec(&files)?);
        Ok(Self{version:1,run:fresh(),snapshot,argv,files})
    }
}

pub struct Plan {
    pub binding:String,
    pub recipe:Recipe,
    pub original:Vec<String>,
    pub candidate:Vec<String>,
    pub compare:bool,
    pub project:Project,
    pub changes:Vec<Change>,
}

impl Plan {
    pub fn new(review:&Review,project:&Project,recipe:Recipe,term:&str,compare:bool)->Self {
        let changes=review.selected(false);
        let original=changes.iter().filter(|c|c.before.is_some()).map(|c|c.path.clone()).collect::<Vec<_>>();
        let candidate=changes.iter().filter(|c|c.after.is_some()).map(|c|c.destination.clone().unwrap_or_else(||c.path.clone())).collect::<Vec<_>>();
        let compare=compare && !original.is_empty() && (!recipe.node() || original.iter().any(|p|javascript(p)));
        Self{binding:review.digest(project,false),recipe,compare,original:recipe.command(term,&original),
            candidate:recipe.command(term,&candidate),project:project.clone(),changes}
    }

    pub fn names(&self)->Vec<String> {
        self.changes.iter().filter(|c|c.after.is_some() || self.compare).map(|c|c.label()).collect()
    }

    async fn execute(&self,events:&Sender<Event>,stop:&Receiver<()>,report:&mut Report)->Result<Outcome> {
        let project=self.project.clone();
        let changes=self.changes.clone();
        let recipe=self.recipe;
        let _=events.try_send(Event::Activity("Verifying files and the Linux image".into()));
        let cancel=stop.clone();
        let image=tokio::task::spawn_blocking(move||{
            for c in &changes {project.preflight(c)?;}
            Image::prepare(recipe,&cancel)
        }).await.context("Couldn’t prepare isolated Linux.")??;
        if self.compare {
            if !stop.is_empty() {return Ok(Outcome::Stopped);}
            let _=events.try_send(Event::Activity("Starting Linux for the original files".into()));
            let job=Job::new(&self.changes,true,self.original.clone())?;
            let Some(baseline)=image.execute(job,"the original files",events,stop).await? else {return Ok(Outcome::Stopped)};
            report.original=Some((self.original.clone(),baseline));
        }
        if !stop.is_empty() {return Ok(Outcome::Stopped);}
        let _=events.try_send(Event::Activity("Starting Linux for the proposed files".into()));
        let job=Job::new(&self.changes,false,self.candidate.clone())?;
        Ok(match image.execute(job,"the proposal",events,stop).await? {
            Some(result)=>Outcome::Complete(result),
            None=>Outcome::Stopped,
        })
    }

    pub fn report(&self,outcome:Outcome)->Report {
        Report{binding:self.binding.clone(),recipe:self.recipe,argv:self.candidate.clone(),original:None,
            fingerprints:vec![],outcome,sources_changed:false,when:chrono::Utc::now()}
    }

    pub fn start(self,turn:String)->(Active,Receiver<Event>) {
        let (events,receiver)=unbounded();
        let (stop,signal)=unbounded();
        let (complete,drained)=smol::channel::bounded(1);
        let active=Active{turn,drained,binding:self.binding.clone(),stop,step:"Preparing isolated Linux".into(),stopping:false};
        runtime().spawn(async move {
            let mut fingerprints=vec![];
            for change in &self.changes{
                if let Some(old)=&change.before{
                    fingerprints.push((format!("Original · {}",change.path),hash(&old.text)));
                }
                if let Some(new)=&change.after{
                    fingerprints.push((format!("Proposed · {}",change.destination.as_ref().unwrap_or(&change.path)),hash(&new.text)));
                }
            }
            let mut report=Report{fingerprints,..self.report(Outcome::Stopped)};
            report.outcome=self.execute(&events,&signal,&mut report).await.unwrap_or_else(|e|Outcome::Unavailable(e.to_string()));
            if matches!(report.outcome,Outcome::Complete(_)) {
                report.sources_changed=tokio::task::spawn_blocking(move||
                    self.changes.iter().any(|c|self.project.preflight(c).is_err())).await.unwrap_or(true);
            }
            let _=events.try_send(Event::Finished(report));
            let _=complete.try_send(());
        });
        (active,receiver)
    }
}

pub enum Event {Activity(String),Finished(Report)}
pub struct Active {
    pub drained:Receiver<()>,
    pub turn:String,
    pub binding:String,
    pub step:String,
    pub stop:Sender<()>,
    pub stopping:bool,
}

impl Active {
    pub fn cancel(&mut self) {
        self.stopping=true;
        self.step="Closing isolated Linux".into();
        let _=self.stop.try_send(());
    }
}
