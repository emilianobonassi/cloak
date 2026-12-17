//! The rings, the large-type list and keyboard navigation share one selection.
//! Mere pointer movement never edits a setting or reads the clipboard.
mod choices;
mod clipboard;
use crate::{Area,Desk,Intent,Workspace,ui::*};
use choices::{Action,Item,choices};
use std::{cell::Cell,rc::Rc,f32::consts::TAU};
use gpui_kit::base::plot::shape::{Arc,ArcData};

const SECTORS:[(Area,&str,&str);6]=[
    (Area::Chat,"Ask","a"),(Area::Local,"Local","l"),(Area::Cloud,"Cloud","c"),
    (Area::Private,"Private","p"),(Area::Work,"Work","w"),(Area::Regents,"Regents","r"),
];
const SLOTS:usize=5;

#[derive(Clone,Copy,Default,PartialEq,Eq)]
enum Hit {#[default] Outside,Cancel,Sector(usize),Slot(usize)}

#[derive(Clone,Copy,Default,PartialEq,Eq)]
struct Selection {sector:usize,locked:bool,hit:Hit,list:bool}

pub struct Wheel {
    opened:std::time::Instant,
    moved:Cell<bool>,
    origin:Point<Pixels>,
    owner:WeakEntity<Workspace>,
    desk:Entity<Desk>,
    focus:FocusHandle,
    cursor:Cell<Selection>,
    down:Cell<Option<(Hit,Option<Action>)>>,
    bounds:Cell<Bounds<Pixels>>,
    scroll:ScrollHandle,
    closed:Cell<bool>,
}

impl Wheel{
    fn choices(&self,cx:&App)->Vec<Item>{
        choices(SECTORS[self.cursor.get().sector].0,self.desk.read(cx))
    }
    fn set(&self,next:Selection,w:&mut Window){
        let old=self.cursor.replace(next);
        if next==old{return;}
        if old.sector!=next.sector{self.scroll.set_offset(point(px(0.),px(0.)));}
        w.refresh();
    }
    fn select(&self,sector:usize,w:&mut Window){
        self.set(Selection{sector,locked:true,hit:Hit::Sector(sector),..self.cursor.get()},w);
    }
    fn advance(&self,back:bool,w:&mut Window){
        let i=self.cursor.get().sector;
        self.select(if back{(i+5)%6}else{(i+1)%6},w);
    }
    fn flip(&self,w:&mut Window){
        let mut state=self.cursor.get();
        state.list=!state.list;
        self.down.set(None);
        self.set(state,w);
    }
    fn finish(&self,hit:Hit,w:&mut Window,cx:&mut App){
        if self.closed.get(){return;}
        let item=if let Hit::Slot(index)=hit{
            let Some(item)=self.choices(cx).into_iter().nth(index)else{return;};
            if !item.available{self.set(Selection{hit,..self.cursor.get()},w);return;}
            Some(item.action)
        }else{None};
        self.closed.set(true);
        w.close_dialog(cx);
        let _=self.owner.update(cx,|s,cx|match hit{
            Hit::Sector(i)=>s.area(SECTORS[i].0,w,cx),
            _=>if let Some(action)=item{s.from_wheel(action,w,cx)}
        });
    }
    fn tap(&self,hit:Hit,w:&mut Window,cx:&mut App){
        let state=self.cursor.get();
        if let Hit::Sector(i)=hit&&(!state.locked||state.sector!=i){
            self.select(i,w);
        }else{self.finish(hit,w,cx);}
    }
    fn keyboard(&self,event:&Keystroke,w:&mut Window,cx:&mut App){
        if self.closed.get()||!self.focus.contains_focused(w,cx){return;}
        let key=event.key.as_str();
        let mods=&event.modifiers;
        if mods.platform||mods.control||mods.alt||mods.function{return;}
        let sel=self.cursor.get();
        let rtl=base::LayoutDirection::global(cx).is_rtl();
        match key{
            "escape"=>self.finish(Hit::Cancel,w,cx),
            "enter"|"return"|"space"=>self.finish(sel.hit,w,cx),
            "tab"=>self.advance(mods.shift,w),
            "left"|"right"=>self.advance((key=="left")!=rtl,w),
            "down"|"up"=>{
                let i=match sel.hit{
                    Hit::Slot(n)=>(n+if key=="down"{1}else{SLOTS-1})%SLOTS,
                    _ if key=="up"=>SLOTS-1,
                    _=>0,
                };
                self.set(Selection{hit:Hit::Slot(i),locked:true,..sel},w);
                self.scroll.scroll_to_item(i);
            }
            "backspace"|"delete"=>match sel.hit{
                Hit::Slot(_)=>self.select(sel.sector,w),
                Hit::Sector(_)=>self.set(Selection{hit:Hit::Cancel,locked:false,..sel},w),
                _=>self.finish(Hit::Cancel,w,cx)
            }
            "m"=>self.flip(w),
            _=>if let Some(i)=SECTORS.iter().position(|s|s.2==key){
                self.select(i,w);
            }else if let Ok(n @ 1..=SLOTS)=key.parse::<usize>(){
                self.finish(Hit::Slot(n-1),w,cx);
            }else{return;}
        }
        cx.stop_propagation();
    }
    fn locate(&self,at:Point<Pixels>)->Hit{
        let bounds=self.bounds.get();
        let center=bounds.center();
        let x=(at.x-center.x).as_f32();
        let y=(at.y-center.y).as_f32();
        let r=x.hypot(y)/(bounds.size.width.as_f32()*0.5);
        if r>1.{return Hit::Outside;}
        if r<0.205{return Hit::Cancel;}
        let fraction=x.atan2(-y).rem_euclid(TAU)/TAU;
        if r<0.615 {Hit::Sector((fraction*6.).round() as usize%6)}
        else{Hit::Slot((fraction*SLOTS as f32).round() as usize%SLOTS)}
    }
    pub fn lift(&self,w:&mut Window,cx:&mut App){
        if !self.focus.contains_focused(w,cx)||self.closed.get()||!self.moved.replace(false)||self.down.get().is_some(){return;}
        if self.opened.elapsed().as_millis()<220{return;}
        let selected=self.cursor.get();
        if selected.list{return;}
        match selected.hit{
            Hit::Slot(i) if self.choices(cx)[i].deliberate()=>{},
            hit=>self.finish(hit,w,cx)
        }
    }
    fn hover(&self,hit:Hit,w:&mut Window){
        let mut next=self.cursor.get();
        if let Hit::Sector(i)=hit&&!next.locked{next.sector=i;}
        next.hit=hit;
        self.set(next,w);
    }
    fn press(&self,hit:Hit,w:&mut Window,cx:&App){
        self.hover(hit,w);
        let action=match hit{Hit::Slot(i)=>self.choices(cx).get(i).map(|t|t.action),_=>None};
        self.down.set(Some((hit,action)));
    }
    fn release(&self,hit:Hit,w:&mut Window,cx:&mut App){
        let Some((start,action))=self.down.take() else{return;};
        match hit{
            Hit::Slot(i)=>{
                let Some(item)=self.choices(cx).into_iter().nth(i)else{return;};
                if (start==hit&&action!=Some(item.action))||(start!=hit&&item.deliberate()){
                    self.hover(hit,w);
                    return;
                }
            }
            Hit::Sector(_) if start!=hit=>{
                self.finish(hit,w,cx);return;
            }
            _=>{}
        }
        self.tap(hit,w,cx);
    }
}
impl Wheel{
    fn paint(&self,bounds:Bounds<Pixels>,unavailable:Option<usize>,w:&mut Window,cx:&App){
        self.bounds.set(bounds);
        let radius=bounds.size.width.as_f32()*0.5;
        let sel=self.cursor.get();
        let t=cx.theme();
        for (n,inside,outside) in [(6,0.21,0.606),(SLOTS,0.626,1.)]{
            let slice=Arc::new().inner_radius(radius*inside).outer_radius(radius*outside);
            for index in 0..n{
                let sector=n==6;
                let hit=if sector{Hit::Sector(index)}else{Hit::Slot(index)};
                let color=if !sector&&sel.hit==hit&&unavailable==Some(index){t.muted}
                    else if sector&&sel.sector==index && sel.locked || !sector&&sel.hit==hit{t.primary}
                    else if sel.hit==hit||sector&&index==sel.sector{t.sidebar_accent}
                    else if sector{t.muted}else{t.sidebar};
                let step=TAU/n as f32;
                let mut arc=ArcData::new(&(),index,1.,(index as f32-0.5)*step,(index as f32+0.5)*step);
                arc.pad_angle=if sector{0.026}else{0.015};
                slice.paint(&arc,color,&bounds,w);
            }
        }
    }
    fn ring_label(self:&Rc<Self>,side:f32,hit:Hit,glyph:Glyph,label:&'static str,available:bool,marked:bool,cx:&App)->Div{
        let sel=self.cursor.get();
        let (i,inner,active)=match hit{
            Hit::Sector(i)=>(i,true,sel.sector==i&&sel.locked),
            Hit::Slot(i)=>(i,false,sel.hit==hit),
            _=>unreachable!()
        };
        let angle=TAU*i as f32/if inner{6.}else{SLOTS as f32};
        let r=side*if inner{0.203}else{0.397};
        let width=side*if inner{0.172}else{0.233};
        let color=if !available{cx.theme().muted_foreground}else if active{cx.theme().primary_foreground}else{cx.theme().foreground};
        let palette=self.clone();
        let key=if inner{SECTORS[i].2.to_uppercase()}else{(i+1).to_string()};
        let accessible=format!("{label}, {key}{}",if available{""}else{", unavailable"});
        div().absolute().left(px(side/2.+r*angle.sin()-width/2.)).top(px(side/2.-r*angle.cos()-27.))
            .child(Button::new((if inner{"wheel-sector"}else{"wheel-choice"},i)).ghost().p_0().w(px(width)).h(px(54.))
                .accessibility_label(accessible).aria_selected(active)
                .child(v_flex().w_full().items_center().justify_center().gap(px(4.)).text_color(color)
                    .child(h_flex().items_center().gap(px(4.))
                        .child(Icon::new(glyph).size(px(if inner{18.}else{20.})))
                        .when(marked,|r|r.child(icon(Glyph::Check).size(px(13.))))
                        .child(div().text_size(rems(0.66)).font_semibold().child(key)))
                    .child(div().w_full().truncate().text_center().text_size(rems(if inner{0.77}else{0.81})).font_semibold().child(label)))
                .on_click(move|ev,w,cx|{
                    // Mouse presses use the polar hit area, including space around a label.
                    if !matches!(ev,ClickEvent::Mouse(_)){palette.tap(hit,w,cx);}
                }))
    }
    fn rings(self:&Rc<Self>,side:f32,items:&[Item],cx:&App)->Stateful<Div>{
        let paint=self.clone();
        let unavailable=if let Hit::Slot(i)=self.cursor.get().hit && !items[i].available{Some(i)}else{None};
        let (down,up,hover,away,exit)=(self.clone(),self.clone(),self.clone(),self.clone(),self.clone());
        let mut disk=div().id("apps-wheel").relative().size(px(side)).mx_auto().flex_shrink_0().cursor_pointer()
            .child(canvas(|_,_,_|(),move|bounds,_,w,cx|paint.paint(bounds,unavailable,w,cx)).absolute().inset_0())
            .capture_any_mouse_down(move|e,w,cx|if e.button==MouseButton::Left{
                down.press(down.locate(e.position),w,cx);
            })
            .on_mouse_move(move|e,w,_|{
                let delta=e.position-hover.origin;
                if delta.x.abs()+delta.y.abs()>px(10.){hover.moved.set(true);}
                hover.hover(hover.locate(e.position),w);
            })
            .on_mouse_exit(move|_,w,_|exit.hover(Hit::Outside,w))
            .capture_any_mouse_up(move|e,w,cx|if e.button==MouseButton::Left{up.release(up.locate(e.position),w,cx)})
            .on_mouse_up_out(MouseButton::Left,move|_,w,cx|{
                if away.down.take().is_some(){away.finish(Hit::Cancel,w,cx);}
            });
        for (i,(area,label,_)) in SECTORS.into_iter().enumerate(){
            disk=disk.child(self.ring_label(side,Hit::Sector(i),area.icon(),label,true,false,cx));
        }
        for (i,item) in items.iter().enumerate(){
            disk=disk.child(self.ring_label(side,Hit::Slot(i),item.glyph,item.label,item.available,item.current,cx));
        }
        let end=self.clone();
        disk.child(div().absolute().left(px(side*0.405)).top(px(side*0.405))
            .child(Button::new("wheel.cancel").ghost().p_0().rounded_full().size(px(side*0.19))
                .accessibility_label("Cancel Apps Wheel").child(v_flex().items_center().gap_1()
                    .child(crown(22.,cx)).child(caption("Esc",cx)))
                .on_click(move|_,w,cx|end.finish(Hit::Cancel,w,cx))))
    }
    fn list(self:&Rc<Self>,height:f32,dense:bool,items:&[Item],cx:&App)->Div{
        let state=self.cursor.get();
        let (prev,next,choose)=(self.clone(),self.clone(),self.clone());
        let (area,name,key)=SECTORS[state.sector];
        v_flex().w_full().min_w_0().gap_2().child(h_flex().w_full().flex_row_dir(cx).items_center().justify_between()
            .child(tool("previous-sector",chevron(false,cx),"Previous section").on_click(move|_,w,_|prev.advance(true,w)))
            .child(button("area-home",name).ghost().icon(area.icon()).tooltip(format!("Open {} · {}",area.label(),key.to_uppercase()))
                .on_click(move|_,w,cx|choose.finish(Hit::Sector(state.sector),w,cx)))
            .child(tool("next-sector",chevron(true,cx),"Next section").on_click(move|_,w,_|next.advance(false,w))))
            .child(div().id("wheel-entries").w_full().min_w_0().max_h(px(height)).overflow_y_scroll().track_scroll(&self.scroll)
                .children(items.iter().enumerate().map(|(i,item)|{
                    let wheel=self.clone();
                    let hit=Hit::Slot(i);
                    Button::new(("wheel-entry",i)).w_full().flex_shrink_0().ghost().h_auto().p_0().tooltip(item.detail).aria_selected(state.hit==hit)
                        .when(state.hit==hit,|b|b.bg(cx.theme().sidebar_accent))
                        .accessibility_label(format!("{} · {}",item.label,item.detail)).disabled(!item.available)
                        .child(h_flex().w_full().flex_row_dir(cx).min_w_0().px(px(9.)).py(px(10.)).gap(px(10.))
                            .child(icon(item.glyph))
                            .child(v_flex().min_w_0().flex_1().gap_1().child(div().text_sm().font_semibold().whitespace_normal().w_full().child(item.label))
                                .when(!dense||!item.available,|info|info.child(caption(if dense{"Paused"}else{item.detail},cx).whitespace_normal().w_full())))
                            .when(item.current,|r|r.child(icon(Glyph::Check)))
                            .child(caption((i+1).to_string(),cx)))
                        .on_click(move|_,w,cx|wheel.finish(hit,w,cx))
                })))
    }
}

impl Workspace{
    pub fn wheel(&self,w:&mut Window,cx:&mut Context<Self>){
        if w.has_active_dialog(cx){return;}
        let popup=Rc::new(Wheel{opened:std::time::Instant::now(),moved:Cell::new(false),origin:w.mouse_position(),owner:cx.weak_entity(),desk:self.desk.clone(),focus:cx.focus_handle(),cursor:Cell::default(),
            down:Cell::default(),bounds:Cell::default(),scroll:ScrollHandle::new(),closed:Cell::new(false)});
        self.desk.update(cx,|d,_|d.quick.wheel=Some((w.window_handle(),Rc::downgrade(&popup))));
        let keys=popup.clone();
        let watch=cx.intercept_keystrokes(move|event,w,cx|keys.keyboard(&event.keystroke,w,cx));
        let initial=Cell::new(true);
        w.open_dialog(cx,move|dialog,w,cx|{
            let _=&watch;
            if initial.replace(false){w.focus(&popup.focus,cx);}
            let state=popup.cursor.get();
            let vw=w.viewport_size().width.as_f32();
            let vh=w.viewport_size().height.as_f32();
            let em=w.rem_size().as_f32();
            let side=(vw-80.).min(vh-155.).min(510.);
            let possible=side>=25.5*em;
            let rings=possible&&!state.list;
            let items=popup.choices(cx);
            let (area,name,_)=SECTORS[state.sector];
            let hint=match state.hit{
                Hit::Slot(i)=>format!("{}  ·  {}",items[i].label,items[i].detail),
                Hit::Sector(i) if state.locked&&state.sector==i=>format!("Enter to open {}  ·  ↑ ↓ to choose an action",area.label()),
                Hit::Sector(i)=>format!("Select {} to lock the outer ring",SECTORS[i].1),
                Hit::Cancel=>"Release here or press Esc to cancel".into(),
                Hit::Outside if state.locked=>format!("{name}  ·  ↑ ↓ to choose an action"),
                Hit::Outside=>"← → to browse  ·  ↑ ↓ to choose  ·  Enter to open".into()
            };
            let (toggle,exit)=(popup.clone(),popup.clone());
            let compact=vw<em*16. || vh<em*16.;
            let label=if compact{"Apps"}else{"Apps Wheel"};
            let lift=popup.clone();
            let mut body=v_flex().w_full().min_w_0().gap(px(9.)).track_focus(&popup.focus)
                .on_key_up(move|e,w,cx|if e.keystroke.key=="space"{lift.lift(w,cx);})
                .child(h_flex().flex_row_dir(cx).w_full().gap_2()
                    .child(div().flex_1().min_w_0().text_sm().font_semibold().child(label))
                    .when(possible,|r|r.child(tool("wheel-mode",if rings{Glyph::List}else{Glyph::CircleDot},if rings{"Show as a list · M"}else{"Show the wheel · M"})
                        .on_click(move|_,w,_|toggle.flip(w))))
                    .child(tool("wheel-close",Glyph::X,"Close Apps Wheel").on_click(move|_,w,cx|exit.finish(Hit::Cancel,w,cx))));
            if rings{
                body=body.child(popup.rings(side,&items,cx))
                    .child(LiveRegion::new("wheel-description",hint).w_full().text_center().text_sm().h(px(40.)).line_height(rems(1.2)));
            }else{
                let available=(vh-106.-em*3.6).clamp(94.,440.);
                body=body.child(popup.list(available,available<em*7.||vw<em*12.,&items,cx));
            }
            dialog.centered().w(px(if rings{side+38.}else{(vw-24.).min(440.)})).p(px(13.)).close_button(false).child(body)
        });
    }
}
