use super::*;

impl MediaView{
    pub(super) fn slider(cx:&mut Context<Workspace>)->Entity<SliderState>{
        let slider=cx.new(|_|SliderState::new().min(0.).max(1.).step(1.));
        cx.subscribe(&slider,|s,_,event:&SliderEvent,cx|{
            s.media.scrubbing=matches!(event,SliderEvent::Change(_));
            if let SliderEvent::Release(value)=event
                && let Some(player)=s.desk.read(cx).audio.player()
                && Some(&player.item)==s.route.detail.as_ref(){
                player.seek(value.start().round()as u32);
            }
            cx.notify();
        }).detach();
        slider
    }
}

impl Workspace{
    pub(super) fn play_at(&mut self,time:u32,w:&mut Window,cx:&mut Context<Self>){
        let Some(scan)=&self.media.scan else{return;};
        let Some(item)=self.route.detail.as_ref().and_then(|id|scan.item(id))else{return;};
        let id=item.id.clone();
        if let Some(player)=self.desk.read(cx).audio.player().filter(|p|p.item==id){
            player.seek(time);
            if player.paused{player.pause(false);}
            return;
        }
        if self.audio_busy(cx){return;}
        self.media.scrubbing=false;
        self.media.watch=Some(cx.observe_in(&self.desk,w,move|s,d,w,cx|{
            if s.media.scrubbing{return;}
            let Some(player)=d.read(cx).audio.player().filter(|p|p.item==id&&p.length>0)else{return;};
            let (length,at)=(player.length as f32,player.at as f32);
            s.media.slider.update(cx,|slider,cx|{
                if slider.max_value()!=length{slider.set_max(length,w,cx);}
                if slider.value().start()!=at{slider.set_value(at,w,cx);}
            });
        }));
        self.desk.update(cx,|d,cx|d.play_media(&scan.folder,item,time,cx));
    }

    pub(super) fn player(&self,item:&Item,cx:&Context<Self>)->Div{
        let d=self.desk.read(cx);
        let active=d.audio.player().filter(|p|p.item==item.id);
        let at=active.map_or(0,|p|if self.media.scrubbing{self.media.slider.read(cx).value().start()as u32}else{p.at});
        let length=active.map_or(item.seconds.unwrap_or_default(),|p|p.length);
        let progress=if length>0{at as f32/length as f32}else{0.};
        let mut body=panel(cx).p_3().gap_2();
        let peaks=&item.readout.waveform;
        if !peaks.is_empty(){
            let max=*peaks.iter().max().unwrap_or(&1).max(&1) as f32;
            body=body.child(h_flex().flex_row_dir(cx).items_center().w_full().min_w_0().h(px(48.)).gap(px(1.)).children(peaks.iter().enumerate().map(|(i,peak)|{
                let height=2.+44.*(*peak as f32/max).sqrt();
                let played=(i as f32)<progress*peaks.len() as f32;
                div().min_w_0().flex_1().rounded(px(2.)).h(px(height))
                    .bg(if played{cx.theme().link}else{cx.theme().muted_foreground.opacity(0.53)})
            })));
        }
        if audio::platform().is_err(){return body.child(caption("Playback needs the Mac media helper.",cx));}
        let Some(player)=active else{
            let busy=self.audio_busy(cx);
            return body.child(h_flex().flex_row_dir(cx).gap_2().flex_wrap()
                .child(button("play-recording","Play").primary().icon(Glyph::Play).disabled(busy)
                    .on_click(cx.listener(|s,_,w,cx|s.play_at(0,w,cx))))
                .when(busy,|v|v.child(caption("Finish the current audio or review the unsaved transcript first.",cx).max_w_full())));
        };
        if player.length==0{return body.child(caption("Checking the original recording…",cx));}
        let elapsed=audio::duration(at);
        let total=audio::duration(length);
        let left=audio::duration(length.saturating_sub(at));
        let pause=!player.paused;
        let seek=|time|{
            let id=player.item.clone();
            cx.listener(move|s,_,_,cx|{
                if let Some(p)=s.desk.read(cx).audio.player().filter(|p|p.item==id){p.seek(time);}
            })
        };
        let (toggle,stop)=(item.id.clone(),item.id.clone());
        body=body.child(Slider::new(&self.media.slider).w_full().accessibility_label(format!("Playback position · {elapsed} of {total}")))
            .child(h_flex().flex_row_dir(cx).w_full().flex_wrap().gap_2().justify_between()
                .child(section(format!("{elapsed} / {total}"))).child(caption(format!("{left} left"),cx).max_w_full()))
            .child(h_flex().flex_row_dir(cx).gap_2().flex_wrap()
                .child(button("pause-recording",if pause{"Pause"}else{"Resume"}).primary().icon(if pause{Glyph::Pause}else{Glyph::Play})
                    .on_click(cx.listener(move|s,_,_,cx|{
                        if let Some(p)=s.desk.read(cx).audio.player().filter(|p|p.item==toggle){p.pause(pause);}
                    })))
                .child(button("player-back","−10s").disabled(at==0).accessibility_label("Back ten seconds").on_click(seek(at.saturating_sub(10))))
                .child(button("player-forward","+10s").disabled(at>=length).accessibility_label("Forward ten seconds").on_click(seek(at.saturating_add(10))))
                .child(button("player-start","Restart").on_click(seek(0)))
                .child(tool("stop-recording",Glyph::Square,"Stop playback").on_click(cx.listener(move|s,_,_,cx|{
                    s.desk.update(cx,|d,cx|{
                        if d.audio.player().is_some_and(|p|p.item==stop){d.audio=crate::voice::Audio::Idle;cx.notify();}
                    });
                }))));
        if let Some((time,line))=item.readout.text.lines().filter_map(audio::timestamp).take_while(|(t,_)|*t<=at).last(){
            body=body.child(caption(format!("{} · {}",audio::duration(time),brief(line,180)),cx));
        }
        body
    }
}
