use crate::{Area,Workspace,bio::{Collection,Editor,Page},citations::{self,Format},ui::*,yukon::stamp};
use chrono::Local;
use gpui_kit::component::input::Textarea;
use std::sync::Arc;

impl Workspace{
    pub fn bio_page(&self,cx:&Context<Self>)->Div{
        let state=&self.work.bio;
        let key=self.route.detail.as_deref();
        let mut body=stack().child(h_flex().gap_2().flex_wrap().child(brand("bio",26.,cx)).child(title("Bio")).child(brand("molecule",26.,cx)).child(title("Molecule")));
        let mut nav=h_flex().gap_2().flex_wrap();
        for(i,(label,to))in [("Collections",None),("OpenLabs",Some("directory")),("Saved",Some("saved"))].into_iter().enumerate(){
            let mut route=Area::Work.at("bio");route.detail=to.map(str::to_owned);
            nav=nav.child(self.link(("bio-nav",i),label,route,cx).when_else(key==to,|v|v.primary(),|v|v.ghost()));
        }
        body=body.child(nav);
        if key==Some("directory"){return body.child(self.openlabs(cx));}
        if key==Some("saved"){return body.child(self.saved_market(cx));}
        if key.is_none(){
            body=body.child(panel(cx).child(row("Build a reading list","Import references or look up a DOI. Save copies on this device and export a bibliography without private notes.",
                button("bio-new","New collection").primary().on_click(cx.listener(|s,_,w,cx|s.open_references(Collection::default(),w,cx))),self.narrow,cx)));
            if state.books.is_empty(){
                return body.child(caption("New collections stay in this window until you save a copy.",cx));
            }
            let query=state.browse.query(cx);
            let mut list=state.books.iter().filter(|(_,a)|a.label(cx).to_lowercase().contains(&query)).collect::<Vec<_>>();
            list.sort_by_key(|(_,a)|std::cmp::Reverse(a.opened));
            let (bar,visible)=state.browse.page(&list,self.narrow,cx);
            body=body.child(section("Open in this window")).child(bar);
            let mut rows=panel(cx);
            for(i,(id,a))in visible.iter().enumerate(){
                if i>0{rows=rows.child(divider(cx));}
                rows=rows.child(row(a.label(cx),format!("{} · opened {}",a.data.summary(),a.opened.with_timezone(&Local).format("%H:%M:%S")),
                    self.link(("collection-open",i),"Resume",Area::Work.at("bio").detail(*id),cx),self.narrow,cx));
            }
            return body.when(!visible.is_empty(),|v|v.child(rows));
        }
        let Some(a)=self.collection()else{return body.child(caption("Open a collection from this window or choose a saved copy.",cx));};
        let mut tabs=h_flex().gap_2().flex_wrap();
        for(i,(label,page))in [("Reading list",Page::Sources),("Add",Page::Add),("Notes",Page::Notes),("Documents",Page::Room),("Export",Page::Export)].into_iter().enumerate(){
            tabs=tabs.child(button(("bio-page",i),label).when_else(a.page==page,|v|v.primary(),|v|v.ghost()).on_click(cx.listener(move|s,_,_,cx|s.reference_page(page,cx))));
        }
        body=body.child(h_flex().w_full().flex_wrap().gap_2().justify_between()
            .child(section(a.data.summary())).child(button("collection-save","Save copy").disabled(a.data.sources.is_empty()&&a.data.room.files.is_empty()&&a.notes.read(cx).value().trim().is_empty()&&a.name.read(cx).value().trim().is_empty())
                .on_click(cx.listener(|s,_,_,cx|s.save_collection(cx))))).child(tabs);
        if a.desk.unfinished()||a.review.is_some()||a.picker.is_some(){
            let part=if a.desk.unfinished(){"Documents"}else{"Add"};
            body=body.child(caption(format!("Save copy leaves out items still in review. Finish adding them in {part} to include them."),cx));
        }
        if a.page==Page::Sources{
            body=body.child(Textarea::new(&a.name).aria_label("Collection name").accessibility_id("collection-name"));
        }else{body=body.child(section(a.label(cx)));}
        if let Some(error)=&a.issue{body=body.child(caption(error.clone(),cx).text_color(cx.theme().danger));}
        body.child(match a.page{
            Page::Sources=>self.reading_list(a,cx),
            Page::Room=>self.document_room(a,cx),
            Page::Add=>self.reference_import(a,cx),
            Page::Export=>self.reference_export(a,cx),
            Page::Notes=>stack().child(section("Private notes")).child(caption("Saved with this collection. Notes never enter the reference lookup, bibliography or notebook export.",cx))
                .child(Textarea::new(&a.notes).aria_label("Private reading notes").accessibility_id("reading-notes")),
        })
    }

    fn reading_list(&self,a:&Editor,cx:&Context<Self>)->Div{
        let mut body=stack();
        if let Some((_,removed,_))=&a.removed{
            body=body.child(panel(cx).child(row("Removed from this draft",middle(&removed.title,64),button("undo-reference","Undo")
                .on_click(cx.listener(|s,_,_,cx|{
                    if let Some(a)=s.collection_mut()&&let Some((i,source,read))=a.removed.take(){
                        if read{a.data.read.insert(source.id.clone());}
                        a.data.sources.insert(i.min(a.data.sources.len()),source);cx.notify();
                    }
                })),self.narrow,cx)));
        }
        if a.data.sources.is_empty(){
            return body.child(panel(cx).child(row("No references yet","Add a publication by DOI or choose a reference file.",
                button("add-source","Add references").primary().on_click(cx.listener(|s,_,_,cx|s.reference_page(Page::Add,cx))),self.narrow,cx)));
        }
        let rows=a.visible(cx);
        let (bar,visible)=a.sources.page(&rows,self.narrow,cx);
        let mut tools=h_flex().flex_wrap().gap_2();
        for(i,label)in ["As added","Newest","Title"].into_iter().enumerate(){
            tools=tools.child(button(("source-sort",i),label).when_else(i==a.sort as usize,|v|v.primary(),|v|v.ghost())
                .on_click(cx.listener(move|s,_,_,cx|if let Some(a)=s.collection_mut(){a.sort=i as u8;a.sources.reset();cx.notify();})));
        }
        tools=tools.child(button("show-unread","Unread only").when_else(a.unread,|v|v.primary(),|v|v.ghost())
            .on_click(cx.listener(|s,_,_,cx|if let Some(a)=s.collection_mut(){a.unread=!a.unread;a.sources.reset();cx.notify();})));
        body=body.child(tools).child(bar);
        let mut list=panel(cx);
        for(i,source)in visible.iter().enumerate(){
            let id=source.id.clone();
            let open=a.selected.as_ref()==Some(&id);let read=a.data.read.contains(&id);
            if i>0{list=list.child(divider(cx));}
            let mut actions=h_flex().flex_wrap().gap_2();
            let reference=id.clone();
            actions=actions.child(button(("read-source",i),if read{"Read ✓"}else{"Mark read"}).ghost()
                .on_click(cx.listener(move|s,_,_,cx|if let Some(a)=s.collection_mut(){
                    if !a.data.read.remove(&reference){a.data.read.insert(reference.clone());}
                    cx.notify();
                }))).child(button(("see-source",i),if open{"Close"}else{"Details"})
                    .on_click(cx.listener(move|s,_,_,cx|if let Some(a)=s.collection_mut(){a.selected=(!open).then(||id.clone());cx.notify();})));
            list=list.child(row(middle(&source.title,if self.narrow{50}else{105}),source.byline(),actions,self.narrow,cx));
            if open{
                let value=source.citation();
                let key=source.id.clone();
                let actions=h_flex().flex_wrap().gap_2().child(button("ref-copy","Copy citation").on_click(cx.listener(move|s,_,_,cx|{copy(value.clone(),cx);s.notice("Copied the citation.",cx);})))
                    .child(button("ref-remove","Remove").ghost().on_click(cx.listener(move|s,_,_,cx|{
                        if let Some(a)=s.collection_mut()&&let Some(index)=a.data.sources.iter().position(|p|p.id==key){
                            let row=a.data.sources.remove(index);let read=a.data.read.remove(&key);
                            a.removed=Some((index,row,read));a.selected=None;cx.notify();
                        }
                    })));
                list=list.child(v_flex().w_full().p_4().gap_3().child(actions)
                    .child(caption(format!("{} · {} · {}",source.origin,stamp(&source.imported),count(source.authors.len(),"author","authors")),cx))
                    .child(self.text_sections(&format!("source-{}",source.id),&source.citation(),cx)));
            }
        }
        body.when(!visible.is_empty(),|v|v.child(list))
    }
    fn reference_import(&self,a:&Editor,cx:&Context<Self>)->Div{
        if let Some(batch)=&a.review{
            let mut body=stack().child(section(format!("{} to add",count(batch.items.len(),"reference","references"))))
                .child(caption(format!("{} duplicates or incomplete entries skipped. Only the publication details are kept.",batch.ignored),cx));
            let actions=h_flex().flex_wrap().gap_2()
                .child(button("accept-references","Add to list").primary().on_click(cx.listener(|s,_,w,cx|{
                    if let Some(a)=s.collection_mut()&&let Some(batch)=a.review.take(){
                        a.data.sources.extend(batch.items);a.removed=None;a.unread=false;a.selected=None;
                        a.doi.update(cx,|v,cx|v.set_value("",w,cx));a.sources.field.update(cx,|v,cx|v.set_value("",w,cx));
                        a.sources.reset();s.reference_page(Page::Sources,cx);
                    }
                })))
                .child(button("drop-references","Cancel").on_click(cx.listener(|s,_,_,cx|if let Some(a)=s.collection_mut(){a.review=None;cx.notify();})));
            body=body.child(actions);
            let mut rows=panel(cx);
            for (i,source)in batch.items.iter().take(8).enumerate(){
                if i>0{rows=rows.child(divider(cx));}
                let mut line=v_flex().w_full().p_4().gap_1().child(section(middle(&source.title,if self.narrow{62}else{150}))).child(caption(source.byline(),cx));
                if let Some(doi)=&source.doi{line=line.child(caption(doi.clone(),cx));}
                rows=rows.child(line);
            }
            body=body.child(rows);
            if batch.items.len()>8{body=body.child(caption("Showing the first eight. You can review the full collection before saving.",cx));}
            return body;
        }
        let c=&self.work.bio.connection;
        let enabled=c.available(self.desk.read(cx));
        let busy=a.picker.is_some()||self.work.busy();
        let raw=a.doi.read(cx).value();
        let id=citations::doi(&raw);
        let mut body=stack().child(panel(cx).child(row("Import references","Choose CSL JSON or Crossref JSON up to 8 MiB. The file stays here.",
            button("reference-file",if a.picker.is_some(){"Reading…"}else{"Choose file…"}).disabled(busy).on_click(cx.listener(|s,_,_,cx|s.read_references(cx))),self.narrow,cx)));
        let mut card=panel(cx).p_4().gap_3().child(section("Look up a DOI"))
            .child(caption("Enter a DOI or doi.org link. Crossref receives the identifier shown below. Reading notes and local files stay private.",cx))
            .child(Textarea::new(&a.doi).aria_label("Publication DOI").accessibility_id("public-doi"));
        if let Some(id)=&id{card=card.child(caption(format!("To api.crossref.org · {id}"),cx));}
        else if !raw.trim().is_empty(){card=card.child(caption("Enter a DOI such as 10.1038/sdata.2016.18 without extra text.",cx).text_color(cx.theme().danger));}
        card=card.child(h_flex().child(button("read-reference","Look up").primary().disabled(id.is_none()||busy||!enabled)
            .on_click(cx.listener(|s,_,w,cx|s.public_reference(w,cx)))));
        body=body.child(self.work_connection(c,|v|&mut v.bio.connection,cx)).child(card);
        body
    }

    fn reference_export(&self,a:&Editor,cx:&Context<Self>)->Div{
        let mut body=stack().child(section("Bibliography")).child(caption("Includes every reference in the collection. Private notes and reading status stay here.",cx));
        if a.data.sources.is_empty(){return body.child(caption("Add a reference to prepare an export.",cx));}
        let mut nav=h_flex().gap_2().flex_wrap();
        for (i,(label,format))in [("Text",Format::Text),("CSL JSON",Format::Csl),("BibTeX",Format::Bib)].into_iter().enumerate(){
            nav=nav.child(button(("reference-format",i),label).when(a.rendered.as_ref().is_some_and(|(f,_)|*f==format),|b|b.primary())
                .on_click(cx.listener(move|s,_,_,cx|s.export_references(format,cx))));
        }
        body=body.child(nav);
        if a.rendering.is_some(){return body.child(caption("Preparing this bibliography…",cx));}
        if let Some((format,text))=&a.rendered{
            let tools=h_flex().gap_2().flex_wrap()
                .child(button("ref-export","Save file…").primary().on_click(cx.listener(|s,_,_,cx|{
                    if let Some((format,text))=s.collection().and_then(|a|a.rendered.as_ref()){
                        s.export_work(format.filename().into(),Arc::new(text.as_bytes().to_owned()),cx);
                    }
                })))
                .child(button("ref-all","Copy all").on_click(cx.listener(|s,_,_,cx|{
                    if let Some((_,text))=s.collection().and_then(|a|a.rendered.as_ref()){copy(text.clone(),cx);s.notice("References copied.",cx);}
                })))
                .when(*format==Format::Text,|v|v.child(button("ref-book","New notebook").disabled(!self.desk.read(cx).studio.available())
                    .on_click(cx.listener(|s,_,w,cx|s.reading_book(w,cx)))));
            body=body.child(tools).child(panel(cx).p_4().child(self.text_sections(format.filename(),text,cx)));
        }
        body
    }
}
