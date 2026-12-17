use crate::{Area,Workspace,chat::fresh,citations::{self,Format,Import,Source},notebook::Book,ui::*,work::Connection,workbench::Document};
use chrono::{DateTime,Utc};
use cloak_core::notebooks::{NotebookCell as Cell,NotebookCellType as Kind};
use gpui_kit::component::input::TextareaState;
use serde::{Deserialize,Serialize};
use std::{collections::{HashMap,HashSet},sync::Arc};

#[derive(Clone,Serialize,Deserialize,Default)]
pub struct Collection{
    pub name:String,pub notes:String,
    pub sources:Vec<Arc<Source>>,
    pub read:HashSet<String>,
    #[serde(default)]pub room:crate::room::Room,
}

impl Collection{
    pub fn summary(&self)->String{
        let mut label=format!("{} · {} read",count(self.sources.len(),"reference","references"),self.read.len());
        if !self.room.files.is_empty(){label.push_str(&format!(" · {}",count(self.room.files.len(),"file record","file records")));}
        label
    }
}
pub struct Bio{
    pub connection:Connection,
    pub books:HashMap<String,Editor>,
    pub saved:Browse,pub browse:Browse,
}
impl Bio{
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{connection:Connection::default(),books:HashMap::new(),saved:Browse::new(w,cx),browse:Browse::new(w,cx)}
    }
}
#[derive(Clone,Copy,PartialEq,Eq)]
pub enum Page{Sources,Add,Notes,Room,Export}
pub struct Editor{
    pub opened:DateTime<Utc>,
    pub page:Page,
    pub data:Collection,
    pub desk:crate::room::Review,
    pub name:Entity<TextareaState>,pub notes:Entity<TextareaState>,pub doi:Entity<TextareaState>,
    pub sources:Browse,pub unread:bool,pub sort:u8,
    pub selected:Option<String>,pub removed:Option<(usize,Arc<Source>,bool)>,
    pub review:Option<Import>,pub issue:Option<String>,
    pub picker:Option<Task<()>>,
    pub rendered:Option<(Format,String)>,pub rendering:Option<Task<()>>,
}
impl Editor{
    pub fn label(&self,cx:&App)->String{
        let name=self.name.read(cx).value();
        if name.trim().is_empty(){"Untitled collection".into()}else{brief(&name,140)}
    }
    pub fn stage(&mut self,result:Result<Import,String>){
        self.issue=None;
        self.review=match result{
            Err(message)=>{self.issue=Some(message);None}
            Ok(mut list)=>{
                let ids=self.data.sources.iter().map(|v|&v.id).collect::<HashSet<_>>();
                let n=list.items.len();list.items.retain(|v|!ids.contains(&v.id));
                list.ignored+=n-list.items.len();
                if list.items.is_empty(){self.issue=Some("These references are already in the collection. The originals are unchanged.".into());None}
                else{Some(list)}
            }
        }
    }
    pub fn visible(&self,cx:&App)->Vec<&Arc<Source>>{
        let q=self.sources.query(cx);
        let mut rows=self.data.sources.iter().filter(|s|(!self.unread||!self.data.read.contains(&s.id))&&s.matches(&q)).collect::<Vec<_>>();
        match self.sort{
            1=>rows.sort_by_key(|r|std::cmp::Reverse(r.year)),
            2=>rows.sort_by_cached_key(|r|r.title.to_lowercase()),
            _=>{}
        }
        rows
    }
}

impl Workspace{
    pub fn collection(&self)->Option<&Editor>{self.work.bio.books.get(self.route.detail.as_ref()?)}
    pub fn collection_mut(&mut self)->Option<&mut Editor>{self.work.bio.books.get_mut(self.route.detail.as_ref()?)}
    pub fn open_references(&mut self,mut data:Collection,w:&mut Window,cx:&mut Context<Self>){
        let id=fresh();
        let mut input=|name:&'static str,initial:String,min,max|{
            let field=cx.new(|cx|TextareaState::new(w,cx).auto_grow(min,max).placeholder(name));
            if !initial.is_empty(){field.update(cx,|v,cx|v.set_value(initial,w,cx));}
            cx.subscribe(&field,|_,_,e:&InputEvent,cx|if matches!(e,InputEvent::Change){cx.notify();}).detach();
            field
        };
        let name=input("Collection",std::mem::take(&mut data.name),1,3);
        let notes=input("Add notes",std::mem::take(&mut data.notes),5,16);
        let doi=input("10.…",String::new(),1,4);
        cx.subscribe(&doi,|s,field,e:&InputEvent,cx|{
            if matches!(e,InputEvent::Change)&&s.collection().is_some_and(|a|a.doi==field){
                s.work.stop();s.work.bio.connection.message=None;
                if let Some(a)=s.collection_mut(){a.issue=None;}cx.notify();
            }
        }).detach();
        let book=Editor{opened:Utc::now(),desk:crate::room::Review::new(&data.room,w,cx),data,page:Page::Sources,name,notes,doi,sources:Browse::new(w,cx),unread:false,sort:0,
            selected:None,removed:None,review:None,issue:None,picker:None,rendered:None,rendering:None};
        self.work.bio.books.insert(id.clone(),book);
        self.go(Area::Work.at("bio").detail(id),w,cx);
    }
    pub fn save_collection(&mut self,cx:&mut Context<Self>){
        let Some(a)=self.collection()else{return;};
        let mut data=a.data.clone();
        data.name=a.name.read(cx).value().trim().to_string();
        if data.name.is_empty(){data.name=a.label(cx);}
        data.notes=a.notes.read(cx).value().to_string();
        self.keep_work(Document::References(Arc::new(data)),cx);
    }
    pub fn reference_page(&mut self,page:Page,cx:&mut Context<Self>){
        self.work.stop();self.work.bio.connection.message=None;
        if let Some(a)=self.collection_mut(){a.page=page;a.picker=None;a.desk.stop();a.rendered=None;a.rendering=None;a.issue=None;}
        self.scroll=ScrollHandle::new();cx.notify();
    }
    pub fn read_references(&mut self,cx:&mut Context<Self>){
        let Some(id)=self.route.detail.clone()else{return;};
        let Some(a)=self.collection_mut()else{return;};
        a.issue=None;
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Review references".into())});
        a.picker=Some(cx.spawn(async move|weak,cx|{
            let result=match picker.await{
                Ok(Ok(Some(paths)))if !paths.is_empty()=>Some(smol::unblock(move||citations::import(&paths[0])).await),
                Ok(Ok(_))=>None,
                _=>Some(Err("Couldn’t open the file picker.".into())),
            };
            let _=weak.update(cx,|s,cx|{
                if let Some(a)=s.work.bio.books.get_mut(&id){a.picker=None;if let Some(result)=result{a.stage(result);}cx.notify();}
            });
        }));
        cx.notify();
    }
    pub fn public_reference(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let d=self.desk.read(cx);let c=&self.work.bio.connection;
        if !c.available(d){return;}
        let Some(a)=self.collection()else{return;};
        let Some(id)=citations::doi(&a.doi.read(cx).value())else{return;};
        let proxy=if c.via_tor{d.cloud.tor.proxy()}else{None};
        self.work.bio.connection.message=None;
        if let Some(a)=self.collection_mut(){a.issue=None;}
        self.read_work(w,cx,citations::lookup(id,proxy),|s,result,_,_|{
            if let Some(a)=s.collection_mut(){a.stage(result);}
        });
    }
    pub fn export_references(&mut self,format:Format,cx:&mut Context<Self>){
        let Some(id)=self.route.detail.clone()else{return;};
        let Some(a)=self.collection_mut()else{return;};
        let sources=a.data.sources.clone();
        a.rendered=None;a.issue=None;
        a.rendering=Some(cx.spawn(async move|weak,cx|{
            let result=smol::unblock(move||format.render(&sources)).await;
            let _=weak.update(cx,|s,cx|if let Some(a)=s.work.bio.books.get_mut(&id){
                match result{
                    Err(error)=>a.issue=Some(error),
                    Ok(text)=>a.rendered=Some((format,text)),
                }
                a.rendering=None;cx.notify();
            });
        }));
        cx.notify();
    }
    pub fn reading_book(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let Some(a)=self.collection()else{return;};
        let Some((Format::Text,text))=&a.rendered else{return;};
        let mut cells=vec![Cell::new("references","references",Kind::Markdown,"# Reading list\n\nBibliography exported from Cloak.")];
        let quoted=text.lines().map(|s|format!("    {s}")).collect::<Vec<_>>().join("\n");
        cells.push(Cell::new("bibliography","bibliography",Kind::Markdown,quoted));
        cells.push(Cell::new("observations","observations",Kind::Markdown,"## Reading notes\n\n"));
        self.add_notebook(Book::new("Reading list".into(),cells),w,cx);
    }
}
