use crate::{Workspace,Desk,project::{Project,ReviewState,Change},ui::*};
use notify::{RecursiveMode,Watcher};
use std::{collections::{BTreeSet,HashMap,HashSet},path::Path,time::Duration};

type Changed=HashMap<String,HashSet<String>>;

pub struct ProjectWatch{
    generation:String,
    groups:Vec<(String,bool)>,
    changed:Changed,
    pub live:bool,
    _task:Task<()>,
}

impl ProjectWatch {
    pub fn differs(&self,operation:&str,file:&str)->bool {
        self.changed.get(operation).is_some_and(|files|files.contains(file))
    }

    // Watch just the parent folders of reviewed files, only while the project is on screen.
    pub fn follow(slot:&mut Option<Self>,desk:&Entity<Desk>,chat_id:&str,cx:&mut Context<Workspace>){
        let chat=&desk.read(cx).chats.items[chat_id];
        let Some(project)=chat.project.as_ref().filter(|p|p.attached()&&!p.read_only&&chat.mode==crate::chat::Mode::Agent) else{*slot=None;return};
        let tracked=||chat.turns.iter().flat_map(|t|t.reviews())
            .filter(|r|r.identity==project.identity&&matches!(r.state,ReviewState::Proposed|ReviewState::Saved));
        let groups=tracked().map(|r|(r.operation.clone(),r.state==ReviewState::Saved)).collect::<Vec<_>>();
        if groups.is_empty(){*slot=None;return}
        if slot.as_ref().is_some_and(|s|s.generation==project.generation&&s.groups==groups){return}
        let generation=project.generation.clone();
        let checks=tracked().map(|r|(r.operation.clone(),r.changes.iter()
            .map(|c|if r.state==ReviewState::Saved{c.reversed()}else{c.clone()}).collect())).collect();
        let snapshot=std::sync::Arc::new(Snapshot{project:project.clone(),checks});
        let task=cx.spawn(async move|weak,cx|{
            let (signal,events)=smol::channel::bounded(1);
            let setup=snapshot.clone();
            let watcher=smol::unblock(move||setup.watch(signal)).await;
            loop {
                let files=snapshot.clone();
                let changed=smol::unblock(move||files.compare()).await;
                let ok=weak.update(cx,|s,cx|{
                    let Some(current)=s.chat.watch.as_mut()else{return};
                    if current.changed!=changed||current.live!=watcher.is_some(){
                        current.changed=changed;
                        current.live=watcher.is_some();
                        s.chat.list.update(cx,|l,cx|l.remeasure_items(0..l.item_count(),cx));
                        cx.notify();
                    }
                });
                if ok.is_err()||watcher.is_none()||events.recv().await.is_err(){return}
                smol::Timer::after(Duration::from_millis(145)).await;
                while events.try_recv().is_ok(){}
            }
        });
        *slot=Some(Self{generation,groups,changed:Changed::new(),live:false,_task:task});
    }
}

struct Snapshot{project:Project,checks:Vec<(String,Vec<Change>)>}

impl Snapshot{
    fn watch(&self,signal:smol::channel::Sender<()>)->Option<notify::RecommendedWatcher>{
        self.project.root().ok()?;
        let mut watcher=notify::recommended_watcher(move|event:notify::Result<notify::Event>|{
            if event.is_ok_and(|e|e.kind.is_access()){return}
            let _=signal.try_send(());
        }).ok()?;
        let mut parents=BTreeSet::from([self.project.path.clone()]);
        for (_,changes) in &self.checks{
            for path in changes.iter().flat_map(Change::files){
                if self.project.read_listed(path).is_ok()&&let Some(dir)=Path::new(path).parent(){
                    parents.insert(self.project.path.join(dir));
                }
            }
        }
        for parent in parents{watcher.watch(&parent,RecursiveMode::NonRecursive).ok()?;}
        Some(watcher)
    }

    fn compare(&self)->Changed{
        let mut changed=Changed::new();
        for (op,changes) in &self.checks {
            for c in changes {
                if self.project.preflight(c).is_err(){
                    changed.entry(op.clone()).or_default().insert(c.path.clone());
                }
            }
        }
        changed
    }
}
