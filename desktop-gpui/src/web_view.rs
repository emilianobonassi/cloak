use crate::{Area,Workspace,ui::*,websites::{From,Import,Page}};
use cloak_core::security_profile::SecurityProfile;
use gpui_kit::component::input::{Textarea,TextareaState};
use std::cell::Cell;

pub struct WebView {
    input:Entity<InputState>,
    related:bool,
    expanded:Option<String>,
    saved:Browse
}
impl WebView {
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let input=cx.new(|cx|InputState::new(w,cx).placeholder("https://example.org/article"));
        cx.subscribe(&input,|s,_,event,cx|if matches!(event,InputEvent::PressEnter{..}){s.preview_url(cx);}).detach();
        Self{input,related:false,expanded:None,saved:Browse::new(w,cx)}
    }
}

impl Workspace {
fn web_reader(&self,page:&Page,cx:&Context<Self>)->Div{
    let size=page.text.chars().count();
    panel(cx).p_4().gap_2().child(section(page.title.clone()))
        .child(caption(format!("{} · {}",page.url,count(size,"character","characters")),cx))
        .child(divider(cx))
        .child(self.text_sections(&page.id,&page.text,cx))
}
    pub fn websites(&self,cx:&Context<Self>)->AnyElement{
        let d=self.desk.read(cx);
        let page=page_scroll("websites",&self.scroll,self.narrow,cx);
        let mut body=self.collection_header("Websites",cx);
        if !d.files.state.available(){return page.child(body).into_any_element();}
        let pages=&d.files.data.pages;
        if let Some(id)=&self.route.detail{
            body=body.child(h_flex().child(self.link("all-pages","Saved pages",Area::Local.at("websites"),cx).ghost().icon(Glyph::ChevronLeft)));
            let Some(item)=pages.iter().find(|p|p.id==*id) else{return page.child(body.child(caption("This page was removed.",cx))).into_any_element();};
            let (attach,remove,save)=(id.clone(),id.clone(),id.clone());
            body=body.child(h_flex().gap_2().flex_wrap()
                .child(button("page-ask","Ask in Chat").primary().on_click(cx.listener(move|s,_,w,cx|{
                    if let Some(item)=s.saved_page(&attach,cx){s.local_draft(String::new(),vec![item.source()],w,cx);}
                })))
                .child(button("page-export","Save as…").on_click(cx.listener(move|s,_,_,cx|{
                    if let Some(item)=s.saved_page(&save,cx){s.save_export(&cloak_core::safe_library_slug(&item.title).replace(".md",".txt"),format!("{}\n{}\n\n{}",item.title,item.url,item.text).into_bytes(),cx);}
                })))
                .child(tool("delete-page",Glyph::Trash,"Delete saved page").on_click(cx.listener(move|s,_,w,cx|s.delete_page(&remove,w,cx)))));
            let related=pages.iter().filter(|p|item.links.contains(&p.url)).take(8).collect::<Vec<_>>();
            if !related.is_empty(){
                let open=self.web.expanded.as_ref()==Some(id);
                let id=id.clone();
                body=body.child(h_flex().child(button("web-links",format!("Related · {}",related.len())).ghost().icon(if open{Glyph::ChevronDown}else{Glyph::ChevronRight})
                    .on_click(cx.listener(move|s,_,_,cx|{s.web.expanded=if open{None}else{Some(id.clone())};cx.notify();}))));
                if open{body=body.child(panel(cx).children(related.into_iter().enumerate().map(|(i,p)|
                    action_row(("saved-link",i),Glyph::Globe,p.title.clone(),p.url.clone(),cx).on_click(cx.listener({
                        let id=p.id.clone();move|s,_,w,cx|s.open_page(&id,w,cx)
                    })))));}
            }
            return page.child(body.child(self.web_reader(item,cx))).into_any_element();
        }

        let stop=button("end-preview","Cancel").on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,|d,cx|{d.web.stop();cx.notify();})));
        match &d.web{
            Import::Reading{online,..}=>{
                body=body.child(panel(cx).child(row("Preparing preview…",if *online{"Reading public pages without sign-in or cookies."}else{"Reading on this device."},stop,self.narrow,cx)));
            },
            Import::Review{pages,at,keep,missed}=>{
                let item=&pages[*at];
                let selected=keep.iter().filter(|v|**v).count();
                let id=item.id.clone();
                let current=*at;
                let snapshot=id.clone();let selection=keep.clone();
                body=body.child(h_flex().gap_2().flex_wrap()
                    .child(button("save-preview",if pages.len()==1{"Save page".into()}else{format!("Save {selected}")}).primary().disabled(selected==0).on_click(cx.listener(move|s,_,w,cx|{
                        if matches!(&s.desk.read(cx).web,Import::Review{pages,at,keep,..} if pages[*at].id==snapshot&&*keep==selection){s.save_pages(w,cx);}
                    })))
                    .child(stop).child(caption(if pages.len()==1{"Unsaved preview"}else{"Checkmarks show which pages will be saved."},cx)));
                if *missed>0{body=body.child(caption(format!("Skipped {}. Some links were unavailable or duplicated another page.",count(*missed,"link","links")),cx));}
                if pages.len()>1{
                    body=body.child(h_flex().gap_1().flex_wrap().children(pages.iter().enumerate().map(|(i,page)|{
                        let id=page.id.clone();
                        button(("preview-page",i),format!("{}",i+1)).ghost().selected(i==current).when(keep[i],|b|b.icon(Glyph::Check))
                            .tooltip(page.title.clone()).on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{
                                if let Import::Review{at,pages,..}=&mut d.web && pages.get(i).is_some_and(|p|p.id==id){*at=i;cx.notify();}
                            })))
                    })).child(button("select-preview",if keep[current]{"Exclude"}else{"Include"}).on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{
                        if let Import::Review{at,pages,keep,..}=&mut d.web && pages[*at].id==id{keep[*at]=!keep[*at];cx.notify();}
                    })))));
                }
                return page.child(body.child(self.web_reader(item,cx))).into_any_element();
            },
            Import::Idle|Import::Failed(_)=>{
                let mut form=panel(cx).gap_2().p_4();
                if d.prefs.effective()==SecurityProfile::PrivateCloud{
                    let related=self.web.related;
                    form=form.child(h_flex().gap_1().flex_wrap().children([(false,"One page"),(true,"Linked pages")].into_iter().enumerate().map(|(i,(choice,label))|
                        button(("web-mode",i),label).ghost().selected(choice==related).on_click(cx.listener(move|s,_,_,cx|{s.web.related=choice;cx.notify();}))
                    ))).child(Input::new(&self.web.input).aria_label("Public website address"))
                    .child(caption(if related{"Connect directly to this site and read up to seven linked pages on the same host. No cookies or sign-in."}else{"Preview connects directly to this site. No cookies, sign-in or scripts."},cx))
                    .child(h_flex().child(button("preview-url","Preview").primary().on_click(cx.listener(|s,_,_,cx|s.preview_url(cx)))))
                    .child(divider(cx));
                }else{
                    form=form.child(section("Capture a page offline"))
                        .child(caption(format!("{} is active. Import HTML or paste text without connecting to a website.",d.prefs.network()),cx))
                        .child(h_flex().child(self.link("web-policy",if self.narrow{"Connections"}else{"Connection settings"},Area::Settings.at("general"),cx).ghost()));
                }
                form=form.child(h_flex().flex_wrap().gap_2()
                    .child(button("html-file","Open HTML…").on_click(cx.listener(|s,_,w,cx|s.open_html(w,cx))))
                    .child(button("paste-web","Paste text…").on_click(cx.listener(|s,_,w,cx|s.paste_web(w,cx)))));
                if let Import::Failed(message)=&d.web{form=form.child(LiveRegion::new("site-warning",message.clone()).text_sm().text_color(cx.theme().danger));}
                body=body.child(form);
            }
        }
        body=body.child(section("Saved pages"));
        if pages.is_empty(){
            body=body.child(caption("Preview a page before saving it. Saved text stays encrypted and available offline.",cx));
        }else{
            let query=self.web.saved.query(cx);
            let filtered=pages.iter().filter(|p|query.is_empty()||p.title.to_lowercase().contains(&query)||p.url.to_lowercase().contains(&query)||p.text.to_lowercase().contains(&query)).collect::<Vec<_>>();
            let (tools,shown)=self.web.saved.page(&filtered,self.narrow,cx);
            let mut list=panel(cx);
            for (i,p) in shown.iter().enumerate(){
                if i>0{list=list.child(divider(cx));}
                list=list.child(row(brief(&p.title,96),format!("{} · {}",p.when.with_timezone(&chrono::Local).format("%b %-d, %Y · %H:%M"),middle(&p.url,85)),
                    self.link(("read-page",i),"Open",Area::Local.at("websites").detail(p.id.clone()),cx).accessibility_label(format!("Open {}",p.title)),self.narrow,cx));
            }
            body=body.child(tools).when(!shown.is_empty(),|b|b.child(list));
        }
        page.child(body).into_any_element()
    }

    fn preview_url(&self,cx:&mut Context<Self>){
        let url=self.web.input.read(cx).value().to_string();
        let mode=self.web.related;
        self.desk.update(cx,|d,cx|d.preview_web(From::Web(url,mode),cx));
    }
    fn open_page(&mut self,id:&str,w:&mut Window,cx:&mut Context<Self>){
        self.go(Area::Local.at("websites").detail(id.to_owned()),w,cx);
    }
    fn saved_page<'a>(&self,id:&str,cx:&'a App)->Option<&'a Page>{
        self.desk.read(cx).files.data.pages.iter().find(|p|p.id==id)
    }
fn save_pages(&mut self,w:&mut Window,cx:&mut Context<Self>){
        let first=self.desk.update(cx,|d,cx|{
            let Import::Review{pages,keep,..}=&d.web else{return None;};
            let chosen=pages.iter().zip(keep).filter(|(_,k)|**k).map(|(p,_)|p.clone()).collect::<Vec<_>>();
            let id=chosen.first()?.id.clone();
            d.web.stop();
            d.change_files(cx,|data|{data.pages.splice(0..0,chosen);});
            Some(id)
        });
        if let Some(id)=first{
            self.web.saved.field.update(cx,|f,cx|f.set_value("",w,cx));self.web.saved.reset();
            self.web.input.update(cx,|f,cx|f.set_value("",w,cx));
            self.open_page(&id,w,cx);
        }
    }
    fn open_html(&self,w:&mut Window,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,prompt:Some("Preview HTML".into())});
        cx.spawn_in(w,async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else{return;};
            let Some(path)=paths.pop() else{return;};
            let _=weak.update(cx,|s,cx|s.desk.update(cx,|d,cx|d.preview_web(From::File(path),cx)));
        }).detach();
    }
    fn paste_web(&self,w:&mut Window,cx:&mut Context<Self>){
        let label=cx.new(|cx|InputState::new(w,cx).placeholder("Page title"));
        let field=cx.new(|cx|TextareaState::new(w,cx).auto_grow(4,9).placeholder("Paste page text here"));
        let desk=self.desk.clone();
        let first=Cell::new(true);
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){field.update(cx,|f,cx|f.focus(w,cx));}
            let text=field.read(cx).value();
            let busy=matches!(desk.read(cx).web,Import::Reading{..}|Import::Review{..});
            let form=v_flex().gap_2().child(Input::new(&label).aria_label("Page title"))
                .child(Textarea::new(&field).aria_label("Page text"))
                .child(caption(if busy{"Another preview is active."}else{"Up to 2 MB. No website will be contacted."},cx));
            let (desk,label,field)=(desk.clone(),label.clone(),field.clone());
            dialog.title(dialog_heading(compact_label(w,"Paste page text","Page"))).p(px(14.)).w((w.viewport_size().width-px(22.)).min(px(620.)))
                .child(sheet("paste-form",w).child(form))
                .child(h_flex().flex_wrap().justify_end().gap_2()
                    .child(button("dismiss-web","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("check-text","Preview").primary().disabled(busy||text.trim().is_empty()||text.len()>2<<20).on_click(move|_,w,cx|{
                        let input=From::Text(label.read(cx).value().to_string(),field.read(cx).value().to_string());
                        desk.update(cx,|d,cx|d.preview_web(input,cx));w.close_dialog(cx);
                    })))
        });
    }
    fn delete_page(&self,id:&str,w:&mut Window,cx:&mut Context<Self>){
        let Some(page)=self.saved_page(id,cx)else{return;};
        let id=id.to_owned();let title=page.title.clone();
        let weak=cx.weak_entity();
        w.open_dialog(cx,move|dialog,w,cx|{
            let (weak,id)=(weak.clone(),id.clone());
            dialog.title(dialog_heading(compact_label(w,"Delete saved page?","Delete?"))).p(px(14.)).w((w.viewport_size().width-px(22.)).min(px(440.)))
                .child(sheet("page-summary",w).child(v_flex().gap_2().child(section(title.clone()))
                    .child(caption("Future replies lose this page. Earlier answers stay in Chat.",cx))))
                .child(h_flex().flex_wrap().gap_2()
                    .child(button("keep-page","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("erase-page","Delete").danger().on_click(move|_,w,cx|{
                        let _=weak.update(cx,|s,cx|{
                            s.desk.update(cx,|d,cx|d.change_files(cx,|data|data.pages.retain(|p|p.id!=id)));
                            w.close_dialog(cx);s.go(Area::Local.at("websites"),w,cx);
                        });
                    })))
        });
    }
}
