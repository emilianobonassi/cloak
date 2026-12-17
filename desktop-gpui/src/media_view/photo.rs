use super::*;
use gpui_kit::component::scroll::{Scrollbar,ScrollbarAxis};
use std::{cell::Cell,rc::Rc};

impl Workspace{
    pub(super) fn expand_image(&mut self,id:String,photo:media::Readout,w:&mut Window,cx:&mut Context<Self>){
        let Some(picture)=photo.thumbnail else{self.notice("No preview available for this image.",cx);return;};
        let (width,height)=photo.pixels.unwrap_or((1,1));
        let weak=cx.weak_entity();
        let scale=Rc::new(Cell::new(1.0_f32));
        let boxes=Rc::new(Cell::new(true));
        let scroll=ScrollHandle::new();
        w.open_dialog(cx,move|dialog,w,cx|{
            let rem=w.rem_size().as_f32();
            let viewport=w.viewport_size();
            let compact=viewport.width<w.rem_size()*22.;
            let wide=(viewport.width.as_f32()-26.).min(1450.);
            let dialog=dialog.text_start(cx).on_ok(|_,_,cx|{cx.propagate();false}).title("Image").p(px(12.)).w(px(wide));
            let finish=dismiss("close-image","Done");
            let owner=weak.upgrade();
            let available=owner.as_ref().map(|owner|owner.read(cx)).and_then(|s|{
                let item=s.media.scan.as_ref()?.item(&id)?;
                (s.route.detail.as_ref()==Some(&id)).then_some((&item.readout,&s.media.reader.chosen))
            });
            let Some((readout,chosen))=available else{
                return dialog.child(caption("This preview is no longer available.",cx)).child(finish);
            };
            let regions=&readout.regions;
            let view_width=(wide-28.).max(120.);
            let view_height=(viewport.height.as_f32()-104.-rem*if compact{7.3}else{4.5}).max(96.);
            let fit=(view_width/width as f32).min(view_height/height as f32);
            let size=scale.get();
            let (shown_w,shown_h)=(width as f32*fit*size,height as f32*fit*size);
            let mut image=div().relative().w(px(shown_w)).h(px(shown_h)).flex_shrink_0()
                .child(img(picture.clone()).w_full().h_full().object_fit(ObjectFit::Contain));
            if boxes.get(){
                let mut lines=readout.text.lines();
                for (i,&[x,y,width,height]) in regions.iter().enumerate(){
                    let on=chosen.contains(&i);
                    let color=cx.theme().link;
                    let weak=weak.clone();
                    image=image.child(base::Button::new(("image-line",i)).aria_toggled(on.into()).absolute().cursor_pointer()
                        .accessibility_id(format!("image-line-{i}")).accessibility_label(format!("Line {} · {}",i+1,brief(lines.next().unwrap_or_default(),84)))
                        .focus_visible(move|v|v.border_2().border_color(color).bg(color.opacity(0.27)))
                        .left(relative(x)).top(relative(y)).w(relative(width)).h(relative(height))
                        .border_1().border_color(color.opacity(if on{1.}else{0.58}))
                        .bg(color.opacity(if on{0.34}else{0.05})).hover(move|v|v.bg(color.opacity(0.21)))
                        .on_click(move|_,w,cx|{
                            let _=weak.update(cx,|s,cx|{s.media.reader.mark(i,!on);cx.notify();});
                            w.refresh();
                        }));
                }
            }
            let zoom=|to:f32|{
                let (scale,scroll)=(scale.clone(),scroll.clone());
                let target=chosen.first().and_then(|i|regions.get(*i)).copied();
                move|_:&ClickEvent,w:&mut Window,_:&mut App|{
                    let offset=scroll.offset();
                    let [x,y]=if let Some([left,top,width,height])=target{
                        [shown_w/size*(left+width/2.),shown_h/size*(top+height/2.)]
                    }else{[(shown_w.min(view_width)/2.-offset.x.as_f32())/size,(shown_h.min(view_height)/2.-offset.y.as_f32())/size]};
                    scale.set(to);
                    scroll.set_offset(point(px((view_width/2.-x*to).min(0.)),px((view_height/2.-y*to).min(0.))));
                    w.refresh();
                }
            };
            let toggle=boxes.clone();
            let mut controls=h_flex().flex_row_dir(cx).w_full().gap_1().flex_wrap()
                .child(button("photo-fit","Fit").disabled(size==1.).on_click(zoom(1.)))
                .child(button("photo-out","−").accessibility_label("Zoom out").disabled(size<=1.).on_click(zoom((size/2.).max(1.))))
                .child(button("photo-in","+").accessibility_label("Zoom in").disabled(size>=8.).on_click(zoom((size*2.).min(8.))))
                .when(!regions.is_empty(),|v|v.child(button("photo-boxes","Text").selected(boxes.get())
                    .accessibility_label("Show recognized text boxes").on_click(move|_,w,_|{toggle.set(!toggle.get());w.refresh();})));
            if !compact{controls=controls.child(caption(format!("{}×",size),cx));}
            let area=div().id("image-scroll").w_full().h(px(view_height)).flex().track_scroll(&scroll).overflow_scroll()
                .when(shown_w<=view_width,|v|v.justify_center())
                .when(shown_h<=view_height,|v|v.items_center())
                .bg(cx.theme().sidebar).child(image);
            let area=Scrollbar::bind_scroll_parent(area,Rc::new(scroll.clone()),ScrollbarAxis::Both);
            dialog.child(controls).child(area).child(h_flex().flex_row_dir(cx).w_full().gap_2().justify_between()
                .child(caption(if regions.is_empty(){format!("{width} × {height} px")}
                    else if compact{format!("{} selected",number(chosen.len()))}
                    else{format!("{} selected · Click a line or use Tab and Space to select it.",number(chosen.len()))},cx).flex_1().min_w_0())
                .child(finish))
        });
    }
}
