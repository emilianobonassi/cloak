use crate::{Area,Workspace,chat::fresh,checks::{Outcome,Recipe,Report},notebook::{source_file,Book},profile::SaveState,ui::*};
use cloak_core::notebooks::{NotebookCell as Cell,NotebookCellType as Kind};
use gpui_kit::{base::SelectableText,component::input::{Editor,EditorState}};
use std::cell::Cell as Flag;

fn language(kind:Kind)->&'static str{
    match kind{Kind::Markdown=>"Markdown",Kind::Python=>"Python",Kind::Sql=>"SQL"}
}

impl Workspace {
    pub fn add_notebook(&mut self,book:Book,w:&mut Window,cx:&mut Context<Self>){
        let id=book.id.clone();
        self.desk.update(cx,|d,cx|d.save_studio(cx,|data|data.books.insert(0,book)));
        self.go(Area::Local.at("notebooks").detail(id),w,cx);
    }

    pub fn notebooks_page(&self,cx:&Context<Self>)->AnyElement {
        let d=self.desk.read(cx);
        let content=page_scroll("notebooks",&self.scroll,self.narrow,cx);
        let mut body=self.library_header("Notebooks",d.studio.state,cx,
            |d,cx|{d.studio.state=SaveState::Loading;crate::Desk::load_studio(&d.archive,cx);},
            crate::Desk::persist_studio);
        if !d.studio.available(){return content.child(body).into_any_element();}
        if let Some(id)=self.route.detail.as_deref(){
            let Some(book)=d.studio.book(id) else{
                return content.child(body.child(caption("This notebook has been removed.",cx))
                    .child(self.link("notebook-home","All notebooks",Area::Local.at("notebooks"),cx))).into_any_element();
            };
            return content.child(self.notebook_body(book,cx)).into_any_element();
        }
        body=body.child(h_flex().flex_wrap().gap_2()
            .child(button("new-book","New notebook").primary().icon(Glyph::Plus).on_click(cx.listener(|s,_,w,cx|s.name_book(None,w,cx))))
            .child(button("import-notebook","Import…").on_click(cx.listener(|s,_,w,cx|s.import_book(None,w,cx)))));
        if !d.studio.books.is_empty(){
            let mut list=panel(cx);
            let query=self.books.query(cx);
            let found=d.studio.books.iter().filter(|b|b.title.to_lowercase().contains(&query)).collect::<Vec<_>>();
            let (nav,shown)=self.books.page(&found,self.narrow,cx);
            if d.studio.books.len()>5 || !query.is_empty(){body=body.child(nav);}
            for (ix,b) in shown.iter().enumerate(){
                let label=if d.check.as_ref().is_some_and(|a|a.turn==b.id){"Running".into()}
                    else if b.pending{"Interrupted".into()}else{b.runs.first().map(run_label).unwrap_or("Source only".into())};
                if ix!=0{list=list.child(divider(cx));}
                list=list.child(row(b.title.clone(),format!("{} · {label}",count(b.cells.len(),"cell","cells")),
                    self.link(("open-book",ix),"Open",Area::Local.at("notebooks").detail(b.id.clone()),cx),self.narrow,cx));
            }
            if !shown.is_empty(){body=body.child(list);}
        }
        body=body.child(panel(cx).p_4().gap_2().child(icon(Glyph::NotebookPen).size(px(25.)))
            .child(section("Workshop budget"))
            .child(div().text_sm().child("Change the number of seats or the ticket price. Run the calculation in a fresh Linux guest and compare results."))
            .child(h_flex().child(button("demo-book","Make a copy").on_click(cx.listener(|s,_,w,cx|s.add_notebook(Book::sample(),w,cx))))))
            .child(caption("Import a Jupyter notebook, Python script or Markdown file up to 4 MB. Cloak opens only the source and waits for you to run it.",cx));
        content.child(body).into_any_element()
    }

    fn notebook_body(&self,b:&Book,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let active=d.check.as_ref().filter(|a|a.turn==b.id);
        let busy=active.is_some();
        let (run,edit)=(b.id.clone(),b.id.clone());
        let rev=b.revision;
        let mut body=stack().gap_3()
            .child(h_flex().flex_wrap().gap_2().justify_between()
                .child(self.link("notebook-home","Notebooks",Area::Local.at("notebooks"),cx).icon(Glyph::ChevronLeft).ghost())
                .child(caption(match d.studio.state{SaveState::Saving=>"Saving…",SaveState::Failed(_)=>"Save failed",_=>"Saved on device"},cx)))
            .child(h_flex().gap_2().w_full().min_w_0()
                .child(div().flex_1().min_w_0().child(if self.narrow{section(middle(&b.title,22))}else{title(b.title.clone())}))
                .child(tool("rename-book",Glyph::Pencil,"Rename notebook").accessibility_label(format!("Rename notebook, {}",b.title)).disabled(busy)
                    .on_click(cx.listener(move|s,_,w,cx|s.name_book(Some(edit.clone()),w,cx)))))
            .child(caption("Python 3.12 · marimo 0.26.1 · Isolated Linux · No network · 20 seconds for code",cx));
        let mut actions=h_flex().flex_wrap().gap_2();
        if let Some(job)=active{
            actions=actions.child(button("stop-book","Stop").icon(Glyph::Square).disabled(job.stopping)
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|{
                    if let Some(a)=d.check.as_mut().filter(|a|a.turn==run){a.cancel();cx.notify();}
                })))).child(caption(job.step.clone(),cx).min_w_0().max_w_full().when(self.narrow,|line|line.w_full()));
        }else{
            actions=actions.child(button("run-book","Run all").primary().icon(Glyph::Play).disabled(b.cells.is_empty()||d.check.is_some())
                .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.run_book(&run,rev,cx)))));
        }
        let (source,export)=(b.id.clone(),b.id.clone());
        body=body.child(actions
            .child(button("book-source","Source").on_click(cx.listener(move|s,_,w,cx|{
                if let Some(b)=s.desk.read(cx).studio.book(&source){s.read_text("marimo source".into(),b.source(),w,cx);}
            })))
            .child(button("book-more","File…").on_click(cx.listener(move|s,_,w,cx|s.book_actions(&export,w,cx)))));
        if let SaveState::Failed(why)=d.studio.state{
            body=body.child(panel(cx).child(row("Changes haven’t been saved.",why,
                button("retry-book","Retry").on_click(cx.listener(|s,_,_,cx|s.desk.update(cx,crate::Desk::persist_studio))),self.narrow,cx)));
        }
        if !busy && d.check.is_some(){body=body.child(caption("Another Linux session is running.",cx));}
        if !busy && b.pending{body=body.child(caption("The last run was interrupted. No result was recorded.",cx));}
        if !b.packages.is_empty(){body=body.child(caption(format!("Declared packages · {}. The offline guest won’t download packages.",b.packages.join(", ")),cx));}
        for warning in &b.notes{body=body.child(caption(warning.clone(),cx));}
        if let Some(report)=b.runs.first(){
            let mut result=panel(cx).p_4().gap_2();
            let previous=busy||b.pending||report.binding!=b.digest();
            let tag=if previous {"Earlier run"}else{"Latest run"};
            let history=b.id.clone();
            result=result.child(h_flex().gap_1().flex_wrap().justify_between().child(section(format!("{tag} · {}",run_label(report))).min_w_0().max_w_full())
                .child(button("book-history","History").ghost().on_click(cx.listener(move|s,_,w,cx|s.book_history(&history,w,cx)))));
            let text=run_summary(report);
            if let Some(chart)=output_chart(&text,self.narrow,cx){result=result.child(chart);}
            if !text.is_empty(){
                result=result.child(div().text_sm().line_height(rems(1.34)).child(SelectableText::new("book-out",text.chars().take(1240).collect::<String>())));
                if text.chars().count()>1240{result=result.child(caption("Open History for the full result.",cx));}
            }
            body=body.child(result);
        }
for (ix,(name,text)) in b.inputs.iter().enumerate(){
            let id=b.id.clone();
            body=body.child(panel(cx).child(row(name.clone(),count(text.len(),"byte","bytes"),
                tool(("input-remove",ix),Glyph::X,"Remove notebook input").disabled(busy)
                    .on_click(cx.listener(move|s,_,_,cx|s.desk.update(cx,|d,cx|d.edit_book(&id,rev,cx,|b|{b.inputs.remove(ix);})))),self.narrow,cx)));
        }
        for (ix,cell) in b.cells.iter().enumerate(){
            let kind=cell.cell_type;
            let (id,up,down)=(b.id.clone(),b.id.clone(),b.id.clone());
            let mut item=panel(cx).gap_2().p_3().child(h_flex().w_full().flex_wrap().gap_1().justify_between()
                .child(caption(format!("{}   {}",ix+1,language(cell.cell_type)),cx).font_semibold())
                .child(h_flex().gap_1()
                    .when(ix>0,|v|v.child(tool(("up",ix),Glyph::ChevronUp,"Move cell up").disabled(busy).on_click(cx.listener(move|s,_,_,cx|{
                        s.desk.update(cx,|d,cx|d.edit_book(&up,rev,cx,|b|b.cells.swap(ix,ix-1)));
                    }))))
                    .when(ix+1<b.cells.len(),|v|v.child(tool(("down",ix),Glyph::ChevronDown,"Move cell down").disabled(busy).on_click(cx.listener(move|s,_,_,cx|{
                        s.desk.update(cx,|d,cx|d.edit_book(&down,rev,cx,|b|b.cells.swap(ix,ix+1)));
                    }))))
                    .child(button(("edit-cell",ix),"Edit").ghost().disabled(busy).on_click(cx.listener(move|s,_,w,cx|s.edit_cell(&id,Some(ix),kind,w,cx))))));
            if cell.cell_type==Kind::Markdown && cell.code.len()<8192{
                item=item.child(div().w_full().text_sm().child(self.rich(TextView::markdown(format!("markdown.{ix}"),cell.code.clone()),cx)));
            }else{
                let snippet=cell.code.lines().take(12).collect::<Vec<_>>().join("\n").chars().take(2048).collect::<String>();
                let clipped=snippet.len()<cell.code.trim_end().len();
                item=item.child(div().bg(cx.theme().sidebar).w_full().min_w_0().p_3().rounded(px(8.)).text_sm().font_family(cx.theme().mono_font_family.clone())
                    .line_height(rems(1.35)).child(SelectableText::new(("code",ix),snippet)));
                if clipped{item=item.child(caption("Edit to view the full cell.",cx));}
            }
            body=body.child(item);
        }
        if !b.raw {
            let (code,text)=(b.id.clone(),b.id.clone());
            body=body.child(h_flex().flex_wrap().gap_2()
                .child(button("add-python","Python").icon(Glyph::Plus).disabled(busy).on_click(cx.listener(move|s,_,w,cx|s.edit_cell(&code,None,Kind::Python,w,cx))))
                .child(button("add-md","Markdown").icon(Glyph::Plus).disabled(busy).on_click(cx.listener(move|s,_,w,cx|s.edit_cell(&text,None,Kind::Markdown,w,cx)))));
        }
        body
    }

    fn name_book(&self,id:Option<String>,w:&mut Window,cx:&mut Context<Self>){
        let old=id.as_ref().and_then(|key|self.desk.read(cx).studio.book(key).map(|b|(b.title.clone(),b.revision)));
        let field=cx.new(|cx|InputState::new(w,cx).placeholder("Notebook name").default_value(old.as_ref().map(|v|v.0.clone()).unwrap_or_default()));
        let weak=cx.weak_entity();
        let first=Flag::new(true);
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){field.update(cx,|f,cx|{f.focus(w,cx);f.select_all(w,cx);});}
            let weak=weak.clone();
            let name=field.read(cx).value().trim().to_string();
            let id=id.clone().zip(old.as_ref().map(|v|v.1));
            let stale=id.as_ref().is_some_and(|(key,rev)|weak.read_with(cx,|s,cx|s.desk.read(cx).studio.book(key).is_none_or(|b|b.revision!=*rev)).unwrap_or(true));
            dialog.title(dialog_heading(compact_label(w,if id.is_some(){"Rename"}else{"New notebook"},"Name"))).w((w.viewport_size().width-px(22.)).min(px(490.))).p(px(14.))
                .child(Input::new(&field).aria_label("Notebook name"))
                .when(stale,|d|d.child(caption("This notebook changed. Reopen it before renaming.",cx)))
                .child(h_flex().justify_end().gap_2().flex_wrap()
                    .child(button("name-cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("name-save",if id.is_some(){"Save"}else{"Create"}).primary().disabled(stale||name.is_empty()).on_click(move|_,w,cx|{
                        w.close_dialog(cx);
                        let _=weak.update(cx,|s,cx|if let Some((id,rev))=&id {
                            s.desk.update(cx,|d,cx|d.edit_book(id,*rev,cx,|b|b.title=name.clone()));
                        }else{s.add_notebook(Book::new(name.clone(),vec![]),w,cx);});
                    })))
        });
    }
fn edit_cell(&self,id:&str,index:Option<usize>,kind:Kind,w:&mut Window,cx:&mut Context<Self>){
        let desk=self.desk.clone();
        let Some(b)=desk.read(cx).studio.book(id) else{return;};
        let id=id.to_owned();
        let raw=b.raw;
        let rev=b.revision;
        let initial=index.map(|i|b.cells[i].code.clone()).unwrap_or_default();
        let field=cx.new(|cx|EditorState::new(w,cx).language(language(kind).to_lowercase()).default_value(initial));
        let first=Flag::new(true);
        w.open_dialog(cx,move|dialog,w,cx|{
            if first.replace(false){field.update(cx,|f,cx|f.focus(w,cx));}
            let d=desk.read(cx);
            let stale=d.studio.book(&id).is_none_or(|b|b.revision!=rev) || d.check.as_ref().is_some_and(|a|a.turn==id);
            let (desk,id)=(desk.clone(),id.clone());
            let (remove,key)=(desk.clone(),id.clone());
            let field=field.clone();
            let h=(w.viewport_size().height-px(168.)-w.rem_size()*3.).min(px(550.)).max(px(88.));
            dialog.title(dialog_heading(language(kind))).w((w.viewport_size().width-px(22.)).min(px(740.))).p(px(14.))
                .child(Editor::new(&field).h(h).aria_label("Cell contents"))
                .when(stale,|d|d.child(caption("This notebook changed. Copy your text and reopen.",cx)))
                .child(h_flex().flex_wrap().justify_end().gap_2()
                    .when_some(index.filter(|_|!raw),|v,ix|v.child(tool("delete-cell",Glyph::Trash,"Remove cell").disabled(stale)
                        .on_click(move|_,w,cx|{
                            remove.update(cx,|d,cx|d.edit_book(&key,rev,cx,|b|{b.cells.remove(ix);}));
                            w.close_dialog(cx);
                        })))
                    .child(button("cell-cancel","Cancel").on_click(|_,w,cx|w.close_dialog(cx)))
                    .child(button("cell-save","Save").primary().disabled(stale).on_click(move|_,w,cx|{
                        let code=field.read(cx).value().to_string();
                        desk.update(cx,|d,cx|d.edit_book(&id,rev,cx,|b|{
                            if let Some(ix)=index {b.cells[ix].code=code;} else{
                                let key=fresh();
                                b.cells.push(Cell::new(&key,&format!("cell_{}",b.cells.len()+1),kind,code));
                            }
                        }));
                        w.close_dialog(cx);
                    })))
        });
    }

    fn import_book(&self,add:Option<(String,u64)>,w:&mut Window,cx:&mut Context<Self>){
        let picker=cx.prompt_for_paths(PathPromptOptions{files:true,directories:false,multiple:false,
            prompt:Some(if add.is_some(){"Copy text or CSV"}else{"Import .ipynb, .py or .md"}.into())});
        cx.spawn_in(w,async move|weak,cx|{
            let Ok(Ok(Some(mut paths)))=picker.await else{return;};
            let Some(path)=paths.pop() else{return;};
            if let Some((id,rev))=add{
                let result=smol::unblock(move||->anyhow::Result<_>{
                    let input=source_file(&path,2<<20,&["txt","csv","tsv","json","md"])?;
                    let name=path.file_name().unwrap_or_default().to_string_lossy().to_string();
                    if name.contains('\\'){anyhow::bail!("Unsupported input");}
                    Ok((name,String::from_utf8(input)?))
                }).await;
                let _=weak.update_in(cx,|s,_,cx|match result{
                    Ok((name,body))=>{
                        if s.desk.read(cx).studio.book(&id).is_none_or(|b|b.revision!=rev||b.inputs.iter().any(|(p,_)|p==&name)){
                            s.notice("The notebook changed or already contains this name.",cx);return;
                        }
                        s.desk.update(cx,|d,cx|d.edit_book(&id,rev,cx,|b|b.inputs.push((name,body))));
                    }
                    Err(_)=>s.notice("Choose a visible text, CSV, TSV, JSON or Markdown file up to 2 MB.",cx),
                });
            }else{
                let book=smol::unblock(move||Book::read(&path)).await;
                let _=weak.update_in(cx,|s,w,cx|match book{
                    Ok(b)=>s.add_notebook(b,w,cx),
                    Err(_)=>s.notice("Couldn’t import. Choose a valid .ipynb, .py or .md file up to 4 MB.",cx),
                });
            }
        }).detach();
    }
fn book_actions(&self,id:&str,w:&mut Window,cx:&mut Context<Self>){
        let weak=cx.weak_entity();
        let id=id.to_owned();let desk=self.desk.clone();
        let deleting=std::rc::Rc::new(Flag::new(false));
        w.open_dialog(cx,move|dialog,w,cx|{
            let d=desk.read(cx);
            let Some(b)=d.studio.book(&id) else{return dialog.title(dialog_heading("Notebook closed"));};
            let rev=b.revision;
            let key=id.clone();let view=weak.clone();
            let busy=d.check.as_ref().is_some_and(|a|a.turn==id);
            let mut actions=v_flex().gap_2().child(section(brief(&b.title,100)))
                .child(caption("Attach a copy for this notebook only. Python can read the copy by filename inside Linux.",cx))
                .child(button("book-add-file","Attach data…").disabled(busy).on_click(move|_,w,cx|{
                    w.close_dialog(cx);
                    let _=view.update(cx,|s,cx|s.import_book(Some((key.clone(),rev)),w,cx));
                }))
                .child(caption("Save an unencrypted copy of the source without the input files or results.",cx));
            for (ix,(name,file)) in [("marimo · .py","Notebook.py"),("Jupyter · .ipynb","Notebook.ipynb")].into_iter().enumerate(){
                let view=weak.clone();let key=id.clone();
                if ix==1 && b.raw{continue;}
                actions=actions.child(button(("export-book",ix),name).on_click(move|_,w,cx|{
                    w.close_dialog(cx);
                    let _=view.update(cx,|s,cx|{
                        if let Some(b)=s.desk.read(cx).studio.book(&key) {
                            let bytes=if ix==0{Ok(b.source().into_bytes())}else{b.jupyter()};
                            if let Ok(bytes)=bytes{s.save_export(file,bytes,cx);}
                        }
                    });
                }));
            }
            let (deleting,key,view,desk)=(deleting.clone(),id.clone(),weak.clone(),desk.clone());
            let confirmed=deleting.get();
            dialog.title(dialog_heading(compact_label(w,"Notebook file","File"))).w((w.viewport_size().width-px(22.)).min(px(450.))).p(px(14.))
                .child(sheet("book-options",w).child(actions.child(divider(cx))
                    .child(button("delete-book",if confirmed{"Delete permanently"}else{"Delete…"}).danger().disabled(busy)
                        .on_click(move|_,w,cx|{
                            if !deleting.replace(true){w.refresh();return;}
                            if desk.read(cx).studio.book(&key).is_none_or(|b|b.revision!=rev){return;}
                            desk.update(cx,|d,cx|d.save_studio(cx,|data|data.books.retain(|b|b.id!=key)));
                            w.close_dialog(cx);
                            let _=view.update(cx,|s,cx|s.go(Area::Local.at("notebooks"),w,cx));
                        }))))
        });
    }

    fn book_history(&self,id:&str,w:&mut Window,cx:&mut Context<Self>){
        let id=id.to_owned();let desk=self.desk.clone();
        w.open_dialog(cx,move|dialog,w,cx|{
            let Some(b)=desk.read(cx).studio.book(&id) else{return dialog.title(dialog_heading("Notebook closed"));};
            let mut list=v_flex().gap_3().w_full().min_w_0();
            for (i,report) in b.runs.iter().enumerate(){
                let text=run_output(report);
                let stamp=report.when.with_timezone(&chrono::Local).format("%b %-d · %H:%M:%S");
                list=list.child(section(format!("{} · {stamp}",run_label(report))))
                    .child(caption(format!("Source and inputs · {}",&report.binding[..12]),cx))
                    .child(div().text_sm().w_full().min_w_0().child(SelectableText::new(("out",i),text)))
                    .child(divider(cx));
            }
            dialog.title(dialog_heading(compact_label(w,"Run history","History"))).w((w.viewport_size().width-px(22.)).min(px(670.))).p(px(14.))
                .child(sheet("run-history",w).child(list)).child(button("book-history-close","Done").on_click(|_,w,cx|w.close_dialog(cx)))
        });
    }
}

fn run_label(report:&Report)->String{
    match &report.outcome{
        Outcome::Complete(r)=>format!("{} · {:.1} s",r.label(Recipe::Notebook),r.elapsed as f64/1000.),
        Outcome::Stopped=>"Stopped".into(),
        Outcome::Unavailable(_)=>"No result".into(),
    }
}

fn run_output(report:&Report)->String{
    match &report.outcome{
        Outcome::Complete(r) if r.truncated=>format!("{}\n[Output limited to 32 KB]",r.output),
        Outcome::Complete(r)=>r.output.trim().into(),
        Outcome::Stopped=>String::new(),
        Outcome::Unavailable(reason)=>reason.clone(),
    }
}
fn output_chart(text:&str,narrow:bool,cx:&App)->Option<Div>{
    use gpui_kit::component::chart::BarChart;
    let values=text.lines().filter_map(|line|serde_json::from_str::<std::collections::BTreeMap<String,f64>>(line).ok())
        .find(|v|(2..=24).contains(&v.len()) && v.values().all(|y|y.abs()<1e16))?;
    let tint=cx.theme().link;
    let n=values.len();
    let label_max=((if narrow{18}else{50})/n).clamp(3,14);
    let labels=n<=if narrow{4}else{10};
    let mut used=std::collections::HashSet::new();
    let bars=values.into_iter().enumerate().map(|(i,(name,value))|{
        let short=middle(&name,label_max);
        let label=if used.insert(short.clone()){short}else{format!("·{}",i+1)};
        (name,value,label)
    });
    let mut chart=BarChart::new(bars).band(|row|row.2.clone()).value(|row|row.1)
        .label_axis(labels).tooltip_title(|row|row.0.clone().into()).value_axis(!narrow).grid(!narrow)
        .fill(move|_,_,_,_|tint).corner_radii(px(4.)).appear(false).max_band_width(px(56.))
        .accessibility_label("Values from the notebook output");
    if labels {chart=chart.label(move|row|brief(&row.1.to_string(),label_max));}
    Some(div().w_full().h(px(146.)).child(chart))
}
fn run_summary(report:&Report)->String{
    let text=run_output(report);
    if let Outcome::Complete(r)=&report.outcome {
        if r.timeout{return "The guest stopped after 20 seconds. Open History for the output.".into();}
        if r.code!=0{
            let reason=text.lines().rev().find(|s|!s.trim().is_empty()).unwrap_or("No details returned.");
            if reason.starts_with("FileNotFoundError:"){
                return format!("Missing input. Attach the file under File and run again.\n{}",reason.split_once("directory: ").map_or(reason,|(_,file)|file));
            }
            return format!("{}\nOpen History for the complete error.",brief(reason,460));
        }
    }
    text
}
