use super::*;
use cloak_core::{app_platform::find_domain_for_tool,remote_mcp::{REMOTE_MCP_CONTEXT_TOOLS,is_remote_mcp_safe_tool}};
use std::sync::LazyLock;

struct Tool {
    name:String,description:String,area:&'static str,role:&'static str,
    listed:bool,remote:bool,offered:bool,search:String,
}
impl Tool{
    fn leases<'a>(&self,apps:&'a crate::apps::Apps,now:chrono::DateTime<Utc>)->Vec<&'a cloak_core::remote_mcp::RemoteMcpLeaseSummary>{
        apps.leases.list.iter().filter(|l|crate::leases::expiry(l).is_some_and(|v|v>now)&&l.allowed_tools.contains(&self.name)).collect()
    }
}

// The published reference, service eligibility, UI choices and client leases can differ.
static TOOLS:LazyLock<Vec<Tool>>=LazyLock::new(||{
    let matrix:serde_json::Value=serde_json::from_str(include_str!("../../../reference/mcp-authz-matrix.v1.json")).expect("Bundled tool matrix");
    let mut tools=Vec::new();
    for item in cloak_door::context_api::context_mcp_tools(true){
        let Some(name)=item["name"].as_str()else{continue;};
        let description=item["description"].as_str().unwrap_or_default().to_string();
        let domain=find_domain_for_tool(name);
        let offered=REMOTE_MCP_CONTEXT_TOOLS.contains(&name);
        let area=domain.map(|d|d.display_name).unwrap_or(if offered{"Context"}else{"Private"});
        let role=if domain.is_some_and(|d|d.propose_tools.contains(&name)){"Proposal"}
            else if name=="cloak_write_draft"{"Draft"}
            else if domain.is_some_and(|d|d.read_tools.contains(&name))||offered{"Read"}
            else{"Local tool"};
        let listed=matrix["domains"].as_array().is_some_and(|domains|domains.iter().any(|d|
            d["explicitRemoteAllowlist"].as_array().is_some_and(|names|names.iter().any(|v|v==name))));
        let remote=is_remote_mcp_safe_tool(name);
        let search=format!("{area} {role} {name} {} {description}",name.replace('_'," ")).to_lowercase();
        tools.push(Tool{name:name.into(),description,area,role,listed,remote,offered,search});
    }
    tools.sort_by(|a,b|(a.area,&a.name).cmp(&(b.area,&b.name)));
    tools
});

#[derive(Clone,Copy,PartialEq)]
enum Filter{All,Read,Propose,Reference,Service,Offered,Leased}
pub(super) struct Directory{search:Browse,filter:Filter,expanded:Option<String>}
impl Directory{
    pub(super) fn new(w:&mut Window,cx:&mut Context<Workspace>)->Self{
        Self{search:Browse::new(w,cx),filter:Filter::All,expanded:None}
    }
}
impl Workspace{
    pub(super) fn tool_access(&self,cx:&Context<Self>)->Div{
        use Filter::*;
        let d=self.desk.read(cx);
        let view=&self.apps.tools;
        let query=view.search.query(cx);
        let now=Utc::now();
        let found=TOOLS.iter().filter(|t|query.split_whitespace().all(|q|t.search.contains(q))).collect::<Vec<_>>();
        let matches=|t:&Tool,f|match f{All=>true,Read=>t.role=="Read",Propose=>matches!(t.role,"Proposal"|"Draft"),
            Reference=>t.listed,Service=>t.remote,Offered=>t.offered,Leased=>!t.leases(&d.apps,now).is_empty()};
        let rows=found.iter().copied().filter(|t|matches(t,view.filter)).collect::<Vec<_>>();
        let mut filters=h_flex().w_full().gap_2().flex_wrap().flex_row_dir(cx);
        for (i,(f,label)) in [(All,"All"),(Read,"Reads"),(Propose,"Proposals"),(Reference,"Reference"),(Service,"Service"),(Offered,"Lease options"),(Leased,"Leased")].into_iter().enumerate(){
            let n=found.iter().filter(|t|matches(t,f)).count();
            filters=filters.child(button(("tool-filter",i),format!("{label} · {}",number(n))).when(view.filter==f,|b|b.primary())
                .on_click(cx.listener(move|s,_,_,cx|{
                    let list=&mut s.apps.tools;
                    list.search.reset();list.filter=f;list.expanded=None;cx.notify();
                })));
        }
        let (search,page)=view.search.page(&rows,self.narrow,cx);
        let mut body=stack().gap_3()
            .child(caption("Compare the published remote list (Reference), what the Service supports and the Lease options available here. Leased includes paused connections. Listing a tool grants no access.",cx))
            .child(h_flex().flex_row_dir(cx).flex_wrap().gap_2()
                .child(self.link("tools-review","Permissions",Area::Apps.at("permissions"),cx))
                .child(self.link("tools-home","Agent Home",Area::Apps.at("home"),cx))
                .child(self.link("tools-leases","Remote MCP",Area::Apps.at("mcp"),cx)))
            .child(filters).child(search);
        for (i,t) in page.iter().copied().enumerate(){
            let open=view.expanded.as_ref()==Some(&t.name);
            let held=t.leases(&d.apps,now);
            let access=if held.is_empty(){"No remote lease".into()}else{count(held.len(),"lease","leases")};
            let mut entry=panel(cx).child(row(t.name.replace('_',"_\u{200b}"),format!("{} · {} · {access}",t.area,t.role),
                button(("tool-show",i),if open{"Hide"}else{"Details"}).accessibility_label(format!("Details for {}",t.name))
                    .on_click(cx.listener(move|s,_,_,cx|{s.apps.tools.expanded=(!open).then(||t.name.clone());cx.notify();})),self.narrow,cx));
            if open{
                let yes=|b|if b{"Yes"}else{"No"};
                entry=entry.child(divider(cx)).child(v_flex().gap_2().p_3()
                    .child(caption("Service description",cx)).child(div().text_sm().child(t.description.clone()))
                    .child(caption(format!("Remote reference · {}\nShared service supports remote use · {}\nAvailable in the lease form · {}",yes(t.listed),yes(t.remote),yes(t.offered)),cx))
                    .children(held.iter().map(|l|{
                        let state=if d.can_issue()&&t.remote{"Active"}else{"Paused"};
                        let until=crate::leases::expiry(l).map(time).unwrap_or_default();
                        caption(format!("{} · {} · {state} · Ends {until}",brief(&l.label,48),brief(&l.id,9)),cx)
                    })));
            }
            body=body.child(entry);
        }
        body
    }
}
