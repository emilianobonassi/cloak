use crate::{Workspace,chat::fresh,ui::*,workbench::Document,yukon::{Pane,Pin,Study,stamp}};
use cloak_core::yukon::{YukonReceipt as Receipt,YukonRequest,YukonParetoPoint as Pair};
use gpui_kit::component::chart::LineChart;
use std::sync::Arc;
use uuid::Uuid;

fn result(row:&Receipt)->String{
    if !row.objective_values.is_empty(){
        return format!("Objectives · {}",row.objective_values.iter().map(ToString::to_string).collect::<Vec<_>>().join(" / "));
    }
    if let Some(text)=&row.score{return format!("Score · {text}");}
    "No official score".into()
}
fn current(pin:&Pin,study:&Study)->String{
    let mut msg=format!("Saved result from {}.",stamp(&pin.seen));
    if let Some(h)=&study.history{
        let observed=match h.rows.iter().find(|r|r.id==pin.row.id){
            None=>"Missing from results",
            Some(row)if serde_json::to_vec(row).ok()==serde_json::to_vec(&pin.row).ok()=>"Matches results",
            Some(_)=>"Changed in results",
        };
        msg.push_str(&format!(" {observed} dated {}.",stamp(&h.read)));
    }
    msg
}

impl Workspace{
    pub fn submissions(&self,item:&Study,ready:bool,cx:&Context<Self>)->Div{
        let t=&item.data.track;
        let track_id=t.id;
        let eval_key=t.eval_key.clone();
        let status=item.history.as_ref().map(|h|format!("{} · {}",count(h.rows.len(),"receipt","receipts"),stamp(&h.read)))
            .unwrap_or_else(||"Reads public receipts for this challenge. Rankings require accepted scores under the same rules.".into());
        let mut body=stack().child(panel(cx).child(row("Official results",status,button("yukon-results",if item.history.is_some(){"Refresh"}else{"Read results"}).primary()
            .disabled(!ready).on_click(cx.listener(move|s,_,w,cx|s.read_yukon(YukonRequest::History{track_id,eval_key:eval_key.clone(),request_id:Some(fresh())},w,cx))),self.narrow,cx)));
        if let Some(pin)=&item.data.pinned{
            body=body.child(caption(current(pin,item),cx));
        }
        let Some(h)=&item.history else{return body;};
        if h.rows.is_empty(){return body.child(caption("No submissions have been returned yet.",cx));}
        let board=&h.board;
        let pareto=!board.pareto_points.is_empty();
        let scalar=!board.frontier.is_empty();
        let first=board.pareto_points.first().map(|v|v.id).or_else(||board.frontier.last().map(|v|v.id));
        let mut controls=h_flex().flex_wrap().gap_2();
        if let Some(id)=first{
            controls=controls.child(button("yukon-chart",if pareto{"Compare objectives"}else if h.unranked{"Observations"}else{"Score history"})
                .on_click(cx.listener(move|s,_,_,cx|s.show_yukon(Pane::Chart,Some(id),cx))));
        }
        let leaders=if pareto{board.pareto_points.iter().filter(|p|p.on_frontier).map(|p|p.id).collect::<Vec<_>>()}else{board.leader_ids.clone()};
        if !leaders.is_empty()||item.leaders{
            for (i,label) in ["All submissions",if pareto{"Frontier"}else{"Top solvers"}].into_iter().enumerate(){
                controls=controls.child(button(("standing-view",i),label).when_else((i==1)==item.leaders,|b|b.primary(),|b|b.ghost()).on_click(cx.listener(move|s,_,_,cx|{
                    if let Some(a)=s.study_mut(){a.leaders=i==1;a.browse.reset();}cx.notify();
                })));
            }
        }
        if !pareto&&!scalar||h.unranked{
            if let Some(reason)=&board.unranked_reason{body=body.child(caption(reason.clone(),cx));}
        }
        if pareto||scalar{body=body.child(controls);}
        let q=item.browse.query(cx);
        let mut rows=h.rows.iter().filter(|r|!item.leaders||leaders.contains(&r.id))
            .filter(|r|q.is_empty()||format!("{} {} {} {} {}",r.solver,r.id,r.decision,result(r),r.promotion_status.as_deref().unwrap_or("")).to_lowercase().contains(&q)).collect::<Vec<_>>();
        if item.leaders{rows.sort_by_key(|r|leaders.iter().position(|id|*id==r.id));}
        let (bar,visible)=item.browse.page(&rows,self.narrow,cx);
        let mut list=panel(cx);
        for(i,r)in visible.iter().enumerate(){
            let id=r.id;
            if i>0{list=list.child(divider(cx));}
            let mut name=brief(&r.solver,58);
            if item.leaders&&!pareto&&let Some(index)=leaders.iter().position(|v|*v==id){name=format!("{}   {name}",index+1);}
            let date=r.created_at.as_deref().map(stamp).unwrap_or_default();
            let score=if self.narrow&&r.objective_values.is_empty()&&let Some(score)=&r.score{
                crate::yukon::compact_score(score)
            }else{brief(&result(r),87)};
            list=list.child(row(name,format!("{} · {}\n{}",brief(&r.decision,30),score,date),button(("see-result",i),"Receipt")
                .on_click(cx.listener(move|s,_,_,cx|s.show_yukon(Pane::Receipt,Some(id),cx))),self.narrow,cx));
        }
        body.child(bar).when(!visible.is_empty(),|v|v.child(list))
    }

    pub fn receipt(&self,item:&Study,cx:&Context<Self>)->Div{
        let Some(row)=item.picked()else{return stack().child(caption("This receipt is absent from the loaded results.",cx));};
        let mut tools=h_flex().flex_wrap().gap_2();
        if item.selected.is_some(){
            tools=tools.child(button("yukon-pin","Save receipt").primary().on_click(cx.listener(|s,_,_,cx|{
                if let Some(a)=s.study()&&let Some(h)=&a.history&&let Some(r)=a.picked(){
                    let mut data=a.data.clone();
                    data.pinned=Some(Pin{row:r.clone(),seen:h.read.clone()});
                    s.keep_work(Document::Study(Arc::new(data)),cx);
                }
            })));
            let id=row.id;
            if item.history.as_ref().is_some_and(|h|h.board.frontier.iter().any(|p|p.id==id)||h.board.pareto_points.iter().any(|p|p.id==id)){
                tools=tools.child(button("find-point","Show in chart").on_click(cx.listener(move|s,_,_,cx|s.show_yukon(Pane::Chart,Some(id),cx))));
            }
        }
        let mut body=stack();
        if let Some(pin)=&item.data.pinned&&pin.row.id==row.id{
            body=body.child(caption(current(pin,item),cx));
            if item.selected.is_none()&&item.history.as_ref().is_some_and(|h|h.rows.iter().any(|r|r.id==row.id)){
                let id=row.id;
                tools=tools.child(button("current-version","View latest").on_click(cx.listener(move|s,_,_,cx|s.show_yukon(Pane::Receipt,Some(id),cx))));
            }
        }
        if let Some(exact)=row.score.clone(){
            tools=tools.child(button("copy-score","Copy score").on_click(cx.listener(move|s,_,_,cx|{copy(exact.clone(),cx);s.notice("Exact score copied.",cx);})));
        }
        let mut info=vec![format!("Receipt · {}",row.id),format!("Track · {}",row.benchmark_id)];
        if !row.objective_values.is_empty()&&let Some(score)=&row.score{info.push(format!("Score · {score}"));}
        for(axis,value)in item.data.track.objectives.as_deref().unwrap_or_default().iter().zip(&row.objective_values){
            info.push(format!("{} · {}",axis.name,value));
        }
        info.extend(row.details.iter().map(|l|l.text.clone()));
        let text=info.join("\n\n");
        let reference=row.id.to_string();
        tools=tools.child(button("copy-receipt","Copy ID").on_click(cx.listener(move|s,_,_,cx|{copy(reference.clone(),cx);s.notice("Submission ID copied.",cx);})));
        let stages=[
            ("Submitted",row.created_at.as_deref().map(stamp).unwrap_or_else(||"Date unavailable".into()),row.submitted_rev.as_deref()),
            ("Evaluation",format!("{} · {}",row.decision,result(row)),row.evaluated_rev.as_deref()),
            ("Promotion",row.promotion_status.clone().unwrap_or_else(||"No status reported".into()),row.promoted_rev.as_deref()),
        ];
        let mut list=panel(cx);
        for(i,(title,status,reference))in stages.into_iter().enumerate(){
            if i>0{list=list.child(divider(cx));}
            let detail=reference.map(|v|format!("{}\n{}",brief(&status,160),middle(v,36))).unwrap_or_else(||brief(&status,160));
            list=list.child(crate::ui::row(title,detail,div(),self.narrow,cx));
        }
        body.child(section(brief(&row.solver,96))).child(tools).child(list)
            .child(self.text_sections(&format!("result-{}",row.id),&format!("{}\n\n{text}",result(row)),cx))
    }

    pub fn chart(&self,item:&Study,cx:&Context<Self>)->Div{
        let Some(h)=&item.history else{return stack().child(caption("Read results to see a chart.",cx));};
        let b=&h.board;
        let pareto=!b.pareto_points.is_empty();
        let ids:Vec<Uuid>=if pareto{b.pareto_points.iter().map(|p|p.id).collect()}else{b.frontier.iter().map(|p|p.id).collect()};
        let Some(index)=ids.iter().position(|id|Some(*id)==item.selected)else{return stack().child(caption("No chart point is selected.",cx));};
        let id=ids[index];
        let previous=ids[index.saturating_sub(1)];
        let next=ids[(index+1).min(ids.len()-1)];
        let mut card=panel(cx).p_4().gap_3();
        let summary;
        if pareto{
            let pair=&b.pareto_points[index];
            let axes=item.data.track.objectives.as_deref().unwrap_or_default().iter().take(2).enumerate().map(|(i,o)|{
                let name=if i==0{"X"}else{"Y"};
                format!("{name} · {} ({})",brief(&o.name,45),if o.direction=="+"{"maximize"}else{"minimize"})
            }).collect::<Vec<_>>().join("     ");
            summary=format!("{} · {} / {}{}",brief(&pair.solver,50),pair.x,pair.y,if pair.on_frontier{" · Frontier"}else{""});
            card=card.child(section("Trade-offs")).child(caption(axes,cx))
                .when(item.data.track.objectives.as_ref().is_some_and(|v|v.len()>2),|a|a.child(caption("This projection compares only the first two objectives.",cx))).child(self.scatter(&b.pareto_points,id,cx))
                .child(caption("Larger points mark the frontier. Select a dot or use Previous and Next.",cx));
        }else{
            let p=&b.frontier[index];
            summary=format!("{} · {}{}",brief(&p.solver,50),p.score_text,if p.is_record{" · Record"}else{""});
            let data=b.frontier.iter().enumerate().map(|(i,p)|(i+1,p.clone())).collect::<Vec<_>>();
            let plot=LineChart::new(data).id("standings").x(|v|v.0.to_string()).y(|v|v.1.score_value)
                .name("Official score").accessibility_label("Official scores in submission order").appear(false)
                .linear().dot().x_axis(!self.narrow).x_tick_count(6).y_axis(!self.narrow).y_tick_count(4)
                .tooltip_title(|v|SharedString::from(brief(&v.1.solver,40)))
                .tooltip_value(|v,_|SharedString::from(v.1.score_text.clone()))
                .reference_line(p.score_value).stroke(cx.theme().primary);
            card=card.child(section(if h.unranked{"Unranked observations"}else{"Score history"}))
                .child(caption(if h.unranked{"Earliest to latest · Evaluation unknown. These scores may use different rules.".into()}else{format!("Earliest to latest · {}",item.data.track.measure)},cx))
                .child(div().w_full().min_w_0().h(px(166.)).child(plot));
        }
        let tools=h_flex().flex_wrap().gap_2()
            .child(button("point-prev","Previous").disabled(index==0).on_click(cx.listener(move|s,_,_,cx|s.show_yukon(Pane::Chart,Some(previous),cx))))
            .child(button("point-next","Next").disabled(index+1==ids.len()).on_click(cx.listener(move|s,_,_,cx|s.show_yukon(Pane::Chart,Some(next),cx))))
            .child(button("point-view","Receipt").primary().on_click(cx.listener(move|s,_,_,cx|s.show_yukon(Pane::Receipt,Some(id),cx))));
        card.child(section(summary)).child(caption(format!("Point {} of {} shown · up to 200 results",index+1,ids.len()),cx)).child(tools)
    }
    fn scatter(&self,points:&[Pair],selected:Uuid,cx:&Context<Self>)->Div{
        fn axis(values:impl Iterator<Item=f64>)->impl Fn(f64)->f32{
            let (low,high)=values.fold((f64::INFINITY,f64::NEG_INFINITY),|(lo,hi),v|(lo.min(v),hi.max(v)));
            move|value|if low==high||!(high-low).is_finite(){0.5}else{((value-low)/(high-low)) as f32}
        }
        let x=axis(points.iter().map(|p|p.x));let y=axis(points.iter().map(|p|p.y));
        let mut graph=div().w_full().h(px(174.)).relative().bg(cx.theme().muted).rounded_lg();
        for i in 1..4{graph=graph.child(div().absolute().top(relative(i as f32/4.)).w_full().h(px(1.)).bg(cx.theme().border));}
        for (i,p)in points.iter().enumerate().rev(){
            let id=p.id;let active=id==selected;
            let d=if active{14.}else if p.on_frontier{10.}else{6.};
            graph=graph.child(div().absolute().id(("tradeoff",i)).left(relative(0.04+0.92*x(p.x))).top(relative(0.06+0.88*(1.-y(p.y))))
                .size(px(d)).rounded_full().ml(px(-d/2.)).mt(px(-d/2.)).cursor_pointer()
                .bg(if active{cx.theme().foreground}else if p.on_frontier{cx.theme().primary}else{cx.theme().muted_foreground})
                .on_click(cx.listener(move|s,_,_,cx|s.show_yukon(Pane::Chart,Some(id),cx))));
        }
        graph
    }
}
