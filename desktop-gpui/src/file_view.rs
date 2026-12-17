use crate::{Area,Workspace,chat::Source,files::*,profile::SaveState,project::Project,ui::*};
use std::time::Duration;
use gpui_kit::base::SelectableText;

const PAGE:usize=10;

pub fn excerpt(text:&str,query:&str,limit:usize)->String {
    let body=text.strip_prefix("---\n").and_then(|s|s.split_once("\n---\n")).map(|(_,rest)|rest).filter(|s|!s.trim().is_empty()).unwrap_or(text);
    let terms=cloak_core::rag::extract_safe_query_terms(query);
    let sample=cloak_core::rag::make_focused_snippet(body.trim_start_matches('#').trim(),&terms,limit);
    brief(&sample,limit+6)
}


pub struct FileView {
    pub field:Entity<InputState>,
    pub project_filter:Entity<InputState>,
    pub project_page:usize,
    version:u64,
    ticket:u64,
    start:usize,
    pub scope:Option<String>,
    pub project:Option<String>,
    pub hits:Option<anyhow::Result<Page>>,
    pub selected:Vec<Source>,
    pub target:Option<String>,
    expanded:Option<usize>,
}

impl FileView {
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self {
        let field=cx.new(|cx|InputState::new(w,cx).placeholder("Search files"));
        let project_filter=cx.new(|cx|InputState::new(w,cx).placeholder("Find project"));
        cx.subscribe(&project_filter,|s,_,e,cx|if matches!(e,InputEvent::Change){s.file_view.project_page=0;cx.notify();}).detach();
        cx.subscribe_in(&field,w,|s,_,e,_,cx|{
            if matches!(e,InputEvent::Change) {s.query_files(0,cx);}
        }).detach();
        Self{field,project_filter,project_page:0,version:0,ticket:0,start:0,scope:None,project:None,hits:None,selected:vec![],target:None,expanded:None}
    }
}

impl Workspace {
    pub fn sync_files(&mut self,cx:&mut Context<Self>){
        let files=&self.desk.read(cx).files;
        let v=&mut self.file_view;
        if v.version==files.version{return;}
        v.version=files.version;
        v.selected.retain(|s|s.origin.as_ref().is_none_or(|o|files.data.allows(v.project.as_deref(),&o.id)));
        if v.scope.as_ref().is_some_and(|s|!files.data.allows(v.project.as_deref(),s)){v.scope=None;}
        if v.project.as_ref().is_some_and(|s|!files.data.projects.iter().any(|p|p.id.to_string()==*s)){
            v.scope=None;v.selected.clear();v.target=None;
        }
        v.hits=None;
        v.ticket+=1;
        if self.route==Area::Local.at("files"){self.query_files(0,cx);}
    }

    pub fn query_files(&mut self,start:usize,cx:&mut Context<Self>){
        let v=&mut self.file_view;
        v.expanded=None;
        v.start=start;
        v.ticket+=1;
        let ticket=v.ticket;
        v.hits=None;
        let text=v.field.read(cx).value().trim().to_string();
        let search=self.desk.read(cx).files.query(v.scope.as_deref(),v.project.as_deref(),text,start,PAGE+1,true);
        cx.spawn(async move|weak,cx|{
            smol::Timer::after(Duration::from_millis(90)).await;
            if !weak.read_with(cx,|s,_|s.file_view.ticket==ticket).unwrap_or(false){return;}
            let hits=smol::unblock(search).await;
            let _=weak.update(cx,|s,cx|{
                if s.file_view.ticket==ticket {
                    s.file_view.hits=Some(hits);
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub fn add_folder(&self,sample:bool,cx:&mut Context<Self>){
        let root=self.desk.read(cx).host.root.clone();
        let picker=(!sample).then(||cx.prompt_for_paths(PathPromptOptions{files:false,directories:true,multiple:false,prompt:Some("Allow search".into())}));
        cx.spawn(async move|weak,cx|{
            let path=if let Some(picker)=picker {
                let Ok(Ok(Some(mut paths)))=picker.await else{return;};
                let Some(path)=paths.pop() else{return;};
                Some(path)
            }else{None};
            let result=smol::unblock(move||match path {Some(p)=>Project::open(p),None=>Project::sample(&root)}).await;
            let _=weak.update(cx,|s,cx|{
                let Ok(mut f)=result else {s.notice("Choose a readable folder without shortcuts or links.",cx);return;};
                f.read_only=true;
                let indexes=&s.desk.read(cx).files.data;
                if indexes.folders.iter().any(|p|p.identity==f.identity||p.path==f.path){
                    s.notice("This location is already in Files & Search. Refresh or remove the original folder first.",cx);
                    return;
                }
                let id=f.generation.clone();
                s.desk.update(cx,|d,cx|{
                    d.change_files(cx,|c|c.folders.push(f));
                    d.refresh_folder(&id,cx);
                });
            });
        }).detach();
    }

    pub fn local_draft(&mut self,prompt:String,sources:Vec<Source>,w:&mut Window,cx:&mut Context<Self>){
        let id=self.desk.update(cx,|d,cx|{
            let id=d.new_chat(cx);
            d.edit_chat(&id,false,cx,|c|{c.draft=prompt;c.sources=sources;});
            id
        });
        self.go(Area::Chat.at(id),w,cx);
        self.chat.input.update(cx,|i,cx|i.focus(w,cx));
    }

    fn ask_sources(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let v=&mut self.file_view;
        let mut sources=std::mem::take(&mut v.selected);
        let passages=sources.len();
        let data=&self.desk.read(cx).files.data;
        if let Some(project)=v.project.as_ref().and_then(|k|data.projects.iter().find(|p|p.id.to_string()==*k))
            && let Some(text)=project.local_context_block(){
            sources.push(Source{origin:Some(Origin{id:note_key(project),location:None}),name:format!("{} · Notes",project.name),text,from_project:None});
        }
        if sources.is_empty() || sources.iter().any(|s|s.origin.as_ref().is_some_and(|o|!data.allows(v.project.as_deref(),&o.id))){
            self.notice("Choose the sources again. Access changed.",cx);return;
        }
        if let Some(id)=v.target.take(){
            let available=self.desk.read(cx).chats.items.get(&id).is_some_and(|c|!c.deleting && !c.running() && !c.committing());
            if !available{sources.truncate(passages);v.selected=sources;self.notice("That chat is unavailable. Start a new chat or try again.",cx);return;}
            self.desk.update(cx,|d,cx|d.edit_chat(&id,false,cx,|c|{
                for source in sources {
                    if !c.sources.iter().any(|s|s.origin==source.origin && s.text==source.text){c.sources.push(source);}
                }
            }));
            self.go(Area::Chat.at(id),w,cx);
            self.chat.input.update(cx,|i,cx|i.focus(w,cx));
        }else{
            let scope=v.project.clone();
            self.local_draft(String::new(),sources,w,cx);
            if scope.is_some(){self.edit_current(false,cx,|c|c.scope=scope);}
        }
    }
    pub fn library_header(&self,name:&'static str,state:SaveState,cx:&Context<Self>,
        open:fn(&mut crate::Desk,&mut Context<crate::Desk>),save:fn(&mut crate::Desk,&mut Context<crate::Desk>))->Div{
        let body=stack().child(title(name));
        let (label,why,act)=match state{
            SaveState::Failed(why)=>("Changes haven’t been saved",why,save),
            SaveState::Unavailable(why)=>("Couldn’t open saved data",why,open),
            SaveState::Loading=>return body.child(caption("Opening saved data…",cx)),
            SaveState::Saving=>return body.child(caption("Saving changes…",cx)),
            SaveState::Ready=>return body,
        };
        body.child(panel(cx).child(row(label,why,button("retry-library","Retry")
            .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{act(d,cx);cx.notify();}))),self.narrow,cx)))
    }

    pub fn collection_header(&self,name:&'static str,cx:&Context<Self>)->Div{
        self.library_header(name,self.desk.read(cx).files.state,cx,
            |d,cx|{d.files.state=SaveState::Loading;crate::Desk::load_files(&d.archive,cx);},
            crate::Desk::persist_files)
    }

    pub fn files_page(&self,cx:&Context<Self>)->AnyElement{
        let files=&self.desk.read(cx).files;
        let v=&self.file_view;
        let project=v.project.as_ref().and_then(|id|files.data.projects.iter().find(|p|p.id.to_string()==*id));
        let ready=files.state.available();
        let folders=files.data.folders.iter().filter(|p|project.is_none_or(|q|q.approved_folders.contains(&p.generation))).collect::<Vec<_>>();
        let mut body=self.collection_header("Files & Search",cx);
        let n=self.incoming.pending();
        body=body.child(h_flex().flex_row_dir(cx).gap_2().flex_wrap()
            .child(button("files-open","Open…").icon(Glyph::FolderOpen).on_click(cx.listener(|s,_,_,cx|s.open_picker(cx))))
            .when(n>0,|r|r.child(self.link("files-pending",format!("Review {}",count(n,"item","items")),crate::opening::route(),cx))));
        if v.project.is_some() && project.is_none() {
            return page_scroll("files",&self.scroll,self.narrow,cx).child(body.child(panel(cx).child(row("Project no longer available","",
                button("reset-filter","All folders").on_click(cx.listener(|s,_,w,cx|{s.file_view.project=None;
                    s.file_view.field.update(cx,|f,cx|f.set_value("",w,cx));s.query_files(0,cx);})),self.narrow,cx)))).into_any_element();
        }
        if let Some(project)=project {
            body=body.child(panel(cx).child(row(project.name.clone(),if project.local_notes.is_empty(){"Only this project’s folders"}else{"Project notes will be attached to the selected passages."},
                button("end-filter","All folders").disabled(v.target.is_some()).on_click(cx.listener(|s,_,_,cx|{
                    s.file_view.project=None;s.file_view.scope=None;s.file_view.selected.clear();s.query_files(0,cx);
                })),self.narrow,cx)));
        }
        if !folders.is_empty(){
            let mut toolbar=h_flex().gap_1().flex_wrap().w_full();
            if folders.len()>1 || v.scope.is_some(){
                toolbar=toolbar.child(button("file-any","All").ghost().selected(v.scope.is_none()).on_click(cx.listener(|s,_,_,cx|{
                    s.file_view.scope=None;s.query_files(0,cx);
                })));
            }
            for (i,folder) in folders.iter().enumerate(){
                let key=folder.generation.clone();
                let label=match files.indexes.get(&key){
                    Some(Index::Ready(summary,_))=>format!("{} · {}",middle(&folder.name,if self.narrow{13}else{24}),count(summary.file_count,"file","files")),
                    Some(Index::Failed(_))=>format!("{} · Offline",middle(&folder.name,10)),
                    _=>format!("{} · Reading…",middle(&folder.name,10))
                };
                toolbar=toolbar.child(button(("folder",i),label).max_w_full().ghost().icon(Glyph::FolderOpen)
                    .tooltip(folder.path.display().to_string()).selected(v.scope.as_ref()==Some(&key)||folders.len()==1)
                    .on_click(cx.listener(move|s,_,_,cx|{s.file_view.scope=Some(key.clone());s.query_files(0,cx);})));
            }
            body=body.child(v_flex().w_full().gap_2()
                .child(search("find-passage",&v.field,"Search approved folders"))
                .child(toolbar));
        }
        if v.target.is_some() || !v.selected.is_empty(){
            let mut selected=panel(cx).p_3().gap_1();
            if let Some(id)=&v.target {
                let target=self.desk.read(cx).chats.items.get(id).map_or_else(||"Chat closed".into(),|c|c.title());
                selected=selected.child(caption(format!("Attach to {}",brief(&target,58)),cx));
            }
            for (i,s) in v.selected.iter().enumerate(){
                selected=selected.child(h_flex().w_full().min_w_0().gap_2()
                    .child(div().flex_1().text_sm().min_w_0().child(format!("[{}] {}",i+1,s.name)))
                    .child(tool(("unselect",i),Glyph::X,"Remove passage").on_click(cx.listener(move|s,_,_,cx|{
                        if i<s.file_view.selected.len(){s.file_view.selected.remove(i);cx.notify();}
                    }))));
            }
            body=body.child(selected.child(h_flex().gap_1().flex_wrap()
                .child(button("ask-selected",if v.target.is_some(){"Attach"}else{"Ask in Chat"}).primary().disabled(v.selected.is_empty())
                    .on_click(cx.listener(|s,_,w,cx|s.ask_sources(w,cx))))
                .child(button("clear-selected",if v.target.is_some(){"Cancel"}else{"Clear"}).ghost().on_click(cx.listener(|s,_,w,cx|{
                    s.file_view.selected.clear();
                    if let Some(id)=s.file_view.target.take() && s.desk.read(cx).chats.items.contains_key(&id) {s.go(Area::Chat.at(id),w,cx);}
                    cx.notify();
                })))));
        }
        if ready {
            let mut tools=h_flex().flex_wrap().gap_2();
            if project.is_none(){
                tools=tools.child(button("allow-folder","Add folder").icon(Glyph::Plus).when(folders.is_empty(),|b|b.primary()).on_click(cx.listener(|s,_,_,cx|s.add_folder(false,cx))));
                if folders.is_empty(){
                    body=body.child(panel(cx).p_4().gap_2().child(icon(Glyph::Files).size(px(28.)))
                        .child(section("Find a passage and ask about it"))
                        .child(div().text_sm().child("Search text, Markdown, code and PDFs. Choose the lines or pages to attach to a local conversation."))
                        .child(caption("Folder access is read-only and continues until you remove it. Cloak rebuilds the index in memory when it opens.",cx)));
                    tools=tools.child(button("sample-folder","Try a sample").on_click(cx.listener(|s,_,_,cx|s.add_folder(true,cx))));
                }
            }else if folders.is_empty(){
                body=body.child(caption("This project has no folders. Edit the project to choose some.",cx));
                tools=tools.child(self.link("project-list","Projects",Area::Local.at("projects"),cx));
            }
            if !folders.is_empty(){
                let scope=v.scope.clone();
                let ids=folders.iter().filter(|p|scope.as_ref().is_none_or(|key|p.generation==*key)).map(|p|p.generation.clone()).collect::<Vec<_>>();
                tools=tools.child(button("refresh-folders","Refresh").ghost().on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{
                    for id in &ids {d.refresh_folder(id,cx);}
                }))));
            }
            body=body.child(tools.child(self.link("manage-folders","Access",Area::Local.at("access"),cx).ghost().icon(Glyph::LockKeyhole)));
        }
        if !folders.is_empty(){
            let reading=folders.iter().any(|p|matches!(files.indexes.get(&p.generation),Some(Index::Reading(_))));
            let failed=folders.iter().any(|p|matches!(files.indexes.get(&p.generation),Some(Index::Failed(_))));
            if failed {body=body.child(caption("Some folders are offline. See Local Access to reconnect.",cx));}
            match &v.hits {
                None=>body=body.child(caption("Searching…",cx)),
                Some(Err(_))=>body=body.child(caption("Couldn’t search these folders. Try refreshing.",cx)),
                Some(Ok(rows)) if rows.is_empty()=>body=body.child(caption(if reading {"Reading local files…"}else if !v.field.read(cx).value().trim().is_empty(){"No matches. Try a word from the text or filename."}else{"No readable passages. Choose a folder with text or PDFs up to 2 MB each."},cx)),
                Some(Ok(rows))=>{
                    body=body.child(self.passages(rows,cx));
                    let start=v.start;
                    if start>0 || rows.len()>PAGE {
                        body=body.child(h_flex().gap_2().flex_wrap()
                            .child(button("prev-page","Previous").disabled(start==0).on_click(cx.listener(move|s,_,_,cx|{s.query_files(start.saturating_sub(PAGE),cx);s.scroll.set_offset(point(px(0.),px(0.)));})))
                            .child(caption(format!("{}–{}",start+1,start+rows.len().min(PAGE)),cx))
                            .child(button("next-page","Next").disabled(rows.len()<=PAGE).on_click(cx.listener(move|s,_,_,cx|{s.query_files(start+PAGE,cx);s.scroll.set_offset(point(px(0.),px(0.)));}))));
                    }
                }
            }
        }
        page_scroll("files",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }
fn passages(&self,rows:&Page,cx:&Context<Self>)->Div{
        let v=&self.file_view;
        let mut list=panel(cx);
        for (ix,(folder,hit)) in rows.iter().take(PAGE).enumerate(){
            let Some(p)=self.desk.read(cx).files.data.folder(folder) else{continue;};
            let origin=Origin{id:folder.clone(),location:Some(crate::files::Location::Passage(hit.relative_path.clone(),hit.citation.clone()))};
            let name=format!("{} · {}",hit.relative_path,hit.citation);
            let selected=v.selected.iter().any(|s|s.origin.as_ref()==Some(&origin) && s.text==hit.snippet);
            let expanded=v.expanded==Some(ix);
            let mut meta=format!("{}  /  {name}",middle(&p.name,if self.narrow{22}else{48}));
            if !hit.tags.is_empty(){meta.push_str(&format!("  ·  #{}",hit.tags.join("  #")));}
            let mut item=v_flex().gap_1().w_full().min_w_0().px_4().py_3()
                .child(section(hit.title.as_ref().unwrap_or(&hit.relative_path).clone()))
                .child(caption(meta,cx));
            let ticket=v.ticket;
            if expanded {
                item=item.child(div().w_full().text_sm().line_height(rems(1.4)).child(SelectableText::new(("passage",ix),hit.snippet.clone())));
            }else{
                item=item.child(div().w_full().text_sm().line_height(rems(1.32)).child(excerpt(&hit.snippet,&v.field.read(cx).value(),if self.narrow {115}else{245})));
            }
            let size=hit.snippet.len();
            item=item.child(h_flex().gap_2().pt_1().flex_wrap()
                .child(button(("add-hit",ix),if selected{"Selected"}else{"Select"}).icon(if selected {Glyph::Check}else{Glyph::Plus}).selected(selected)
                    .on_click(cx.listener(move|s,_,_,cx|{
                        let v=&mut s.file_view;
                        if ticket!=v.ticket{return;}
                        let Some(Ok(hits))=&v.hits else{return;};
                        if let Some((_,hit))=hits.get(ix){
                            if selected {v.selected.retain(|f|f.origin.as_ref()!=Some(&origin)||f.text!=hit.snippet);}
                            else {v.selected.push(Source{origin:Some(origin.clone()),text:hit.snippet.clone(),name:name.clone(),from_project:None});}
                            cx.notify();
                        }
                    })))
                .child(button(("expand-hit",ix),if expanded{"Collapse"}else{"Preview"}).ghost().on_click(cx.listener(move|s,_,_,cx|{
                    s.file_view.expanded=(!expanded).then_some(ix);cx.notify();
                })))
                .when(expanded,|r|r.child(caption(count(size,"byte","bytes"),cx))));
            if ix>0 {list=list.child(divider(cx));}
            list=list.child(item);
        }
        list
    }
}
impl Workspace {
    pub fn access_page(&self,cx:&Context<Self>)->AnyElement {
        let d=self.desk.read(cx);
        let mut body=self.collection_header("Local Access",cx)
            .child(section("Read-only folders"))
            .child(caption("Search can read these folders each time Cloak opens. Removing one clears its passages from search and chats, and stops replies using them. Earlier answers and original files stay in place.",cx));
        let mut granted=panel(cx);
        let files=&d.files;
        for (ix,folder) in files.data.folders.iter().enumerate(){
            let id=&folder.generation;
            let state=files.indexes.get(id);
            let (detail,busy)=match state{
                Some(Index::Ready(total,_))=>(format!("{} · {} · {} · {}",count(total.file_count,"file","files"),count(total.chunk_count,"passage","passages"),
                    count(total.tag_count,"tag","tags"),count(total.wikilink_count,"link","links")),false),
                Some(Index::Failed(e))=>(e.clone(),false),
                _=>("Reading…".into(),true),
            };
            let (refresh,remove,search)=(id.clone(),id.clone(),id.clone());
            if ix!=0 {granted=granted.child(divider(cx));}
            granted=granted.child(v_flex().w_full().min_w_0().p_4().gap_1()
                .child(section(folder.name.clone()))
                .child(caption(folder.path.display().to_string(),cx)).child(caption(detail,cx))
                .child(h_flex().flex_wrap().gap_2().mt_1()
                    .child(button(("file-jump",ix),"Search").on_click(cx.listener(move|s,_,w,cx|{
                        s.file_view.scope=Some(search.clone());
                        s.file_view.project=None;s.file_view.target=None;s.file_view.selected.clear();
                        s.query_files(0,cx);s.go(Area::Local.at("files"),w,cx);s.find(w,cx);
                    })))
                    .child(button(("file-refresh",ix),"Refresh").ghost().disabled(busy)
                        .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.refresh_folder(&refresh,cx)))))
                    .child(button(("file-remove",ix),"Remove access").ghost().text_color(cx.theme().danger)
                        .on_click(cx.listener(move|s,_,_,cx|{
                            s.desk.update(cx,|d,cx|d.change_files(cx,|data|{
                                data.remove_folder(&remove);
                            }));
                            s.notice("Folder removed from search. Original files are unchanged.",cx);
                        })))));
        }
        if !files.data.folders.is_empty(){granted=granted.child(divider(cx));}
        let label=if !files.state.available(){"Folder list unavailable"}else if files.data.folders.is_empty(){"No folders connected"}else{"Search settings"};
        body=body.child(granted.child(row(label,"Cloak skips hidden files and links. Supported files up to 2 MB each, up to 4,000 files per folder.",
            self.link("files-settings","Files & Search",Area::Local.at("files"),cx),self.narrow,cx)));
        body=body.child(section("Agent access")).child(caption("Each chat needs its own folder. Disconnecting also stops the current reply. Reopening the app pauses every Agent folder.",cx));
        let mut agents=panel(cx);
        let mut n=0usize;
        for c in d.chats.sorted("") {
            let Some(p)=c.project.as_ref().filter(|p|p.attached()) else {continue;};
            let id=c.id.clone();
            let permission=if c.mode!=crate::chat::Mode::Agent {"Paused in Ask"}else if p.read_only{"Read only"}else{"Changes need approval"};
            if n>0 {agents=agents.child(divider(cx));}
            let generation=p.generation.clone();
            agents=agents.child(row(brief(&c.title(),72),format!("{} · {permission}",p.path.display()),h_flex().flex_wrap().gap_1()
                .child(self.link(("open-chat",n),"Open",Area::Chat.at(&c.id),cx))
                .child(button(("revoke",n),"Disconnect").disabled(c.committing()).on_click(cx.listener(move |s,_,_,cx|s.desk.update(cx,|d,cx|{
                    if d.chats.items.get(&id).is_some_and(|c|!c.committing()&&c.project.as_ref().is_some_and(|p|p.generation==generation)){
                        d.stop_chat(&id,cx);
                        d.edit_chat(&id,false,cx,|c|{c.project=None;c.mode=crate::chat::Mode::Ask;});
                    }
                })))),self.narrow,cx));
            n+=1;
        }
        if n==0{agents=agents.child(row("No active Agent folders","",self.link("access-chat","New chat",Area::Chat.home(),cx),self.narrow,cx));}
        body=body.child(agents).child(section("Saved on this device"))
            .child(panel(cx)
                .child(row("AI Profile",if d.profile.state.available(){count(d.profile.items.len(),"item","items")}else{"Unavailable".into()},self.link("access-profile","Manage",Area::Local.at("profile"),cx),self.narrow,cx))
                .child(divider(cx))
                .child(row("Memory & Projects",if files.state.available(){count(files.data.projects.len(),"project","projects")}else{"Unavailable".into()},self.link("access-projects","Review",Area::Local.at("projects"),cx),self.narrow,cx))
                .child(divider(cx))
                .child(row("Chat history",if d.chats.loading(){"Opening…".into()}else if d.chats.failed()!=0{"Incomplete".into()}else{count(d.chats.items.values().filter(|c|c.saved && c.started()).count(),"saved chat","saved chats")},self.link("access-history","Chats",Area::Chat.home(),cx),self.narrow,cx)));
        page_scroll("local-access",&self.scroll,self.narrow,cx).child(body).into_any_element()
    }

    pub fn attach_from_search(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let scope=self.desk.read(cx).chats.items.get(&self.chat.id).and_then(|c|c.scope.clone());
        if scope.as_ref().is_some_and(|id|!self.desk.read(cx).files.data.projects.iter().any(|p|p.id.to_string()==*id)){
            self.notice("This project was removed. Start a new chat to choose other folders.",cx);return;
        }
        self.file_view.target=Some(self.chat.id.clone());
        self.file_view.selected.clear();
        self.file_view.project=scope;
        self.file_view.scope=None;
        self.query_files(0,cx);
        self.go(Area::Local.at("files"),w,cx);
        self.find(w,cx);
    }
}
impl Workspace {
    pub fn preview_citation(&self,turn:String,i:usize,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let chat=self.chat.id.clone();
        w.open_dialog(cx,move|dialog,w,cx|{
            let d=desk.read(cx);
            let source=d.chats.items.get(&chat).and_then(|c|c.turns.iter().find(|t|t.id==turn)).filter(|t|!t.preferences.withdrawn)
                .and_then(|t|t.sources.get(i)).filter(|f|f.origin.as_ref().is_some_and(|o|d.files.data.valid(&o.id)));
            let mut dialog=dialog.title(dialog_heading(format!("Source [{}]",i+1))).w((w.viewport_size().width-px(22.)).min(px(680.))).p(px(15.));
            if let Some(f)=source{
                let folder=f.origin.as_ref().and_then(|o|d.files.data.folder(&o.id));
                dialog=dialog.child(sheet("quote-reader",w).child(v_flex().gap_2()
                    .child(section(f.name.clone()))
                    .when_some(folder,|v,p|v.child(caption(p.path.display().to_string(),cx)))
                    .child(div().w_full().text_sm().line_height(rems(1.35)).child(SelectableText::new("text",f.text.clone())))
                    .child(caption("Snapshot from this conversation.",cx))));
            }else{dialog=dialog.child(caption("This source is no longer available.",cx));}
            dialog.child(button("quote-close","Done").on_click(|_,w,cx|w.close_dialog(cx)))
        });
    }
}
