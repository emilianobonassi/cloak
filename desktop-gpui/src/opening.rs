use crate::{Area,Intent,Route,Workspace,chat::{Mode,Source},notebook::Book,project::Project,ui::*};
use std::{collections::HashSet,path::{Path,PathBuf}};
use serde::{Serialize,Deserialize};

#[derive(Serialize,Deserialize,Default)]
#[serde(default,deny_unknown_fields)]
pub struct Launch {
    pub route:Option<Route>,
    pub files:Vec<PathBuf>,
    pub paused:bool,
    wheel:bool,
}

impl Launch{
    pub fn arguments()->anyhow::Result<(Self,Option<PathBuf>)>{
        let mut start=Self::default();
        let mut root=None;
        let mut args=std::env::args_os().skip(1);
        while let Some(arg)=args.next(){
            if arg=="--"{
                for file in args{start.path(PathBuf::from(file));}
                break;
            }
            if arg=="--data-dir"{
                let dir=args.next().filter(|a|!a.is_empty()).ok_or_else(||anyhow::anyhow!("Missing folder for --data-dir"))?;
                root=Some(PathBuf::from(dir));continue;
            }
            match arg.to_str(){
                Some("--paused")=>start.paused=true,
                Some("--quick")=>start.route=Some(Area::Chat.at("quick")),
                Some("--wheel")=>start.wheel=true,
                Some(value) if value.starts_with('-')=>{},
                Some(value)=>start.add(value),
                None=>start.path(PathBuf::from(arg)),
            }
        }
        Ok((start,root))
    }
    fn path(&mut self,path:PathBuf){
        if !path.as_os_str().is_empty()&&let Ok(p)=std::path::absolute(path){self.files.push(p);}
    }
    pub fn add(&mut self,value:&str){
        if Path::new(value).is_absolute(){self.path(value.into());}
        else if let Some(route)=Route::from_url(value){self.route.get_or_insert(route);}
        else if let Ok(url)=url::Url::parse(value){
            if url.scheme()=="file"&&url.host_str().is_none_or(|h|h=="localhost")&&url.query().is_none()&&url.fragment().is_none()
                &&let Ok(path)=url.to_file_path(){self.path(path);}
        }else{self.path(value.into());}
    }
    pub fn empty(&self)->bool{self.files.is_empty()&&self.route.is_none()&&!self.paused&&!self.wheel}
    pub fn intent(self)->Intent{
        if !self.files.is_empty(){Intent::Files(self.files)}
        else if self.wheel{Intent::Wheel}
        else{Intent::visit(self.route.or_else(||self.paused.then(||Area::Settings.home())))}
    }
}

pub fn route()->Route{Area::Local.at("files").detail("open")}

#[derive(Default)]
pub struct Incoming{
    rows:Vec<PathBuf>,
    filtered:Vec<usize>,
    info:Vec<FileType>,
    stat:Option<Task<()>>,
    page:usize,
    latest:usize,
    reading:Option<Task<()>>,
    location:Option<usize>,
}

#[derive(Clone,Copy)]
enum Open {Ask,Note,Notebook,Project,Model,Audio,Transcript,Recipe}

enum Loaded {
    Recipe(String),Attach(Vec<Source>),Note(Source),Book(Book),Project(Project),Transcript(crate::voice::Note)
}

use crate::media::ext;
fn title_of(path:&Path)->String{
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}
fn visible(path:&Path)->bool{
    !title_of(path).starts_with('.')&&!cloak_core::is_refused_secret_file(path)
}
fn supports_text(path:&Path)->bool{
    visible(path)&&!title_of(path).to_ascii_lowercase().ends_with(".cloak-model-recipe.json")&&!crate::catalog::is_record(&title_of(path).to_ascii_lowercase())&&((cfg!(target_os="macos")&&crate::media::image(path))||cloak_core::rag::is_allowed_rag_file(path)||
        matches!(ext(path).as_str(),"pdf"|"docx"|"odt"|"rtf"|"log"|"tex"|"srt"|"vtt"))
}

impl Workspace{
    pub fn open_picker(&self,cx:&mut Context<Self>){
        let items=cx.prompt_for_paths(PathPromptOptions{directories:true,files:true,multiple:true,prompt:Some("Open in Cloak".into())});
        let desk=self.desk.clone();
        cx.spawn(async move|weak,cx|{
            match items.await{
                Ok(Ok(Some(paths))) if !paths.is_empty()=>{let _=desk.update(cx,|d,_|d.launch(Intent::Files(paths)));},
                Ok(Ok(_))=>{},
                _=>{let _=weak.update(cx,|s,cx|s.notice("Couldn’t open the picker. Drop files into this window instead.",cx));}
            }
        }).detach();
    }
    pub fn receive_files(&mut self,paths:Vec<PathBuf>,w:&mut Window,cx:&mut Context<Self>){
        if !self.incoming_query.read(cx).value().is_empty(){self.incoming_query.update(cx,|v,cx|v.set_value("",w,cx));}
        let pending=&mut self.incoming;
        let mut known=HashSet::new();
        let mut new=paths.into_iter().filter(|p|known.insert(p.clone())).collect::<Vec<_>>();
        if !new.is_empty(){
            pending.rows.retain(|p|!known.contains(p));
            pending.latest=new.len();
            new.append(&mut pending.rows);pending.rows=new;
            pending.page=0;pending.location=None;
            self.scroll.set_offset(point(px(0.),px(0.)));
        }
        self.file_types(cx);
    }
    fn file_types(&mut self,cx:&mut Context<Self>){
        let query=self.incoming_query.read(cx).value().trim().to_lowercase();
        let pending=&mut self.incoming;
        pending.filtered=pending.rows.iter().enumerate()
            .filter(|(_,p)|query.is_empty()||title_of(p).to_lowercase().contains(&query)).map(|(ix,_)|ix).collect();
        pending.page=pending.page.min(pending.filtered.len().saturating_sub(1)/PAGE);
        let input=pending.page_rows().map(|(_,p)|p.clone()).collect::<Vec<_>>();
        self.incoming.info.clear();
        self.incoming.stat=Some(cx.spawn(async move|weak,cx|{
            let data=smol::unblock(move||input.iter().map(|p|FileType::of(p)).collect()).await;
            let _=weak.update(cx,|s,cx|{s.incoming.info=data;cx.notify();});
        }));
        cx.notify();
    }
    fn forget_files(&mut self,paths:&[PathBuf]){
        let removed=self.incoming.rows[..self.incoming.latest].iter().filter(|p|paths.contains(p)).count();
        self.incoming.latest-=removed;
        self.incoming.rows.retain(|p|!paths.contains(p));
        self.incoming.location=None;
    }
    fn open_selected(&mut self,paths:Vec<PathBuf>,choice:Open,w:&mut Window,cx:&mut Context<Self>){
        let path=paths[0].clone();
        match choice{
            Open::Model=>{
                self.go(Area::Local.at("models"),w,cx);
                self.inspect_path(path,cx);return;
            }
            Open::Audio=>{
                if matches!(&self.desk.read(cx).audio,crate::voice::Audio::Working(_)|crate::voice::Audio::Ready(_)){
                    self.notice("Finish the current recording or review its transcript before opening another.",cx);return;
                }
                self.go(Area::Local.at("voice"),w,cx);
                self.open_audio(path,cx);return;
            }
            _=>{}
        }
        let batch=paths.clone();
        self.incoming.reading=Some(cx.spawn_in(w,async move|weak,cx|{
            let result=smol::unblock(move||->anyhow::Result<Loaded>{
                use crate::chat_view::read_source;
                Ok(match choice{
                    Open::Project=>Loaded::Project(Project::open(path)?),
                    Open::Notebook=>Loaded::Book(Book::read(&path)?),
                    Open::Recipe=>Loaded::Recipe(String::from_utf8(crate::library::source_file(&path,1<<20,&["json"])?)?),
                    Open::Transcript=>Loaded::Transcript(crate::voice::Note::import(&path)?),
                    Open::Note=>Loaded::Note(read_source(&path)?),
                    Open::Ask=>Loaded::Attach(batch.iter().map(|p|read_source(p)).collect::<anyhow::Result<Vec<_>>>()?),
                    _=>unreachable!()
                })
            }).await;
            let _=weak.update_in(cx,|s,w,cx|{
                s.incoming.reading=None;
                cx.notify();
                if s.route!=route()||w.has_active_dialog(cx){return;}
                match result{
                    Ok(Loaded::Attach(sources))=>s.local_files_draft(sources,None,w,cx),
                    Ok(Loaded::Project(p))=>s.local_files_draft(vec![],Some(p),w,cx),
                    Ok(Loaded::Book(b)) if s.desk.read(cx).studio.available()=>{
                        s.forget_files(&paths);
                        s.file_types(cx);
                        s.add_notebook(b,w,cx);
                    }
                    Ok(Loaded::Book(_))=>s.notice("The notebook library isn’t ready. Try again when it opens.",cx),
                    Ok(Loaded::Transcript(note)) if !s.audio_busy(cx)=>{
                        s.desk.update(cx,|d,cx|{d.audio=crate::voice::Audio::Ready(note);cx.notify();});
                        s.go(Area::Local.at("voice"),w,cx);
                    }
                    Ok(Loaded::Transcript(_))=>s.notice("Finish or discard the current transcript before opening another.",cx),
                    Ok(Loaded::Recipe(raw))=>s.recipe_import(raw,w,cx),
                    Ok(Loaded::Note(doc))=>s.note_from_document(doc,w,cx),
                    Err(_)=>s.notice(match choice{
                        Open::Recipe=>"Open a UTF-8 model recipe up to 1 MB.",
                        Open::Transcript=>"Choose UTF-8 SRT or WebVTT captions with valid timestamps.",
                        Open::Project=>"Choose an accessible folder without shortcuts or symbolic links.",
                        Open::Notebook=>"Choose a valid .ipynb, .py or Markdown notebook up to 4 MB.",
                        _ if paths.len()>1=>"One or more documents couldn’t be read. Open them separately. No files were attached.",
                        _=>"Couldn’t read text from this file. Choose a supported document up to 8 MB.",
                    },cx)
                }
            });
        }));
        cx.notify();
    }

    fn local_files_draft(&mut self,sources:Vec<Source>,project:Option<Project>,w:&mut Window,cx:&mut Context<Self>){
        let id=self.desk.update(cx,|d,cx|{
            let id=d.new_chat(cx);
            d.edit_chat(&id,false,cx,|c|{
                c.saved=false;
                c.preferences.separate=true;
                c.sources=sources;
                if project.is_some(){c.mode=Mode::Agent;c.project=project;}
            });
            id
        });
        self.go(Area::Chat.at(id),w,cx);
    }
}

const PAGE:usize=12;
enum FileType{Folder,File(u64),Missing,Indirect,NotSupported}
impl FileType{
    fn of(path:&Path)->Self{
        if !visible(path){return Self::NotSupported;}
        if cloak_core::storage::reject_symlink_path(path).is_err(){return Self::Indirect;}
        let Ok(meta)=std::fs::symlink_metadata(path)else{return Self::Missing;};
        if meta.is_dir(){Self::Folder}
        else if meta.is_file(){Self::File(meta.len())}
        else{Self::NotSupported}
    }
    fn document(&self,path:&Path)->bool{
        matches!(self,Self::File(bytes) if *bytes!=0&&*bytes<=8<<20 && supports_text(path))
    }
}

impl Incoming{
    pub fn filter(w:&mut Window,cx:&mut Context<Workspace>)->Entity<InputState>{
        let field=cx.new(|cx|InputState::new(w,cx).placeholder("Find a filename"));
        cx.subscribe(&field,|s,_,event,cx|if matches!(event,InputEvent::Change){
            s.incoming.page=0;
            s.incoming.location=None;
            s.file_types(cx);
        }).detach();
        field
    }
    fn page_rows(&self)->impl Iterator<Item=(usize,&PathBuf)>{
        self.filtered.iter().skip(self.page*PAGE).take(PAGE).map(|&ix|(ix,&self.rows[ix]))
    }
    pub fn pending(&self)->usize{self.rows.len()}
    pub fn reading(&self)->bool{self.reading.is_some()}
    pub fn leave(&mut self){self.reading=None;}
}
impl Workspace{
    pub fn open_files_page(&self,cx:&Context<Self>)->AnyElement{
        let pending=&self.incoming;
        let busy=pending.reading();
        let page=page_scroll("incoming",&self.scroll,self.narrow,cx);
        let more=button("open-picker","Open…").icon(Glyph::FolderOpen).disabled(busy).on_click(cx.listener(|s,_,_,cx|s.open_picker(cx)));
        let mut body=stack().child(h_flex().w_full().flex_row_dir(cx).flex_wrap().justify_between().gap_2()
            .child(self.link("all-folders","Files & Search",Area::Local.at("files"),cx).icon(chevron(false,cx)).ghost()).child(more))
            .child(title("Open in Cloak"));
        if pending.rows.is_empty(){
            return page.child(body.child(caption("Choose files or drop them into this window. You decide which ones to read or import.",cx))).into_any_element();
        }
        let total=pending.rows.len();
        let len=pending.filtered.len();
        let latest=pending.page_rows().take_while(|(ix,_)|*ix<pending.latest).count();
        let batch=pending.page_rows().take(latest).zip(&pending.info).filter(|((_,path),kind)|kind.document(path)).map(|((_,p),_)|p.clone()).collect::<Vec<_>>();
        let clear=button("clear-open","Clear list").ghost().disabled(busy).on_click(cx.listener(|s,_,w,cx|{
            s.incoming_query.update(cx,|i,cx|i.set_value("",w,cx));
            s.incoming=Incoming::default();cx.notify();
        }));
        if total>1||!self.incoming_query.read(cx).value().is_empty(){
            body=body.child(search("incoming-filter",&self.incoming_query,"Find a filename").disabled(busy));
        }
        let matches=if len==total{count(total,"item","items")}else{format!("{} of {} items",number(len),number(total))};
        let mut summary=panel(cx).child(row(matches,"This list lasts until you close the window. Clearing it leaves the originals in place.",clear,self.narrow,cx));
        if busy{
            summary=summary.child(divider(cx)).child(row("Opening…","",button("cancel-open","Cancel").on_click(cx.listener(|s,_,_,cx|{
                s.incoming.reading=None;cx.notify();
            })),self.narrow,cx));
        }else if batch.len()>1{
            summary=summary.child(divider(cx)).child(row(format!("Ask about {} documents",batch.len()),
                "Attach the latest selection on this page to a temporary local draft. Review it before sending.",
                button("ask-batch","New chat").on_click(cx.listener(move|s,_,w,cx|s.open_selected(batch.clone(),Open::Ask,w,cx))),self.narrow,cx));
        }
        body=body.child(summary);
        if len==0{
            body=body.child(caption("No filenames match. Try another word or clear the search.",cx));
        }
        if len>PAGE{
            let turn=|page:usize|cx.listener(move|s,_,_,cx|{
                s.incoming.page=page;
                s.incoming.location=None;
                s.file_types(cx);
            });
            body=body.child(h_flex().flex_row_dir(cx).gap_2()
                .child(tool("open-prev",chevron(false,cx),"Previous files").disabled(pending.page==0||busy).on_click(turn(pending.page.saturating_sub(1))))
                .child(caption(format!("{} / {}",number(pending.page+1),number(len.div_ceil(PAGE))),cx))
                .child(tool("open-next",chevron(true,cx),"More files").disabled((pending.page+1)*PAGE>=len||busy).on_click(turn(pending.page+1))));
        }
        for (i,(_,path)) in pending.page_rows().enumerate(){
            if i==latest{
                body=body.child(section("Opened earlier"));
            }
            let mut actions=vec![];
            let detail=match pending.info.get(i){
                None=>"Checking file type…".into(),
                Some(FileType::Missing)=>"Couldn’t find this item. Check the location and open it again.".into(),
                Some(FileType::Indirect)=>"Can’t open through this path. Choose the original item directly in a readable folder, outside links or junctions.".into(),
                Some(FileType::NotSupported)=>"Hidden files, keys and special files can’t be opened here.".into(),
                Some(FileType::Folder)=>{
                    actions.push(("Open in Agent",Open::Project));
                    actions.push(("Inspect model",Open::Model));
                    "Agent can read visible project text in this folder and subfolders. Your approval is required before changes are written.".into()
                }
                Some(FileType::File(0))=>"Empty file. Add content to the original and open it again.".into(),
                Some(kind@FileType::File(bytes))=>{
                    let ext=ext(path);
                    let info=if title_of(path).to_ascii_lowercase().ends_with(".cloak-model-recipe.json"){
                        if *bytes<=1<<20{actions.push(("Review recipe",Open::Recipe));"Review the model details and settings before pinning."}
                        else{"Choose a model recipe up to 1 MB."}
                    }else if matches!(ext.as_str(),"gguf"|"safetensors"|"gguf_file")||crate::catalog::is_record(&title_of(path).to_ascii_lowercase()){
                        actions.push(("Inspect model",Open::Model));
                        "Compare model files with the catalog before importing."
                    }else if crate::audio::AUDIO.contains(&ext.as_str()){
                        if *bytes<=crate::audio::BYTES{
                            actions.push(("Transcribe",Open::Audio));
                            "Create a transcript on this device. Review it before saving."
                        }else{"Choose a recording up to 256 MB."}
                    }else{
                        if kind.document(path){
                            actions.push(("Ask locally",Open::Ask));
                            actions.push(("Review note",Open::Note));
                        }
                        if *bytes<=8<<20&&matches!(ext.as_str(),"srt"|"vtt"){
                            actions.insert(0,("Review transcript",Open::Transcript));
                            "Voice Notes preserves caption timing. Review the transcript before saving."
                        }else if *bytes<=4<<20&&matches!(ext.as_str(),"ipynb"|"py"|"md"){
                            actions.push(("Import notebook",Open::Notebook));
                            "Import saves a separate notebook without running code."
                        }else if actions.is_empty(){
                            if *bytes>8<<20{"Use documents up to 8 MB or notebooks up to 4 MB."}
                            else if ext=="ipynb"{"Import a notebook up to 4 MB."}
                            else{"Choose a supported document, notebook, image, model or recording."}
                        }else{"Start a temporary chat or review a copy in Private Inbox."}
                    };
                    let kind=if ext.is_empty()||ext.len()>16||!ext.chars().all(|c|c.is_ascii_alphanumeric()){String::new()}else{format!("{} · ",ext.to_ascii_uppercase())};
                    format!("{kind}{} · {info}",crate::catalog::size(*bytes))
                }
            };
            let mut card=panel(cx).p_3().gap_2();
            let show=pending.location==Some(i);
            let full=path.to_string_lossy().to_string();
            let source=path.clone();
            card=card.child(h_flex().flex_row_dir(cx).w_full().gap_1()
                .child(div().flex_1().min_w_0().text_sm().font_semibold().truncate().text_ellipsis_middle().child(title_of(path)))
                .child(tool(("show-path",i),Glyph::Info,"Show or hide location").selected(show)
                    .on_click(cx.listener(move|s,_,_,cx|{s.incoming.location=(!show).then_some(i);cx.notify();})))
                .child(tool(("remove-open",i),Glyph::X,"Remove from this list").disabled(busy).on_click(cx.listener(move|s,_,_,cx|{
                    s.forget_files(std::slice::from_ref(&source));s.file_types(cx);
                }))))
                .when(show,|r|r.child(caption(full,cx).text_left())).child(caption(detail,cx));
            if !actions.is_empty(){
                card=card.child(h_flex().flex_row_dir(cx).gap_2().flex_wrap().children(actions.into_iter().enumerate().map(|(j,(label,action))|{
                    let path=path.clone();
                    button(format!("open.{i}.{j}"),label).disabled(busy).on_click(cx.listener(move|s,_,w,cx|s.open_selected(vec![path.clone()],action,w,cx)))
                })));
            }
            body=body.child(card);
        }
        page.child(body).into_any_element()
    }
}
