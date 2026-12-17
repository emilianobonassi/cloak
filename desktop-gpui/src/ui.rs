pub use gpui_kit::{
    assets::IconName as Glyph, component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, Theme, ThemeMode, WindowExt,
        button::{Button, ButtonVariants}, scroll::{Scrollable,ScrollableElement}, h_flex, input::{Input, InputEvent, InputState},
        live_region::LiveRegion, text::TextView, v_flex,
    },
    prelude::FluentBuilder, *,
};
pub use gpui_kit::base::{StyledExt as _, LogicalStyledExt as _};
use unicode_segmentation::UnicodeSegmentation;
use gpui_kit::component::{dialog::Dialog,input::{Textarea,TextareaState}};

/// Enter belongs to the active control. Only explicit form actions dismiss the dialog.
pub fn modal(w:&mut Window,cx:&mut App,width:f32,build:impl Fn(Dialog,&mut Window,&mut App)->Dialog+'static){
    w.open_dialog(cx,move|dialog,w,cx|{
        let width=(w.viewport_size().width-px(22.)).min(px(width));
        let short=w.viewport_size().height<w.rem_size()*14.;
        // Plain Kit titles supply the dialog name. Keep them opposite the localized close button.
        build(dialog.w(width).text_start(cx).p(px(14.)).when(short,|d|d.py(px(8.)).gap(px(5.))).on_ok(|_,_,cx|{cx.propagate();false}),w,cx)
    });
}

pub fn dismiss(id:&'static str,label:&'static str)->Button{
    button(id,label).on_click(|_,w,cx|w.close_dialog(cx))
}

pub fn limit_issue(label:&str,len:usize,max:usize)->Option<String>{
    (len>max).then(||format!("{label} · {} over limit",number(len-max)))
}

pub fn form_footer(cancel:&'static str,issue:Option<String>,cx:&App,submit:Button)->Div{
    let submit=submit.when(issue.is_some(),|b|b.disabled(true));
    v_flex().w_full().min_w_0().gap_2()
        .when_some(issue,|v,text|v.child(LiveRegion::new("form-issue",text).w_full().text_xs().text_color(cx.theme().danger)))
        .child(h_flex().flex_row_dir(cx).gap_2().flex_wrap().justify_end().child(dismiss(cancel,"Cancel")).child(submit))
}

pub fn name_action(dialog:Dialog,field:&Entity<InputState>,button:Button,enabled:bool,save:impl Fn(&mut Window,&mut App)+'static)->(Dialog,Button){
    let apply=std::rc::Rc::new(move|w:&mut Window,cx:&mut App|{w.close_dialog(cx);save(w,cx);});
    let submit=apply.clone();
    let field=field.clone();
    (dialog.on_ok(move|_,w,cx|{
        if !field.focus_handle(cx).is_focused(w){cx.propagate();}else if enabled{submit(w,cx);}
        false
    }),
        button.primary().disabled(!enabled).on_click(move|_,w,cx|apply(w,cx)))
}

pub fn chevron(next:bool,cx:&App)->Glyph{
    if next!=base::LayoutDirection::global(cx).is_rtl(){Glyph::ChevronRight}else{Glyph::ChevronLeft}
}

pub fn icon(glyph: Glyph) -> Icon {
    Icon::new(glyph).size(px(16.))
}

pub fn tool(id: impl Into<ElementId>, glyph: Glyph, title: impl Into<SharedString>) -> Button {
    let title = title.into();
    Button::new(id).small().ghost().size(px(29.)).p_0().flex_shrink_0().child(icon(glyph)).accessibility_label(title.clone()).tooltip(title)
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().label(label)
}

pub fn caption(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_xs().line_height(rems(1.12)).text_color(cx.theme().muted_foreground).child(text.into())
}

pub fn title(text: impl Into<SharedString>) -> Div {
    div().text_size(rems(1.45)).line_height(rems(1.9)).font_semibold().child(text.into())
}

pub fn section(text: impl Into<SharedString>) -> Div {
    div().text_sm().line_height(rems(1.3)).font_semibold().child(text.into())
}

pub fn panel(cx: &App) -> Div {
    v_flex().w_full().min_w_0().flex_shrink_0().rounded(px(12.)).border_1()
        .border_color(cx.theme().border).bg(cx.theme().background)
}

pub fn divider(cx: &App) -> Div {
    div().mx_4().h(px(1.)).bg(cx.theme().border).flex_shrink_0()
}

pub fn row(label: impl Into<SharedString>, note: impl Into<SharedString>, control: impl IntoElement, narrow: bool, cx: &App) -> Div {
    let note = note.into();
    h_flex().w_full().min_w_0().py_3().px(px(16.)).gap_3()
        .when_else(narrow, |el| el.flex_col().gap_2().when_else(base::LayoutDirection::global(cx).is_rtl(),|e|e.items_end(),|e|e.items_start()),|el|el.flex_row_dir(cx))
        .child(v_flex().min_w_0().gap_0p5()
            .when_else(narrow, |el| el.w_full(), |el| el.flex_1())
            .child(div().w_full().text_sm().child(label.into()))
            .when(!note.is_empty(), |el| el.child(caption(note, cx))))
        .child(control)
}

pub fn columns(narrow:bool,cx:&App,cells:impl IntoIterator<Item=Div>)->Div{
    h_flex().flex_row_dir(cx).w_full().min_w_0().items_stretch().gap_3().when(narrow,|r|r.flex_col())
        .children(cells.into_iter().map(|item|item.when(!narrow,|r|r.flex_1())))
}

pub fn action_row(id: impl Into<ElementId>, glyph: Glyph, label: impl Into<SharedString>, description: impl Into<SharedString>, cx: &App) -> Button {
    let label = label.into();
    let description = description.into();
    Button::new(id).ghost().w_full().h_auto().p_0().accessibility_label(label.clone())
        .child(h_flex().w_full().min_w_0().px_3().py_2().gap_3().flex_row_dir(cx)
            .child(icon(glyph).text_color(cx.theme().muted_foreground))
            .child(v_flex().flex_1().min_w_0().gap_0p5()
                .child(div().text_sm().truncate().child(label))
                .when(!description.is_empty(), |el| el.child(caption(description, cx).truncate())))
            .child(icon(chevron(true,cx)).text_color(cx.theme().muted_foreground)))
}

/// Page numbers are zero-based until displayed. The parent owns the selection.
pub fn pager<I:Into<ElementId>,F:Fn(&ClickEvent,&mut Window,&mut App)+'static>(
    [prev,next]:[I;2],unit:&str,index:usize,pages:usize,select:impl Fn(usize)->F,cx:&App,
)->Div{
    h_flex().flex_row_dir(cx).min_w_0().gap_1().flex_wrap()
        .child(tool(prev,chevron(false,cx),format!("Previous {unit}")).disabled(index==0)
            .on_click(select(index.saturating_sub(1))))
        .child(caption(format!("{} / {}",number(index+1),number(pages)),cx)
            .min_w(rems(1.12*number(pages).len() as f32+0.95)).text_center())
        .child(tool(next,chevron(true,cx),format!("Next {unit}")).disabled(index+1>=pages)
            .on_click(select(index+1)))
}

pub fn sidebar_color(cx: &App) -> Hsla {
    cx.theme().sidebar
}

pub fn crown(size: f32, cx: &App) -> Div {
    let unit = size / 5.4;
    let color = cx.theme().foreground;
    v_flex().gap(px(unit * 0.1)).flex_shrink_0().children(
        [[true, false, true, false, true], [true; 5], [true; 5]].map(|row| {
            h_flex().gap(px(unit * 0.1)).children(row.map(|visible| {
                div().size(px(unit)).rounded(px(unit * 0.095)).when(visible, |cell| cell.bg(color))
            }))
        })
    )
}

pub fn brief(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = line.graphemes(true);
    let mut out = chars.by_ref().take(max).collect::<String>();
    if chars.next().is_some() { out.push('…'); }
    out
}

pub fn middle(text:&str, width:usize)->String {
    let units=text.graphemes(true).collect::<Vec<_>>();
    if units.len()<=width {return text.into();}
    let start=width/3;
    format!("{}…{}",units[..start].concat(),units[units.len()-(width-start)..].concat())
}

pub fn number(n:usize)->String {
    let mut digits = n.to_string();
    let mut at = digits.len();
    while at > 3 {
        at -= 3;
        digits.insert(at, ',');
    }
    digits
}
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", number(n), if n == 1 { one } else { many })
}

/// Keep the visit's scroll position and let Kit reveal controls reached by keyboard.
pub fn tracked(id:impl Into<ElementId>,handle:&ScrollHandle)->Stateful<Div>{
    use gpui_kit::component::scroll::{Scrollbar,ScrollbarAxis};
    Scrollbar::bind_scroll_parent(div().id(id).overflow_y_scroll().track_scroll(handle),
        std::rc::Rc::new(handle.clone()),ScrollbarAxis::Vertical)
}

pub fn page_scroll(id: impl Into<ElementId>, scroll: &ScrollHandle, narrow: bool, cx: &App) -> Stateful<Div> {
    tracked(id,scroll).size_full().min_w_0().min_h_0()
        .bg(sidebar_color(cx)).p(if narrow { px(14.) } else { px(24.) })
}

pub fn stack() -> Div {
    v_flex().w_full().min_w_0().max_w(px(840.)).mx_auto().gap_4().pb_6()
}

// Keep the caret in view when a long single-line value scrolls in an RTL window.
pub fn text_field(field:&Entity<InputState>)->Input{Input::new(field).text_align(TextAlign::Left)}
fn form_height(w:&Window)->Pixels{
    (sheet_height(w)-w.rem_size()*2.5).max(px(88.))
}
pub fn form_sheet(id:&'static str,w:&Window)->Scrollable<Div>{sheet(id,w).max_h(form_height(w))}
// Bounded text areas normally indent on Tab. In forms, keep the dialog's tab order.
pub fn form_editor(area:Textarea)->Div{
    use gpui_kit::component::input::{IndentInline,OutdentInline};
    div().w_full().min_w_0().flex_shrink_0()
        .capture_action(|_:&IndentInline,w,cx|{w.focus_next(cx);cx.stop_propagation()})
        .capture_action(|_:&OutdentInline,w,cx|{w.focus_prev(cx);cx.stop_propagation()})
        .child(area)
}
pub fn form_text(field:&Entity<TextareaState>,label:&'static str,w:&Window)->Div{
    let rem=w.rem_size();
    let height=(form_height(w)-rem*2.65).clamp(rem*2.4,rem*10.);
    form_editor(Textarea::new(field).h(height).text_align(TextAlign::Left).aria_label(label))
}
pub fn filter_field(hint:&'static str,w:&mut Window,cx:&mut App)->Entity<InputState>{
    cx.new(|cx|InputState::new(w,cx).clean_on_escape().placeholder(hint))
}
pub fn search(id: &'static str, field: &Entity<InputState>, label: &'static str) -> Input {
    text_field(field).id(id).aria_label(label).w_full().small().prefix(icon(Glyph::Search)).cleanable(true)
}

pub fn copy(text: impl Into<String>, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}
/// Keep controls reachable when the window is short or the font size changes.
pub fn sheet_height(w:&Window)->Pixels{
    (w.viewport_size().height*0.66).min(w.viewport_size().height-px(136.)-w.rem_size()*2.5).max(px(80.))
}
pub fn sheet(id:&'static str,w:&Window)->Scrollable<Div>{
    div().min_w_0().w_full().max_h(sheet_height(w)).overflow_y_scrollbar().id(id)
}
pub fn compact_label(w:&Window,full:&'static str,short:&'static str)->&'static str {
    if w.viewport_size().width<w.rem_size()*20. {short} else {full}
}
pub struct Browse {
    pub field:Entity<InputState>,
    page:std::rc::Rc<std::cell::Cell<usize>>,
}

impl Browse {
    const PAGE_SIZE:usize=12;
    pub fn reveal(&self,index:usize){self.page.set(index/Self::PAGE_SIZE);}
    pub fn new(w:&mut Window,cx:&mut Context<crate::Workspace>)->Self {
        let field=filter_field("Search",w,cx);
        let page=std::rc::Rc::new(std::cell::Cell::new(0));
        let current=page.clone();
        cx.subscribe(&field,move|_,_,e,cx|if matches!(e,InputEvent::Change){current.set(0);cx.notify();}).detach();
        Self{field,page}
    }

    pub fn clear(&self,w:&mut Window,cx:&mut App){
        self.reset();
        self.field.update(cx,|f,cx|f.set_value("",w,cx));
    }
    pub fn reset(&self){self.page.set(0);}
    pub fn query(&self,cx:&App)->String {self.field.read(cx).value().trim().to_lowercase()}

    pub fn page<'a,T>(&self,rows:&'a [T],view:&crate::Workspace,cx:&Context<crate::Workspace>)->(Div,&'a [T]){
        let size=Self::PAGE_SIZE;
        let pages=rows.len().div_ceil(size);
        let page=self.page.get().min(pages.saturating_sub(1));
        let start=page*size;
        self.page.set(page);
        let mut tools=v_flex().gap_2().min_w_0().w_full().child(view.page_search("record-filter",&self.field,"Filter results"));
        if pages>1{
            let current=self.page.clone();
            let select=cx.listener(move|_,next:&usize,_,cx|{current.set(*next);cx.notify();});
            tools=tools.child(h_flex().flex_row_dir(cx).flex_wrap().gap_2()
                .child(caption(count(rows.len(),"result","results"),cx))
                .child(view.pages("paging",page,pages,select,cx)));
        }
        if rows.is_empty(){tools=tools.child(caption("No matching results.",cx));}
        (tools,&rows[start..(start+size).min(rows.len())])
    }
}
// Bound the amount of selectable text shaped in a frame. Keep all source bytes available.
impl crate::Workspace {
    pub fn pages(&self,id:&'static str,index:usize,total:usize,
        select:impl Fn(&usize,&mut Window,&mut App)+'static,cx:&App)->AnyElement{
        use gpui_kit::component::pagination::Pagination;
        if !self.narrow{
            return Pagination::new(id).small().total_pages(total).current_page(index+1)
                .on_click(move|page,w,cx|select(&(page-1),w,cx)).into_any_element();
        }
        let select=std::rc::Rc::new(select);
        let jump=|page:usize|{let select=select.clone();move|_:&ClickEvent,w:&mut Window,cx:&mut App|select(&page,w,cx)};
        let rtl=base::LayoutDirection::global(cx).is_rtl();
        h_flex().flex_row_dir(cx).gap_1().flex_wrap().max_w_full()
            .child(tool(format!("{id}-first"),if rtl{Glyph::ChevronsRight}else{Glyph::ChevronsLeft},"First page")
                .disabled(index==0).on_click(jump(0)))
            .child(pager([format!("{id}-previous"),format!("{id}-next")],"page",index,total,jump,cx))
            .child(tool(format!("{id}-last"),if rtl{Glyph::ChevronsLeft}else{Glyph::ChevronsRight},"Last page")
                .disabled(index+1==total).on_click(jump(total-1))).into_any_element()
    }

    pub fn page_search(&self,id:&'static str,field:&Entity<InputState>,label:&'static str)->Stateful<Div>{
        let anchor=ScrollAnchor::for_handle(self.scroll.clone());
        self.page_filters.borrow_mut().push((field.clone(),anchor.clone()));
        div().id(format!("filter.{id}")).min_w_0().w_full().anchor_scroll(Some(anchor)).child(search(id,field,label))
    }

    pub fn text_sections(&self,id:&str,text:&str,cx:&Context<Self>)->Div{
        use gpui_kit::base::SelectableText;
        const STEP:usize=16_384;
        let part=self.reading.get(id).copied().unwrap_or(0);
        let mut slices=Vec::new();
        let mut rest=text;
        while rest.len()>STEP {
            let cap=rest.floor_char_boundary(STEP);
            let split=rest[..cap].rfind('\n').map(|i|i+1).filter(|p|*p>=STEP/2)
                .or_else(||rest[..cap].rfind(char::is_whitespace).filter(|pos|*pos>=STEP/2)).unwrap_or(cap);
            slices.push(&rest[..split]);rest=&rest[split..];
        }
        slices.push(rest);
        let part=part.min(slices.len()-1);
        let mut box_=v_flex().w_full().min_w_0().gap_2();
        if slices.len()>1{
            let navigate=|next:usize|{
                let key=id.to_string();
                cx.listener(move|s,_,_,cx|{s.reading.insert(key.clone(),next);cx.notify();})
            };
            box_=box_.child(pager([format!("back-part-{id}"),format!("next-part-{id}")],"section",part,slices.len(),navigate,cx));
        }
        box_.child(div().w_full().text_sm().line_height(rems(1.48)).child(SelectableText::new(SharedString::from(format!("{id}-{part}")),slices[part].to_string())))
    }
}
/// The same licensed identity artwork ships on each platform.
pub fn brand(key:&str,size:f32,cx:&App)->AnyElement{
    use std::{sync::{LazyLock,Arc},collections::HashMap};
    use rust_embed::RustEmbed;
    #[derive(RustEmbed)]
    #[folder="../app/Sources/RegentsCloak/Resources/Logos/"]
    struct Marks;
    static IMAGES:LazyLock<HashMap<String,Arc<Image>>>=LazyLock::new(||Marks::iter().filter_map(|name|{
        let path=name.strip_suffix(".png")?;
        let bytes=Marks::get(&name)?.data.into_owned();
        Some((path.to_owned(),Arc::new(Image::from_bytes(ImageFormat::Png,bytes))))
    }).collect());
    let variant=if cx.theme().is_dark(){"dark"}else{"light"};
    if let Some(asset)=IMAGES.get(key).or_else(||IMAGES.get(&format!("{key}-{variant}"))){
        let plate=if cx.theme().is_dark()&&matches!(key,"prime"|"akashml"|"chutes"|"antseed"|"pearl"|"arkhai"|"privacy-pools"|"molecule"){
            Some(0xf2f2f4)
        }else if !cx.theme().is_dark()&&key=="boundless"{Some(0x202125)}else{None};
        let inner=if plate.is_some(){size*0.78}else{size};
        div().size(px(size)).rounded(px(size*0.23)).flex_shrink_0().flex().justify_center().items_center()
            .when_some(plate,|el,bg|el.bg(rgb(bg)))
            .child(img(asset.clone()).size(px(inner)).object_fit(ObjectFit::Contain)).into_any_element()
    }else{
        icon(Glyph::Cloud).size(px(size)).text_color(cx.theme().muted_foreground).into_any_element()
    }
}
