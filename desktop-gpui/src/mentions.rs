use crate::{Workspace,chat::{Conversation,Mode,Source},files::{Files,Origin,Location},ui::*};
use std::{ops::Range,time::Duration};
use unicode_normalization::UnicodeNormalization;

#[derive(PartialEq)]
enum Target { Project(String), Passages(Option<String>,u64) }
impl Target {
    fn of(c:&Conversation,files:&Files)->Option<Self>{
        if c.origin.is_some() || c.deleting {return None;}
        match c.mode {
            Mode::Agent=>c.project.as_ref().filter(|p|p.attached()).map(|p|Self::Project(p.generation.clone())),
            Mode::Ask if c.route.is_none() && !c.running() && files.data.folders.iter().any(|f|files.data.allows(c.scope.as_deref(),&f.generation))=>
                Some(Self::Passages(c.scope.clone(),files.version)),
            _=>None,
        }
    }
}

pub fn hint(chat:&Conversation,files:&Files)->&'static str{
    match Target::of(chat,files){
        Some(Target::Project(_))=>"Ask about this project or type @ to name a file",
        Some(Target::Passages(..))=>"Ask anything or type @ to attach a passage",
        None=>"Ask anything",
    }
}

struct Item { name:SharedString,from:String,source:Option<Source> }

pub struct Menu {
    target:Target,range:Range<usize>,query:String,selected:usize,
    items:Vec<Item>,status:&'static str,paths:Vec<(SharedString,String)>,more:bool,
    _keys:Subscription,loading:Option<Task<()>>,
}

fn token(value:&str,at:usize)->Option<(Range<usize>,String)>{
    let prefix=value.get(..at)?;
    let start=prefix.rfind('@')?;
    if !prefix[..start].chars().next_back().is_none_or(char::is_whitespace)
        || !value[at..].chars().next().is_none_or(|c|c.is_whitespace() || ",.?!;:)]".contains(c)){return None;}
    let query=&prefix[start+1..];
    if query.contains(char::is_whitespace)||query.contains(['"','@']){return None;}
    Some((start..at,query.to_string()))
}

impl Menu {
    pub fn current(&self,c:&Conversation,files:&Files)->bool{Target::of(c,files).as_ref()==Some(&self.target)}

    fn filter_paths(&mut self){
        let term=self.query.nfc().collect::<String>().to_lowercase();
        let mut matches:[Vec<_>;3]=Default::default();
        for (name,path) in &self.paths{
            if path.contains(&term){
                let base=path.rsplit('/').next().unwrap_or_default();
                let rank=if *path==term||base==term{0}else if base.starts_with(&term){1}else{2};
                matches[rank].push(name);
            }
        }
        self.items=matches.into_iter().flatten().map(|name|Item{name:name.clone(),source:None,from:String::new()}).collect();
        self.status=if self.paths.is_empty(){"No files available"}else{"No matching names"};
    }
}

impl Workspace {
    pub fn start_mention(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let input=&self.chat.input;
        let draft=input.update(cx,|i,cx|{
            let at=i.selected_range().start;
            let value=i.value();
            let mut text=if value[..at].chars().next_back().is_some_and(|c|!c.is_whitespace()){" @".to_owned()}else{"@".to_owned()};
            let cursor=at+text.len();
            if value[at..].chars().next().is_some_and(|c|!c.is_whitespace()){text.push(' ');}
            i.focus(w,cx);
            i.set_selections(vec![(at..at,false)],cx);
            i.replace(text,w,cx);
            i.set_selections(vec![(cursor..cursor,false)],cx);
            i.value().to_string()
        });
        self.edit_current(true,cx,|c|c.draft=draft);
        self.suggest(cx);
    }

    pub fn suggest(&mut self,cx:&mut Context<Self>){
        let old=self.chat.mention.take();
        if old.is_some(){cx.notify();}
        let input=self.chat.input.read(cx);
        if input.is_composing() || !input.selected_range().is_empty(){return;}
        let desk=self.desk.read(cx);
        let Some(chat)=desk.chats.items.get(&self.chat.id) else{return};
        let Some((range,query))=token(&chat.draft,input.cursor()) else{return;};
        let Some(target)=Target::of(chat,&desk.files) else{return;};
        if let Some(mut menu)=old.filter(|old|old.target==target && matches!(target,Target::Project(_))){
            menu.query=query;
            menu.range=range;
            menu.selected=0;
            if menu.loading.is_none() {menu.filter_paths();}
            self.chat.mention=Some(menu);
            return;
        }
        let project=matches!(target,Target::Project(_)).then(||chat.project.clone()).flatten();
        let search=project.is_none().then(||desk.files.query(None,chat.scope.as_deref(),query.clone(),0,31,true));
        let focus=input.focus_handle(cx);
        let owner=cx.weak_entity();
        let keys=cx.intercept_keystrokes(move|event,w,cx|{
            let key=&event.keystroke;
            if !focus.is_focused(w)||key.modifiers.modified(){return;}
            let _=owner.update(cx,|s,cx|s.mention_key(key.key.as_str(),w,cx));
        });
        let task=cx.spawn(async move|weak,cx|{
            smol::Timer::after(Duration::from_millis(80)).await;
            let result=smol::unblock(move||match project {
                Some(p)=>p.files().map(|paths|(paths,vec![])),
                None=>search.expect("local passage search")().map(|hits|(vec![],hits)),
            }).await;
            let _=weak.update(cx,|s,cx|{
                let Some(menu)=s.chat.mention.as_mut() else{return;};
                let d=s.desk.read(cx);
                menu.loading=None;
                match result{
                    Ok((paths,_)) if matches!(menu.target,Target::Project(_))=>{menu.paths=paths.into_iter().map(|name|{
                        let term=name.nfc().collect::<String>().to_lowercase();
                        (name.into(),term)
                    }).collect();
                    menu.filter_paths();}
                    Ok((_,hits))=>{
                        menu.status="No matching passages";
                        menu.more=hits.len()>30;
                        for (id,h) in hits.into_iter().take(30) {
                            let Some(folder)=d.files.data.folder(&id) else{continue;};
                            let name=format!("{} · {}",h.relative_path,h.citation);
                            let from=format!("{}  /  {}",folder.name,brief(&h.snippet,135));
                            let origin=Origin{id,location:Some(Location::Passage(h.relative_path,h.citation))};
                            let source=Source{name:name.clone(),origin:Some(origin),text:h.snippet,from_project:None};
                            menu.items.push(Item{name:name.into(),from,source:Some(source)});
                        }
                    }
                    Err(_)=>menu.status="Couldn’t read files",
                }
                cx.notify();
            });
        });
        self.chat.mention=Some(Menu{target,range,query,selected:0,items:vec![],paths:vec![],more:false,status:"Finding files…",_keys:keys,loading:Some(task)});
        cx.notify();
    }

    fn mention_key(&mut self,key:&str,w:&mut Window,cx:&mut Context<Self>){
        let Some(m)=self.chat.mention.as_mut() else{return;};
        let input=self.chat.input.read(cx);
        if input.is_composing(){return;}
        let n=m.items.len();
        if input.cursor()!=m.range.end || !input.selected_range().is_empty(){
            self.chat.mention=None;cx.notify();return;
        }
        match key{
            "escape"=>self.chat.mention=None,
            "up"|"down" if n>0=>m.selected=(m.selected+if key=="up"{n-1}else{1})%n,
            "tab"|"enter" if n>0=>{let ix=m.selected;self.choose_mention(ix,w,cx);}
            "enter" if m.loading.is_some()=>{}
            "left"|"right"|"home"|"end"|"tab"|"up"|"down"=>{self.chat.mention=None;cx.notify();return;}
            _=>return,
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }

    fn choose_mention(&mut self,ix:usize,w:&mut Window,cx:&mut Context<Self>){
        let Some(mut menu)=self.chat.mention.take() else{return;};
        cx.notify();
        let d=self.desk.read(cx);
        let Some(chat)=d.chats.items.get(&self.chat.id).filter(|c|menu.current(c,&d.files)) else{return;};
        let input=self.chat.input.read(cx);
        if ix>=menu.items.len() || input.value().as_ref()!=chat.draft || token(&chat.draft,input.cursor())!=Some((menu.range.clone(),menu.query)){return;}
        let item=menu.items.swap_remove(ix);
        let mut text=String::new();
        if item.source.is_none(){
            text.push('@');
            if item.name.chars().all(|c|c.is_alphanumeric()||"-_./".contains(c)) {text.push_str(&item.name);}
            else{text.push_str(&serde_json::to_string(item.name.as_ref()).expect("file name"));}
            if menu.range.end==chat.draft.len(){text.push(' ');}
        }else if chat.draft[menu.range.end..].starts_with(' ') && (menu.range.start==0||chat.draft[..menu.range.start].ends_with(' ')){
            menu.range.end+=1;
        }
        let draft=self.chat.input.update(cx,|input,cx|{
            input.set_selections(vec![(menu.range,false)],cx);
            input.replace(text,w,cx);
            input.focus(w,cx);
            input.value().to_string()
        });
        self.edit_current(false,cx,move |c|{
            if let Some(src)=item.source && !c.sources.iter().any(|f|f.origin==src.origin && f.text==src.text){c.sources.push(src);}
            c.draft=draft;
        });
    }
}
impl Workspace {
    pub fn mention_panel(&self,cx:&Context<Self>)->Option<Div>{
        let menu=self.chat.mention.as_ref()?;
        let project=matches!(menu.target,Target::Project(_));
        let mut body=v_flex().absolute().bottom(relative(1.)).left_0().right_0().p(px(6.)).gap(px(2.))
            .bg(cx.theme().background).border_1().border_color(cx.theme().border).rounded(px(13.)).shadow_lg().occlude()
            .on_mouse_down_out(cx.listener(|s,_,_,cx|{s.chat.mention=None;cx.notify();}));
        let n=menu.items.len();
        let heading=if n==0{menu.status}else if project{"Name a file"}else{"Attach a passage"};
        body=body.child(h_flex().gap_1().px(px(5.)).when_else(n>1&&self.narrow,|r|r.child(icon(if project{Glyph::FileText}else{Glyph::Paperclip}).text_color(cx.theme().muted_foreground)),|r|r.child(caption(heading,cx).flex_1().min_w_0().truncate()))
            .when(n>1,|r|r.child(tool("mention-prev",Glyph::ChevronUp,"Previous suggestion").on_click(cx.listener(|s,_,w,cx|s.mention_key("up",w,cx))))
                .child(if self.narrow && n>=100{
                    v_flex().min_w_0().items_center().child(caption(number(menu.selected+1),cx).truncate())
                        .child(caption(format!("of {}",number(n)),cx).truncate())
                }else{
                    caption(format!("{} / {}{}",number(menu.selected+1),number(n),if menu.more{"+"}else{""}),cx).truncate().min_w_0()
                })
                .child(tool("mention-next",Glyph::ChevronDown,"Next suggestion").on_click(cx.listener(|s,_,w,cx|s.mention_key("down",w,cx)))))
            .when(n>0&&!self.narrow,|r|r.child(caption("Tab to add",cx).ml_2()))
            .child(tool("dismiss-mentions",Glyph::X,"Close suggestions").on_click(cx.listener(|s,_,w,cx|{
                s.chat.mention=None;s.chat.input.update(cx,|i,cx|i.focus(w,cx));cx.notify();
            }))));
        let rows=if self.short{1}else if project{4}else{3};
        let offset=menu.selected.saturating_sub(rows/2).min(n.saturating_sub(rows));
        for (ix,item) in menu.items.iter().enumerate().skip(offset).take(rows){
            let selected=ix==menu.selected;
            let label=if project{item.name.to_string()}else{format!("{} · {}",item.name,item.from)};
            let mut name=item.name.clone();
            if self.narrow && n>1{
                let other=&menu.items[if ix==0{1}else{ix-1}].name;
                let common=item.name.chars().zip(other.chars()).take_while(|(a,b)|a==b).map(|(a,_)|a.len_utf8()).sum::<usize>();
                if let Some(at)=item.name[..common].rfind([' ','/']) && at>7 && item.name.len()>at+1{
                    name=format!("…{}", &item.name[at+1..]).into();
                }
            }
            let mut text=v_flex().flex_1().min_w_0().items_start()
                .child(div().w_full().text_sm().truncate().text_ellipsis_middle().child(name));
            if !project && !self.short {text=text.child(caption(item.from.clone(),cx).w_full().truncate());}
            body=body.child(Button::new(("mention",ix)).ghost().w_full().h_auto().px(px(7.)).py(px(6.)).rounded(px(7.))
                .aria_selected(selected).accessibility_label(label.clone()).tooltip(label)
                .when(selected,|b|b.bg(cx.theme().sidebar))
                .child(h_flex().flex_row_dir(cx).w_full().gap_2().child(icon(if project{Glyph::FileText}else{Glyph::Paperclip})).child(text)
                    .when(selected&&!self.short,|r|r.child(icon(Glyph::CornerDownLeft).text_color(cx.theme().link))))
                .on_click(cx.listener(move|s,_,w,cx|s.choose_mention(ix,w,cx))));
        }
        Some(body)
    }
}
