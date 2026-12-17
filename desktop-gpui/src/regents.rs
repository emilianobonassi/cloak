//! Regents keeps public searches in each window. Only explicit saves, stars and
//! owner-approved connections belong to the shared desk.
use crate::{Area, Desk, Workspace, library::Archive, ui::*};
use cloak_core::regents_work::{self, Item};
use std::{collections::{BTreeMap, BTreeSet}, path::Path, sync::{Arc, LazyLock}};
use uuid::Uuid;
use gpui_kit::component::radio::{Radio,RadioGroup};

mod account;
mod drafts;
mod defend;
mod gallery;
mod lookup;
mod mobile;
mod public;
mod siwa;
use drafts::{Editor, Draft};

static PRODUCTS: LazyLock<Vec<Item>> = LazyLock::new(|| {
    let mut entries = regents_work::catalog();
    for p in &mut entries {
        p.detail=match p.kind{
            "mobile"=>{
                p.title="Mobile & Devices".into();
                "Pair a phone over Tailscale or review saved conversations."
            }
            "siwa"=>"Manage agent identities, pairing and app permissions on this device.",
            "autolaunch"=>"Inspect public auctions and stocks. Check current terms on the web.",
            "patchbay"=>"Find known fixes and community threads or draft a question.",
            "techtree"=>"Compare experiments and publications or review your orders.",
            _=>continue
        }.into();
    }
    entries.push(Item {
        kind: "account", title: "Account".into(),
        detail: "Link this device. Check your inbox, directory and Techtree orders.".into(),
        ..Item::default()
    });
    entries
});

fn label_text(field:&Entity<gpui_kit::component::input::TextareaState>,cx:&App)->String{
    field.read(cx).value().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn name_advice(name:&str,cx:&App)->Option<Div>{
    (!cloak_core::PrivacyShield::detect_secrets(name).is_empty()).then(||
        caption("This name may contain sensitive text. Choose a different one before sharing.",cx).text_color(cx.theme().foreground).font_semibold())
}

/// Keep full addresses in the expanded review, with a short hint for repeated names.
fn address_hint(address:&str)->String{
    let value=address.trim();
    let Some((start,_))=value.char_indices().rev().nth(5)else{return String::new()};
    format!(" · Address …{}",&value[start..])
}

fn product(key:&str)->Option<&'static Item> { PRODUCTS.iter().find(|entry|entry.kind==key) }

/// Shared across windows. Never hydrate this from the active production profile.
#[derive(Default)]
pub struct Shelf {
    service:mobile::Lease,
    account:account::Store,
    siwa:siwa::Identities,
    drafts:BTreeMap<Uuid,Arc<Draft>>,
    pub(crate) pinned:BTreeSet<String>,
    loading:bool,
    saving:BTreeSet<Uuid>,
    error:Option<&'static str>,
}

#[derive(Clone,Copy,PartialEq)]
enum Quote { None, Titles, Details }

pub struct Regents {
    quote:Quote,
    mobile:mobile::Mobile,
    account:account::View,
    agents:siwa::Agents,
    defend:defend::Defend,
    lookups:lookup::Lookups,
    filter:Entity<InputState>,
    notes:Browse,
    editors:BTreeMap<Uuid,Editor>,
    discard:Option<(Uuid,Option<Uuid>,bool)>,
}

impl Regents {
    pub fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        let filter = cx.new(|cx| InputState::new(w,cx).placeholder("Find a Regents app"));
        cx.subscribe_in(&filter,w,|s,_,e,w,cx|match e{
            InputEvent::PressEnter{..} => {
                if let Some(entry)=s.matching_apps(cx).first(){s.open_product(entry.kind,w,cx);}
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();
        Self{filter,quote:Quote::Details,mobile:mobile::Mobile::new(w,cx),account:account::View::new(w,cx),agents:siwa::Agents::new(w,cx),defend:Default::default(),lookups:lookup::Lookups::new(w,cx),notes:Browse::new(w,cx),editors:BTreeMap::new(),discard:None}
    }
    pub fn stop(&mut self){
        self.mobile.stop();
        self.account.close();
        self.agents.close();
        self.lookups.stop();
        self.defend.chooser=None;
        self.discard=None;
    }
}

impl Workspace {
    fn ask_regents(&self,topic:String,question:String,titles:&'static str,truncated:bool,cx:&Context<Self>)->Div{
        let choices=[(Quote::None,"No text"),(Quote::Titles,titles),(Quote::Details,if truncated{"Excerpt"}else{"Details"})];
        let radios=RadioGroup::horizontal("regents-context").min_w_0()
            .when(self.narrow,|v|v.w_full().flex_none())
            .selected_index(choices.iter().position(|(option,_)|*option==self.regents.quote))
            .children(choices.into_iter().enumerate().map(|(i,(_,title))|Radio::new(("regents-quote",i)).small()
                .label(title).accessibility_label(format!("Chat context, {title}"))))
            .on_change(cx.listener(move|s,&i:&usize,_,cx|{s.regents.quote=choices[i].0;cx.notify();}));
        let ask=h_flex().w_full().min_w_0().gap_3()
            .when(self.narrow,|v|v.flex_col().items_start())
            .child(caption("Chat context",cx)).child(radios);
        ask.child(button("regents-ask","Ask locally")
            .on_click(cx.listener(move|s,_,w,cx|s.isolated_chat(topic.clone(),question.clone(),w,cx))))
    }

    pub fn sync_regents(&mut self, cx:&App) {
        self.regents.mobile.sync(self.desk.read(cx));
        self.regents.account.sync(self.desk.read(cx));
        self.regents.agents.sync(self.desk.read(cx));
        self.regents.lookups.sync(self.desk.read(cx));
        if let Some((id,revision,_))=self.regents.discard
            && self.desk.read(cx).regents.drafts.get(&id).map(|n|n.revision)!=revision{
            self.regents.discard=None;
        }
    }

    pub fn regents_page(&self,cx:&Context<Self>)->AnyElement{
        let page=if let Some(id)=self.route.detail.as_deref().and_then(|v|v.strip_prefix("note-")).and_then(|v|v.parse::<Uuid>().ok()){
            self.regents_editor(id,cx)
        }else if let Some(id)=self.route.detail.as_deref().and_then(|v|v.strip_prefix("ref-")).and_then(|v|v.parse::<Uuid>().ok()){
            self.regents_reference(id,cx)
        }else{
            match self.route.key.as_str(){
                "gallery"=>self.regents_gallery(cx),
                "today"=>self.regents_today(cx),
                key=>match product(key){
                    Some(entry)=>{
                        let body=self.regents_header(entry,cx);
                        let page=match key{
                            "keyfleet"|"patchbay"|"autolaunch"|"techtree"|"chainagent"|"protocol"=>self.regents_public(body,entry,cx),
                            "siwa"=>self.siwa_page(body,cx),
                            "account"=>self.regents_account(body,cx),
                            "mobile"=>self.regents_mobile(body,cx),
                            "defend"=>self.regents_defend(body,cx),
                            _=>body
                        };
                        page.child(self.regents_drafts(Some(entry.kind),cx))
                    }
                    None=>self.regents_gallery(cx)
                }
            }
        };
        page_scroll("regents-page",&self.scroll,self.narrow,cx).child(page).into_any_element()
    }
}


/// Keep the information needed to distinguish records visible at large text sizes.
fn entry_button(id:impl Into<ElementId>,label:&str,note:&str,glyph:Glyph,narrow:bool,cx:&App)->Button{
    Button::new(id).ghost().w_full().h_auto().p_0()
        .accessibility_label(format!("{label}. {note}"))
        .child(h_flex().w_full().min_w_0().gap_3().px_3().py_3()
            .when(!narrow,|v|v.child(div().size(px(30.)).rounded(px(8.)).bg(cx.theme().sidebar)
                .flex_shrink_0().flex().items_center().justify_center()
                .child(icon(glyph).text_color(cx.theme().sidebar_accent_foreground))))
            .child(v_flex().flex_1().min_w_0().gap_1()
                .child(section(label.to_owned()).w_full().when_else(
                    label.split_whitespace().any(|word|word.chars().count()>if narrow{13}else{32}),
                    |v|v.truncate().text_ellipsis_middle(),|v|v.whitespace_normal().line_clamp(2)))
                .child(caption(note.to_owned(),cx).w_full().whitespace_normal())))
}


/// Draw each horizontal run on whole pixels and leave a four-module border.
fn qr(code:Arc<qrcode::QrCode>,narrow:bool)->Div{
    let side=if narrow{202.0}else{266.0};
    h_flex().w_full().justify_center().child(canvas(|_,_,_|(),move |bounds,_,w,_|{
        let modules=code.width();
        let pitch=(side/(modules+8) as f32).floor();
        let offset=(0.5*(side-modules as f32*pitch)).floor();
        let origin=bounds.origin+point(px(offset),px(offset));
        w.paint_quad(fill(bounds,rgb(0xffffff)));
        for y in 0..modules{
            let mut x=0;
            while x<modules{
                if code[(x,y)]==qrcode::Color::Light{x+=1;continue;}
                let start=x;
                while x<modules&&code[(x,y)]==qrcode::Color::Dark{x+=1;}
                let p=origin+point(px(start as f32*pitch),px(y as f32*pitch));
                w.paint_quad(fill(Bounds::new(p,size(px((x-start) as f32*pitch),px(pitch))),rgb(0)));
            }
        }
    }).size(px(side)).flex_shrink_0())
}

