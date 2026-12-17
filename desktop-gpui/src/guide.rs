use crate::{Area, Route, Workspace, ui::*};
use gpui_kit::component::text::{RangeHighlight, TextViewState, TextViewStyle};
use rust_embed::RustEmbed;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(RustEmbed)]
#[folder = "../docs/offline/"]
struct Manual;

#[derive(Deserialize)]
struct Manifest { pages: Vec<Page> }

#[derive(Deserialize, Default)]
struct Heading { title: String, anchor: String }

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub key: String,
    pub title: String,
    pub group: String,
    pub aliases: Vec<String>,
    headings: Vec<Heading>,
    relative_file: String,
    sha256: String,
    #[serde(skip)]
    body: String,
    #[serde(skip)]
    index: String,
}

impl Page {
    pub fn route(&self, query: &str) -> Route {
        let query = query.trim();
        let mut route = Area::Help.at(&self.key);
        if !query.is_empty() {
            let lower = query.to_lowercase();
            if self.body.to_lowercase().contains(&lower) {
                route.detail = Some(query.into());
            } else if self.key == "cloak/desktop-workflow" {
                let heading = match lower.as_str() {
                    "my changes disappeared" => "Where did my files go",
                    "linux checks unavailable" => "Linux checks",
                    _ => "",
                };
                if !heading.is_empty() { route.detail = Some(heading.into()); }
            }
        }
        route
    }
}

pub struct Guide {
    pub pages: Vec<Page>,
}

const RECOVERY: &str = "# Using Cloak offline\n\nOpen **Settings → General** and choose **Local only**. Strict offline also stops downloads. The [project list](cloak://local/projects) shows which folders you chose. Review a proposal in Chat before saving. If an editor changed the original, check the current file before trying again.";

impl Guide {
    pub fn bundled() -> Self {
        let mut pages = Manual::get("manifest.json")
            .and_then(|file| serde_json::from_slice::<Manifest>(&file.data).ok())
            .map_or_else(Vec::new, |manifest| manifest.pages);
        if pages.is_empty() {
            pages.push(Page { key: "cloak/desktop-workflow".into(), title: "Offline recovery".into(), group: "Start".into(), ..Default::default() });
        }
        for page in &mut pages {
            page.body = Manual::get(&page.relative_file)
                .filter(|file| hex::encode(Sha256::digest(&file.data)) == page.sha256)
                .and_then(|file| String::from_utf8(file.data.into_owned()).ok())
                .unwrap_or_else(|| RECOVERY.into());
            page.body = page.body.lines().map(|line| {
                if line.starts_with('#') { line.split(" {#").next().unwrap_or(line) } else { line }
            }).collect::<Vec<_>>().join("\n");
        }
        pages.sort_by_key(|page| page.key != "cloak/desktop-workflow");
        pages.push(Page {
            key: "cloak/licenses".into(), title: "Licenses and notices".into(), group: "Reference".into(),
            body: [include_str!("../../THIRD_PARTY_NOTICES.md"), "## Onefold", include_str!("../notices/Onefold.txt"),
                "## Lucide", include_str!("../notices/Lucide.txt")].join("\n\n"), ..Default::default()
        });
        for p in &mut pages {
            p.index = format!("{} {} {} {}", p.group, p.title, p.aliases.join(" "), p.body).to_lowercase();
        }
        Self { pages }
    }

    pub fn get(&self, key: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.key == key)
    }

    pub fn results(&self, query: &str) -> Vec<&Page> {
        let query = query.trim().to_lowercase();
        let mut pages: Vec<_> = self.pages.iter().filter(|p| query.split_whitespace().all(|term| p.index.contains(term))).collect();
        if !query.is_empty() {
            pages.sort_by_cached_key(|p| {
                if p.aliases.iter().any(|a| a.to_lowercase() == query) { 0 }
                else if p.title.to_lowercase().contains(&query) { 1 }
                else if p.headings.iter().any(|h| h.title.to_lowercase().contains(&query)) { 2 }
                else if p.index.contains(&query) { 3 } else { 4 }
            });
        }
        pages
    }

    fn destination(&self, target: &str, current: &str) -> Option<Route> {
        if let Some(route) = Route::from_url(target) { return Some(route); }
        let target = target.strip_prefix("https://regents.sh").unwrap_or(target);
        let (path, anchor) = target.split_once('#').unwrap_or((target, ""));
        let path = if path.is_empty() { current } else { path.trim_end_matches('/') };
        let page = self.pages.iter().find(|p| p.key == path || p.aliases.iter().any(|a| a == path))?;
        let mut route = Area::Help.at(&page.key);
        if let Some(heading) = page.headings.iter().find(|h| h.anchor == anchor) { route.detail = Some(heading.title.clone()); }
        Some(route)
    }
}

pub struct Reader {
    pub document: Entity<TextViewState>,
    pub find: Entity<InputState>,
    pub searching: bool,
    pub index: usize,
    pub total: usize,
}

// The bundled manual uses pipe tables. Stack their cells so Find reveals the
// actual match at any width. Keep the original Markdown for Copy Page.
fn guide_text(source:&str)->String{
    fn cells(row:&str)->Vec<&str>{row.trim().trim_matches('|').split('|').map(str::trim).collect()}
    source.split("\n\n").map(|block|{
        let mut lines=block.lines();
        let Some(first)=lines.next().filter(|line|line.starts_with('|')) else{return block.to_owned();};
        let headers=cells(first);
        let Some(rule)=lines.next()else{return block.to_owned();};
        if !rule.contains("---")||!rule.chars().all(|c|"|:- ".contains(c)){return block.to_owned();}
        let mut text=String::new();
        for row in lines{
            let values=cells(row);
            if values.len()!=headers.len(){return block.to_owned();}
            for (label,value) in headers.iter().zip(values){
                text.push_str(&format!("**{label}**  \n{value}\n\n"));
            }
            text.push_str("---\n\n");
        }
        text
    }).collect::<Vec<_>>().join("\n\n")
}

impl Reader {
    pub fn new(text: &str, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let document = cx.new(|cx| TextViewState::markdown(&guide_text(text), cx).selectable(true).scrollable(true));
        if document.read(cx).is_parsing() {
            let mut ready = false;
            cx.observe(&document, move |this, doc, cx| {
                if !ready && !doc.read(cx).is_parsing() {
                    ready = true;
                    if this.reader.as_ref().is_some_and(|reader| reader.document == doc && reader.searching) {
                        this.find_match(0, cx);
                    }
                }
            }).detach();
        }
        let find = filter_field("Find",window,cx);
        cx.subscribe_in(&find, window, |this, _, event, _, cx| {
            match event {
                InputEvent::Change => this.find_match(0, cx),
                InputEvent::PressEnter { shift, .. } => this.find_match(if *shift {-1} else {1}, cx),
                _ => {}
            }
        }).detach();
        Self { document, find, searching: false, index: 0, total: 0 }
    }
}

impl Workspace {
    pub fn open_reader(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.route.area != Area::Help || self.reader.is_some() { return; }
        let desk = self.desk.clone();
        let text = desk.read(cx).guide.get(&self.route.key).map_or(RECOVERY, |p| p.body.as_str()).to_owned();
        let mut reader = Reader::new(&text, window, cx);
        if let Some(query) = &self.route.detail {
            reader.searching = true;
            let query = query.clone();
            reader.find.update(cx, |input, cx| input.set_value(query, window, cx));
        }
        self.reader = Some(reader);
        self.find_match(0, cx);
    }

    fn find_match(&mut self, direction: isize, cx: &mut Context<Self>) {
        let Some(reader) = self.reader.as_mut() else { return; };
        let query = reader.find.read(cx).value();
        let doc = reader.document.read(cx).rendered_text();
        let mut ranges = Vec::new();
        if !query.trim().is_empty() && let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(query.trim())).case_insensitive(true).build() {
            ranges.extend(pattern.find_iter(doc.as_str()).map(|m| m.range()));
        }
        reader.total = ranges.len();
        let current = if direction == 0 || ranges.is_empty() {0} else {
            (reader.index as isize + direction).rem_euclid(ranges.len() as isize) as usize
        };
        reader.index = current;
        reader.document.update(cx, |doc, cx| {
            let _ = doc.set_range_highlights(ranges.iter().enumerate().map(|(i, r)| {
                RangeHighlight::new(r.clone(), if i == current {rgba(0xf7b43599)} else {rgba(0xf6d44255)})
            }), cx);
            if let Some(first) = ranges.get(current) { let _ = doc.reveal_range(first.clone(), cx); }
        });
        cx.notify();
    }

    pub(crate) fn close_find(&mut self,w:&mut Window,cx:&mut Context<Self>){
        if let Some(reader)=&mut self.reader{
            reader.searching=false;
            reader.find.update(cx,|field,cx|field.set_value("",w,cx));
            self.route.detail=None;
            self.find_match(0,cx);
            w.focus(&self.focus,cx);
        }
    }

    pub(crate) fn find_on_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.on_welcome(){self.palette(window,cx);return;}
        if self.find_media(window,cx){return;}
        if self.route.area==Area::Settings {self.find_settings(window,cx);return;}
        if self.route.area==Area::Chat&&self.desk.read(cx).chats.items.get(&self.chat.id).is_some_and(|c|!c.turns.is_empty()){
            self.history_sheet(true,window,cx);
        }else if self.route==crate::opening::route()&&self.incoming.pending()>1{
            self.incoming_query.update(cx,|f,cx|{f.focus(window,cx);f.select_all(window,cx);});
            self.scroll.set_offset(point(px(0.),px(0.)));
        }else if let Some((field,anchor))=self.page_filters.borrow().iter()
            .filter(|(f,_)|f.read(cx).focus_handle(cx).is_rendered(window))
            .min_by_key(|(f,_)|!f.read(cx).focus_handle(cx).is_focused(window)){
            field.update(cx,|f,cx|{f.focus(window,cx);f.select_all(window,cx);});
            anchor.scroll_to(window,cx);
            cx.notify();
        }else if self.route==Area::Local.at("files"){
            self.scroll.set_offset(point(px(0.),px(0.)));
            cx.notify();
        }else if let Some(reader) = self.reader.as_mut() {
            reader.searching = true;
            reader.find.update(cx, |s, cx| { s.focus(window, cx); s.select_all(window, cx); });
            cx.notify();
        } else {
            self.palette(window, cx);
        }
    }

    pub fn follow_link(&mut self, href: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(route) = self.desk.read(cx).guide.destination(href, &self.route.key) {
            self.go(route, window, cx);
            return;
        }
        let raw = if href.starts_with('/') && !href.starts_with("//") {
            format!("https://regents.sh{href}")
        } else { href.to_owned() };
        let Ok(url) = url::Url::parse(&raw) else { self.notice("This link isn’t available in the guide.", cx); return; };
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() || url.host_str().is_none() {
            self.notice("This kind of link can’t open here.", cx);
            return;
        }
        let desk = self.desk.clone();
        let address = url.to_string();
        crate::ui::modal(window,cx,480.,move|dialog, _, cx| {
            let offline = desk.read(cx).prefs.offline;
            let address = address.clone();
            let to_copy = address.clone();
            let shared = desk.clone();
            dialog.title("External link")
                .child(div().text_sm().child(address.clone()))
                .when(offline, |d| d.child(caption("Strict offline is on. You can copy this address.", cx)))
                .child(h_flex().gap_2().flex_wrap().justify_end()
                    .child(button("copy-link", "Copy link").on_click(move |_, w, cx| { copy(to_copy.clone(), cx); w.close_dialog(cx); }))
                    .when(!offline, |h| h.child(button("open-link", "Open in browser").primary().on_click(move |_, w, cx| {
                        if !shared.read(cx).prefs.offline { cx.open_url(&address); }
                        w.close_dialog(cx);
                    }))))
        });
    }

    pub fn rich(&self, view: TextView, cx: &Context<Self>) -> TextView {
        let weak = cx.weak_entity();
        let mut table=StyleRefinement::default();
        table.overflow.x=Some(Overflow::Scroll);
        view.style(TextViewStyle::default().table(table)).selectable(true).image_source(|_| ImageSource::from("icons/file.svg"))
            .code_block_actions(|block, _, _| {
                let text = block.code();
                tool("copy.code", Glyph::Copy, "Copy code").on_click(move |_, _, cx| copy(text.to_string(), cx))
            })
            .on_link_click(move |href, _, w, cx| {
                let _ = weak.update(cx, |this, cx| this.follow_link(href, w, cx));
            })
    }

    pub fn guide_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(reader) = self.reader.as_ref() else { return div().into_any_element() };
        let search_open = reader.searching;
        let matches = if reader.total == 0 { "No matches".into() } else { format!("{} of {}", reader.index+1, reader.total) };
        let body = self.rich(TextView::new(&reader.document), cx).scrollable(true);
        v_flex().size_full().min_h_0().min_w_0().items_center()
            .child(h_flex().w_full().flex_row_dir(cx).flex_shrink_0().gap(px(5.)).px(px(10.)).py(px(5.)).border_b_1().border_color(cx.theme().border)
                .when_else(search_open, |r| r
                    .child(div().flex_1().min_w_0().child(search("guide.find", &reader.find, "Find on page")))
                    .when(!self.narrow, |h| h.child(caption(matches.clone(), cx)))
                    .child(tool("prev-match", Glyph::ChevronUp, "Previous match").disabled(reader.total<2).on_click(cx.listener(|s, _, _, cx| s.find_match(-1, cx))))
                    .child(tool("next-match", Glyph::ChevronDown, "Next match").disabled(reader.total<2).on_click(cx.listener(|s, _, _, cx| s.find_match(1, cx))))
                    .child(tool("close-find", Glyph::X, "Close find").on_click(cx.listener(|s, _, w, cx| s.close_find(w,cx)))), |r| r
                    .child(caption(match (self.route.key == "cloak/desktop-workflow", self.narrow) {
                        (true, true) => "Offline guide", (false, true) => "Reference",
                        (true, false) => "Desktop guide  ·  Available offline",
                        (false, false) => "Reference guide  ·  Features vary by build"
                    }, cx).min_w_0().flex_1())
                    .child(tool("find", Glyph::Search, "Find on page").on_click(cx.listener(|s, _, w, cx| s.find(w, cx))))
                    .child(tool("copy-guide", Glyph::Copy, "Copy page").on_click(cx.listener(|s, _, _, cx| {
                        if let Some(page) = s.desk.read(cx).guide.get(&s.route.key) {
                            copy(page.body.clone(), cx);
                            s.notice("Page copied", cx);
                        }
                    })))))
            .when(self.narrow&&search_open&&!reader.find.read(cx).value().trim().is_empty(),|v|v.child(caption(matches,cx)))
            .child(div().flex_1().min_h_0().w_full().max_w(px(860.)).px(if self.narrow {px(12.)} else {px(30.)}).py_3().child(body))
            .into_any_element()
    }
}
