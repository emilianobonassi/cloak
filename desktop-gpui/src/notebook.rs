use crate::{Desk,chat::fresh,checks::{Active,Event,Job,Outcome,Recipe,Report},guest::Image,inference::runtime,library::Archive,profile::SaveState,project::hash,ui::Context};
use chrono::Utc;
use anyhow::{Result,bail,Context as _};
use cloak_core::{notebooks::{self,NotebookCell as Cell,NotebookCellType as Kind}};
use serde::{Deserialize,Serialize};
use smol::channel::unbounded;
use std::path::Path;

#[derive(Clone,Default,Serialize,Deserialize)]
#[serde(default)]
pub struct Studio {
    pub books:Vec<Book>,
    #[serde(skip)] pub state:SaveState,
    #[serde(skip)] revision:u64,
}

#[derive(Clone,Serialize,Deserialize)]
pub struct Book {
    pub id:String,
    pub title:String,
    pub cells:Vec<Cell>,
    pub packages:Vec<String>,
    pub notes:Vec<String>,
    pub raw:bool,
    pub inputs:Vec<(String,String)>,
    pub revision:u64,
    pub runs:Vec<Report>,
    pub pending:bool,
}

impl Book {
    pub fn new(title:String,cells:Vec<Cell>)->Self{
        Self{id:fresh(),title,cells,packages:vec![],notes:vec![],raw:false,revision:0,runs:vec![],inputs:vec![],pending:false}
    }

    pub fn sample()->Self {
        let mut estimate=Cell::new("estimate","estimate",Kind::Python,
            "materials = 9\nremaining = (price - materials) * seats\nprint(f\"After materials, the workshop has {remaining} dollars left for rent and teaching.\")\n{\"Tickets\": price * seats, \"Clay\": materials * seats, \"Left\": remaining}");
        estimate.params=vec!["price".into(),"seats".into()];
        Self::new("Workshop budget".into(),vec![
            Cell::new("intro","intro",Kind::Markdown,"# Juniper Pottery\n\nChange the ticket price or number of seats to plan the next workshop."),
            Cell::new("attendance","attendance",Kind::Python,"price = 45\nseats = 6\nreturn price, seats"),
            estimate,
        ])
    }

    pub fn read(path:&Path)->Result<Self>{
        let title=path.file_stem().and_then(|s|s.to_str()).unwrap_or("Imported notebook").to_owned();
        let input=source_file(path,4<<20,&["ipynb","py","md"])?;
        let kind=path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        let mut book=Self::new(title,vec![]);
        match kind.as_str(){
            "ipynb"=>(book.cells,book.notes)=notebooks::import_ipynb_bytes(&book.title,&input)?,
            "md"=>book.cells.push(Cell::new("text","text",Kind::Markdown,String::from_utf8(input)?)),
            _=>{
                let text=std::str::from_utf8(&input)?;
                (book.cells,book.packages,book.notes)=notebooks::import_python_script_bytes(&book.title,&input)?;
                if text.contains("marimo.App(") && text.contains("@app.cell"){
                    book.raw=true;
                    book.cells=vec![Cell::new("app","app",Kind::Python,text)];
                }
            }
        }
        for warning in &mut book.notes {
            if warning.starts_with("Stripped "){*warning="Previous output removed on import. Run to calculate a fresh result.".into();}
            if warning.starts_with("Imported Python script"){*warning="Imported as source. No code ran.".into();}
        }
        Ok(book)
    }

    pub fn source(&self)->String{
        if self.raw{return self.cells[0].code.clone();}
        notebooks::render_marimo_source(&self.title,&self.packages,&self.cells)
    }

    pub fn digest(&self)->String{
        hash(serde_json::to_vec(&(self.source(),&self.inputs)).unwrap_or_default())
    }

    pub fn jupyter(&self)->Result<Vec<u8>>{
        use serde_json::json;
        let cells=self.cells.iter().map(|c|{
            let id=c.cell_id.clone();
            if c.cell_type==Kind::Markdown {
                json!({"id":id,"cell_type":"markdown","metadata":{},"source":c.code})
            }else{
                let source=c.code.lines().filter(|line|!line.starts_with("return ") && *line!="return").collect::<Vec<_>>().join("\n");
                json!({"id":id,"cell_type":"code","metadata":{},"source":source,"outputs":[],"execution_count":null})
            }
        }).collect::<Vec<_>>();
        Ok(serde_json::to_vec_pretty(&json!({"cells":cells,"metadata":{"kernelspec":{"display_name":"Python 3","language":"python","name":"python3"}},"nbformat":4,"nbformat_minor":5}))?)
    }
}

pub fn source_file(path:&Path,limit:u64,extensions:&[&str])->Result<Vec<u8>>{
    let ext=path.extension().and_then(|s|s.to_str()).unwrap_or_default().to_lowercase();
    if ext!="ipynb" && !cloak_core::rag::is_allowed_rag_file(path){
        bail!("Choose a visible file of the requested type.");
    }
    crate::library::source_file(path,limit,extensions)
}

impl Studio {
    pub fn loading()->Self{Self{state:SaveState::Loading,..Default::default()}}
    pub fn book(&self,id:&str)->Option<&Book>{self.books.iter().find(|b|b.id==id)}
    pub fn available(&self)->bool{self.state.available()}
}
impl Desk {
    pub fn load_studio(archive:&Archive,cx:&mut Context<Self>){
        archive.load(cx,|lib|lib.read_or_default("local","studio"),|d,value,_|match value{
            Ok(studio)=>d.studio=studio,Err(state)=>d.studio.state=state,
        });
    }

    pub fn save_studio(&mut self,cx:&mut Context<Self>,change:impl FnOnce(&mut Studio)){
        if !self.studio.available(){return;}
        change(&mut self.studio);
        self.studio.revision+=1;
        self.persist_studio(cx);
    }

    pub fn persist_studio(&mut self,cx:&mut Context<Self>){
        self.studio.state=SaveState::Saving;
        let value=self.studio.clone();
        self.archive.save(cx,value.revision,|d|(d.studio.revision,&mut d.studio.state),
            move|lib|lib.write("local","studio",&value));
    }

    pub fn edit_book(&mut self,id:&str,revision:u64,cx:&mut Context<Self>,edit:impl FnOnce(&mut Book)){
        if self.check.as_ref().is_some_and(|a|a.turn==id){return;}
        let Some(ix)=self.studio.books.iter().position(|b|b.id==id && b.revision==revision) else{return;};
        self.save_studio(cx,|studio|{
            let book=&mut studio.books[ix];
            edit(book);
            book.revision+=1;
        });
    }

    pub fn run_book(&mut self,id:&str,revision:u64,cx:&mut Context<Self>){
        if self.check.is_some(){return;}
        let Some(book)=self.studio.book(id).filter(|b|b.revision==revision) else{return;};
        let binding=book.digest();
        let source=book.source();
        let inputs=book.inputs.clone();
        let (events,rx)=unbounded();
        let (stop,signal)=unbounded();
        let (complete,drained)=smol::channel::bounded(1);
        let id=id.to_string();
        self.edit_book(&id,revision,cx,|b|b.pending=true);
        self.check=Some(Active{turn:id.clone(),drained,binding:binding.clone(),stop,step:"Preparing the notebook in isolated Linux…".into(),stopping:false});
        runtime().spawn(async move{
            let result=async{
                let job=Job::notebook(source,inputs)?;
                let cancel=signal.clone();
                let image=tokio::task::spawn_blocking(move||Image::prepare(Recipe::Notebook,&cancel)).await.context("Couldn’t assemble the Python environment.")??;
                image.execute(job,"the notebook",&events,&signal).await
            }.await;
            let outcome=match result{
                Ok(Some(r))=>Outcome::Complete(r),
                Ok(None)=>Outcome::Stopped,
                Err(e)=>Outcome::Unavailable(e.to_string()),
            };
            let report=Report{fingerprints:vec![],binding,recipe:Recipe::Notebook,original:None,sources_changed:false,argv:vec![],outcome,when:Utc::now()};
            let _=events.try_send(Event::Finished(report));
            let _=complete.try_send(());
        });
        cx.spawn(async move|weak,cx|{
            loop {
                let event=rx.recv().await;
                let done=!matches!(event,Ok(Event::Activity(_)));
                let _=weak.update(cx,|d,cx|{
                    let Some(active)=d.check.as_mut().filter(|a|a.turn==id) else{return;};
                    match event {
                        Ok(Event::Activity(step))=>if !active.stopping{active.step=step;},
                        Ok(Event::Finished(mut report))=>{
                            if active.stopping {report.outcome=Outcome::Stopped;}
                            d.check=None;
                            d.edit_book(&id,revision+1,cx,|b|{
                                b.pending=false;
                                b.runs.insert(0,report);b.runs.truncate(20);
                            });
                        }
                        Err(_)=>d.check=None
                    }
                    cx.notify();
                });
                if done{return;}
            }
        }).detach();
        cx.notify();
    }
}
