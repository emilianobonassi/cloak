use super::*;
use chrono::Local;

fn destination(key:&str)->crate::Route{
    if key=="cloak"{ Area::Local.home() }else{ Area::Regents.at(key) }
}

fn glyph(key:&str)->Glyph{
    destination(key).tab().map_or(Glyph::Crown,|entry|entry.icon)
}

impl Workspace{
    pub(super) fn matching_apps(&self,cx:&App)->Vec<&'static Item>{
        let term=self.regents.filter.read(cx).value().trim().to_lowercase();
        let shelf=&self.desk.read(cx).regents;
        let mut matches:Vec<_>=PRODUCTS.iter().filter(|p|{
            let text=format!("{} {}",p.title,p.detail).to_lowercase();
            term.split_whitespace().all(|word|text.contains(word))
        }).collect();
        matches.sort_by_key(|p|!shelf.pinned.contains(p.kind));
        matches
    }

    pub(super) fn open_product(&mut self,key:&str,w:&mut Window,cx:&mut Context<Self>){
        self.go(destination(key),w,cx);
    }

    fn app_pin(&self,p:&'static Item,cx:&Context<Self>)->Button{
        let shelf=&self.desk.read(cx).regents;
        let pinned=shelf.pinned.contains(p.kind);
        let verb=if pinned{"Unpin"}else{"Pin"};
        tool(format!("regents-pin-{}",p.kind),Glyph::Pin,format!("{verb} {}",p.title))
            .selected(pinned)
            .disabled(!shelf.ready()||shelf.saving.contains(&Uuid::nil()))
            .on_click(cx.listener(move|s,_,_,cx|s.pin_regents(p.kind,cx)))
    }

    pub(super) fn regents_gallery(&self,cx:&Context<Self>)->Div{
        let desk=self.desk.read(cx);
        let items=self.matching_apps(cx);
        let mut page=stack()
            .child(h_flex().flex_wrap().gap_3().child(crown(28.,cx)).child(title("Regents")))
            .child(panel(cx).child(row("Today",format!("{} · {}",desk.prefs.network(),count(desk.regents.drafts.len(),"saved draft","saved drafts")),
                self.link("regents-today","Open",Area::Regents.at("today"),cx),self.narrow,cx)))
            .child(self.page_search("regents-filter",&self.regents.filter,"Find a Regents app"));
        if let Some(reason)=desk.regents.error{page=page.child(caption(reason,cx));}
        if items.is_empty(){
            return page.child(caption("No matching apps. Try searching for a task like “experiments” or “fix”.",cx));
        }
        for (pinned,label) in [(true,"Pinned"),(false,"Apps and services")] {
            let mut section_list=panel(cx);
            let mut count=0;
            for item in items.iter().copied().filter(|p|desk.regents.pinned.contains(p.kind)==pinned){
                if count>0{section_list=section_list.child(divider(cx));}
                section_list=section_list.child(h_flex().w_full().min_w_0().pr_2().gap_1()
                    .child(div().flex_1().min_w_0().child(
                        entry_button(format!("regents-open-{}",item.kind),&item.title,&item.detail,glyph(item.kind),self.narrow,cx)
                            .on_click(cx.listener(move |s,_,w,cx|s.open_product(item.kind,w,cx)))))
                    .child(self.app_pin(item,cx)));
                count+=1;
            }
            if count>0{page=page.child(v_flex().w_full().gap_2().child(section(label)).child(section_list));}
        }
        page
    }

    pub(super) fn regents_today(&self,cx:&Context<Self>)->Div{
        let desk=self.desk.read(cx);
        let models=desk.models.ready().count();
        let service=if desk.apps.running(){"Running"}else{"Off"};
        let mut loaded=desk.regents.account.recent();
        let pending=desk.regents.siwa.requests();
        if pending>0{
            loaded.insert(0,("SIWA",count(pending,"permission request","permission requests"),
                Area::Regents.at("siwa").detail("requests")));
        }
        let mut checks=panel(cx);
        let any=!loaded.is_empty();
        for (i,(title,note,route)) in loaded.into_iter().enumerate(){
            if i>0{checks=checks.child(divider(cx));}
            checks=checks.child(row(title,note,self.link(format!("recent-check-{i}"),"Review",route,cx),self.narrow,cx));
        }
        stack()
            .child(title("Today"))
            .child(caption(Local::now().format("%A, %B %-d").to_string(),cx))
            .child(h_flex().flex_wrap().gap_2()
                .child(button("regents-new","New draft").primary().icon(Glyph::Plus)
                    .on_click(cx.listener(|s,_,w,cx|s.new_regents_draft("today",String::new(),String::new(),w,cx))))
                .child(self.link("regents-all","Gallery",Area::Regents.home(),cx)))
            .when(any,|v|v.child(section("From your last checks")).child(checks))
            .child(self.recent_regents(cx))
            .child(self.regents_drafts(None,cx))
            .child(section("On this device"))
            .child(panel(cx)
                .child(row("Connections",desk.prefs.network(),self.link("regents-privacy","Settings",Area::Settings.home(),cx),self.narrow,cx))
                .child(divider(cx))
                .child(row("Local models",count(models,"ready model","ready models"),self.link("regents-models","Manage",Area::Local.at("models"),cx),self.narrow,cx))
                .child(divider(cx))
                .child(row("Local API",service,self.link("regents-apps","Review",Area::Apps.at("api"),cx),self.narrow,cx)))
    }

    pub(super) fn regents_header(&self,p:&'static Item,cx:&Context<Self>)->Div{
        let bar=h_flex().w_full().min_w_0().gap_2()
            .child(div().flex_1().min_w_0().child(title(p.title.clone())))
            .child(self.app_pin(p,cx));
        stack().child(bar).child(caption(p.detail.clone(),cx))
    }

    pub(super) fn regents_helpers(&self,p:&'static Item,cx:&Context<Self>)->Div{
        h_flex().gap_2().flex_wrap().child(button("regents-write",if p.kind=="patchbay"{"Draft question"}else{"New draft"})
                    .on_click(cx.listener(move|s,_,w,cx|{
                        let text=match p.kind{
                            "patchbay"=>"What I expected\n\nWhat happened\n\nWhat I tried\n",
                            "keyfleet"=>"Progress\n\nNext steps\n\nHelp needed\n",
                            "techtree"=>"Question\n\nEvidence\n\nCaveats\n",
                            _=>""
                        };
                        let title=if p.kind=="patchbay"{
                            let phrase=s.regents.lookups.patch.read(cx).value();
                            let query=lookup::Query::new(regents_work::Operation::Fixes,phrase.trim());
                            if query.issue().is_none(){query.term}else{String::new()}
                        }else{String::new()};
                        s.new_regents_draft(p.kind,title,text.into(),w,cx);
                    })))
                .child(button("regents-how","Ask locally").ghost().on_click(cx.listener(move|s,_,w,cx|{
                    s.isolated_chat(p.title.clone(),format!("How can I get started with {} in Cloak? The app description says “{}” Give me a short plan, and tell me when a step needs current information.",p.title,p.detail),w,cx);
                })))
    }
}
