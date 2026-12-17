pub use gpui_kit::{
    assets::IconName as Glyph, component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, Theme, ThemeMode, WindowExt,
        button::{Button, ButtonVariants}, h_flex, input::{Input, InputEvent, InputState},
        live_region::LiveRegion, text::TextView, v_flex,
    },
    prelude::FluentBuilder, *,
};
pub use gpui_kit::base::{StyledExt as _, LogicalStyledExt as _};
use unicode_segmentation::UnicodeSegmentation;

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

pub fn page_scroll(id: impl Into<ElementId>, scroll: &ScrollHandle, narrow: bool, cx: &App) -> Stateful<Div> {
    div().id(id).size_full().min_w_0().min_h_0().overflow_y_scroll().track_scroll(scroll)
        .bg(sidebar_color(cx)).p(if narrow { px(14.) } else { px(24.) })
}

pub fn stack() -> Div {
    v_flex().w_full().min_w_0().max_w(px(840.)).mx_auto().gap_4().pb_6()
}

pub fn search(id: &'static str, field: &Entity<InputState>, label: &'static str) -> Input {
    Input::new(field).id(id).aria_label(label).w_full().small().text_align(TextAlign::Left).prefix(icon(Glyph::Search)).cleanable(true)
}

pub fn copy(text: impl Into<String>, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}
/// Keep controls reachable when the window is short or the font size changes.
pub fn sheet(id: &'static str,w:&Window)->Stateful<Div> {
    div().id(id).min_w_0().w_full().max_h((w.viewport_size().height*0.66).min(w.viewport_size().height-px(136.)-w.rem_size()*2.5).max(px(80.))).overflow_y_scroll()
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
    pub fn reveal(&self,index:usize){self.page.set(index/Self::PAGE_SIZE+1);}
    pub fn new(w:&mut Window,cx:&mut Context<crate::Workspace>)->Self {
        let field=cx.new(|cx|InputState::new(w,cx).placeholder("Search"));
        let page=std::rc::Rc::new(std::cell::Cell::new(1));
        let current=page.clone();
        cx.subscribe(&field,move|_,_,e,cx|if matches!(e,InputEvent::Change){current.set(1);cx.notify();}).detach();
        Self{field,page}
    }

    pub fn reset(&self){self.page.set(1);}
    pub fn query(&self,cx:&App)->String {self.field.read(cx).value().trim().to_lowercase()}

    pub fn page<'a,T>(&self,rows:&'a [T],narrow:bool,cx:&Context<crate::Workspace>)->(Div,&'a [T]){
        use gpui_kit::component::pagination::Pagination;
        let size=Self::PAGE_SIZE;
        let pages=rows.len().div_ceil(size);
        let page=self.page.get().min(pages.max(1));
        let start=(page-1)*size;
        let current=self.page.clone();
        let mut tools=v_flex().gap_2().min_w_0().w_full().child(search("record-filter",&self.field,"Filter results"));
        if pages>1{
            let note=if narrow{format!("{} · {} / {}",count(rows.len(),"result","results"),number(page),number(pages))}
                else{count(rows.len(),"result","results")};
            tools=tools.child(h_flex().flex_row_dir(cx).flex_wrap().gap_2()
                .child(caption(note,cx))
                .child(Pagination::new("paging").small().total_pages(pages).current_page(page).when(narrow,|p|p.compact())
                    .on_click(cx.listener(move|_,next,_,cx|{current.set(*next);cx.notify();}))));
        }
        if rows.is_empty(){tools=tools.child(caption("No matching results.",cx));}
        (tools,&rows[start..(start+size).min(rows.len())])
    }
}
// Bound the amount of selectable text shaped in a frame. Keep all source bytes available.
impl crate::Workspace {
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
            box_=box_.child(h_flex().flex_row_dir(cx).flex_wrap().gap_2()
                .child(tool(format!("back-part-{id}"),chevron(false,cx),"Previous section").disabled(part==0).on_click(navigate(part.saturating_sub(1))))
                .child(caption(format!("{} / {}",part+1,slices.len()),cx))
                .child(tool(format!("next-part-{id}"),chevron(true,cx),"Next section").disabled(part+1==slices.len()).on_click(navigate(part+1))));
        }
        box_.child(div().w_full().text_sm().line_height(rems(1.48)).child(SelectableText::new(SharedString::from(format!("{id}-{part}")),slices[part].to_string())))
    }
}
/// Keep the system close control clear on either side, including at large type sizes.
pub fn dialog_heading(label:impl Into<SharedString>)->Div{
    div().w_full().px(px(26.)).text_center().font_semibold().child(label.into())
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
