use crate::{library::source_file,project::hash,ui::brief};
use chrono::Utc;
use serde::{Serialize,Deserialize};
use serde_json::{Value as Json,json};
use std::{collections::HashSet,path::Path,sync::Arc,time::Duration};

#[derive(Clone,Serialize,Deserialize)]
pub struct Source{
    pub id:String,pub title:String,pub doi:Option<String>,pub year:Option<i32>,
    pub authors:Vec<Author>,pub journal:String,pub publisher:String,pub kind:String,
    pub volume:String,pub issue:String,pub pages:String,pub origin:String,pub imported:String,
}
#[derive(Clone,Serialize,Deserialize,Default)]
#[serde(default)]
pub struct Author{
    #[serde(skip_serializing_if="String::is_empty")]given:String,
    #[serde(skip_serializing_if="String::is_empty")]family:String,
    #[serde(skip_serializing_if="String::is_empty")]literal:String,
    #[serde(skip_serializing_if="String::is_empty",rename="ORCID")]orcid:String,
}

impl Author{
    fn label(&self)->String{
        if !self.literal.is_empty(){return self.literal.clone();}
        format!("{} {}",self.given,self.family).trim().into()
    }
    fn parse(a:&Json)->Option<Self>{
        let mut person=Self{given:text(&a["given"]),family:text(&a["family"]),literal:text(&a["literal"]),orcid:text(&a["ORCID"])};
        if person.literal.is_empty(){person.literal=text(&a["name"]);}
        if person.literal.is_empty()&&a.is_string(){person.literal=text(a);}
        (!person.label().is_empty()).then_some(person)
    }
}
fn text(value:&Json)->String{
    match value{
        Json::String(s)=>s.split_whitespace().collect::<Vec<_>>().join(" "),
        Json::Number(n)=>n.to_string(),
        Json::Array(v)=>v.first().map(text).unwrap_or_default(),
        _=>String::new(),
    }
}

pub fn doi(raw:&str)->Option<String>{
    let v=raw.trim().to_ascii_lowercase();
    let value=["https://doi.org/","http://doi.org/","https://dx.doi.org/","doi:"].into_iter()
        .find_map(|p|v.strip_prefix(p)).unwrap_or(&v).trim();
    let (prefix,suffix)=value.strip_prefix("10.")?.split_once('/')?;
    if !(4..=9).contains(&prefix.len())||!prefix.bytes().all(|v|v.is_ascii_digit())||suffix.is_empty()
        ||!suffix.bytes().all(|b|b.is_ascii_alphanumeric()||b"-._;()/+:".contains(&b))
        ||value.len()>255{return None;}
    Some(value.into())
}
impl Source{
    fn parse(row:&Json,origin:&str)->Option<Self>{
        let title=text(&row["title"]);
        if title.is_empty(){return None;}
        let authors:Vec<_>=row["author"].as_array().map(|v|v.iter().filter_map(Author::parse).collect()).unwrap_or_default();
        let year=["issued","published","published-print","published-online"].into_iter()
            .find_map(|v|text(&row[v]["date-parts"][0][0]).parse::<i32>().ok().filter(|n|(1..=9999).contains(n)));
        let raw=text(&row["DOI"]);
        let doi=doi(&raw);
        let id=if let Some(v)=&doi{format!("doi:{v}")}else{
            let by=authors.first().map(Author::label).unwrap_or_default();
            hash(format!("{title}\n{by}\n{year:?}").to_lowercase())
        };
        let mut kind=text(&row["type"]);
        if kind=="journal-article"||kind.is_empty(){kind="article-journal".into();}
        Some(Self{id,doi,year,title,authors,kind,journal:text(&row["container-title"]),publisher:text(&row["publisher"]),
            volume:text(&row["volume"]),issue:text(&row["issue"]),pages:text(&row["page"]),origin:origin.into(),imported:Utc::now().to_rfc3339()})
    }

    pub fn matches(&self,q:&str)->bool{
        q.is_empty()||self.title.to_lowercase().contains(q)||self.id.contains(q)||self.journal.to_lowercase().contains(q)
            ||self.year.is_some_and(|y|y.to_string().contains(q))||self.authors.iter().any(|a|a.label().to_lowercase().contains(q))
    }
    pub fn byline(&self)->String{
        let mut by=self.authors.first().map(Author::label).unwrap_or_else(||"Author unknown".into());
        if self.authors.len()>1{by.push_str(&format!(" + {}",self.authors.len()-1));}
        let year=self.year.map(|y|y.to_string()).unwrap_or_else(||"Undated".to_string());
        format!("{} · {year}",brief(&by,70))
    }
    pub fn citation(&self)->String{
        let authors=self.authors.iter().map(Author::label).collect::<Vec<_>>().join(", ");
        let year=self.year.map(|v|v.to_string()).unwrap_or_else(||"n.d.".into());
        let mut line=format!("{} ({year}). {}",authors,self.title).trim().to_owned();
        if !line.ends_with(['.','?','!']){line.push('.');}
        let journal=if self.journal.is_empty(){&self.publisher}else{&self.journal};
        if !journal.is_empty(){line.push_str(&format!(" {journal}"));}
        if !self.volume.is_empty(){line.push_str(&format!(", {}",self.volume));}
        if !self.issue.is_empty(){line.push_str(&format!(" ({})",self.issue));}
        if !self.pages.is_empty(){line.push_str(&format!(", {}",self.pages));}
        if let Some(doi)=&self.doi{line.push_str(&format!(" https://doi.org/{doi}"));}
        line
    }
    fn csl(&self)->Json{
        let mut v=json!({"id":self.id,"title":self.title,"author":self.authors,"type":self.kind});
        if let Some(year)=self.year{v["issued"]=json!({"date-parts":[[year]]});}
        if let Some(doi)=&self.doi{v["DOI"]=json!(doi);}
        for(key,field)in [("container-title",&self.journal),("publisher",&self.publisher),("volume",&self.volume),("issue",&self.issue),("page",&self.pages)]{
            if !field.is_empty(){v[key]=json!(field);}
        }
        v
    }
    fn bib(&self)->String{
        fn tex(raw:&str)->String{
            let mut out=String::new();
            for c in raw.chars(){match c{
                '\\'=>out.push_str("\\textbackslash{}"),
                '~'=>out.push_str("\\textasciitilde{}"),'^'=>out.push_str("\\textasciicircum{}"),
                '{'|'}'|'#'|'$'|'%'|'&'|'_'=>{out.push('\\');out.push(c);}
                _=>out.push(c),
            }}
            out
        }
        let kind=match self.kind.as_str(){"book"=>"book","article-journal"=>"article",_=>"misc"};
        let mut out=format!("@{kind}{{cloak{},\n  title = {{{{{}}}}}",&hash(&self.id)[..14],tex(&self.title));
        let by=self.authors.iter().map(|a|if a.family.is_empty()||!a.literal.is_empty(){format!("{{{}}}",tex(&a.label()))}
            else if a.given.is_empty(){tex(&a.family)}else{format!("{}, {}",tex(&a.family),tex(&a.given))}).collect::<Vec<_>>().join(" and ");
        if !by.is_empty(){out.push_str(&format!(",\n  author = {{{by}}}"));}
        if let Some(y)=self.year{out.push_str(&format!(",\n  year = {{{y}}}"));}
        for(key,field)in [("journal",&self.journal),("publisher",&self.publisher),("volume",&self.volume),("number",&self.issue),("pages",&self.pages)]{
            if !field.is_empty(){out.push_str(&format!(",\n  {key} = {{{}}}",tex(field)));}
        }
        if let Some(doi)=&self.doi{out.push_str(&format!(",\n  doi = {{{doi}}}"));}
        out.push_str("\n}");out
    }
}

pub struct Import{pub items:Vec<Arc<Source>>,pub ignored:usize}
pub fn import(path:&Path)->Result<Import,String>{
    let bytes=source_file(path,8<<20,&["json","csljson"]).map_err(|_|"Use a CSL JSON file up to 8 MiB.")?;
    let data:Json=serde_json::from_slice(&bytes).map_err(|_|"This file isn’t valid JSON.")?;
    let raw=data.get("message").unwrap_or(&data);
    let rows=raw.get("items").unwrap_or(raw).as_array().map(Vec::as_slice).unwrap_or_else(||std::slice::from_ref(raw));
    let mut seen=HashSet::new();
    let mut items=Vec::new();
    for row in rows{
        if let Some(item)=Source::parse(row,"Local import")&&seen.insert(item.id.clone()){items.push(Arc::new(item));}
    }
    if items.is_empty(){return Err("No reference with a title was found. Use CSL JSON or Crossref JSON.".into());}
    Ok(Import{ignored:rows.len()-items.len(),items})
}

pub async fn lookup(id:String,proxy:Option<String>)->Result<Import,String>{
    let client=cloak_core::TorSocksResolver::new(proxy.clone()).build_http_client(proxy.is_some(),Duration::from_secs(30),Some("CloakDesktop/1.0"),"Connect to Tor first.",|msg|msg,|_|"Couldn’t prepare this connection.".to_owned())?;
    let mut url=url::Url::parse("https://api.crossref.org/works/").unwrap();
    url.path_segments_mut().unwrap().pop_if_empty().push(&id);
    let transfer=crate::traffic::read(proxy.is_some());
    let mut res=client.get(url).header("Accept","application/json").send().await.map_err(|_|"Couldn’t reach Crossref. Try again later.")?;
    match res.status().as_u16(){
        200=>{},
        404=>return Err("Crossref has no record for that DOI. Other registries may have it.".into()),
        429=>return Err("Crossref is busy. Try again later.".into()),
        code=>return Err(format!("Crossref returned HTTP {code}.")),
    }
    let mut bytes=Vec::new();
    while let Some(chunk)=res.chunk().await.map_err(|_|"The reply was interrupted.")?{
        transfer.received(chunk.len());
        if bytes.len()+chunk.len()>8<<20{return Err("The public record exceeded 8 MiB.".into());}
        bytes.extend_from_slice(&chunk);
    }
    let data:Json=serde_json::from_slice(&bytes).map_err(|_|"Couldn’t read the public record.")?;
    let source=Source::parse(&data["message"],"Crossref").filter(|s|s.doi.as_deref()==Some(id.as_str())).ok_or("Crossref’s reply didn’t match this DOI.")?;
    Ok(Import{items:vec![Arc::new(source)],ignored:0})
}

#[derive(Clone,Copy,PartialEq,Eq)]
pub enum Format{Text,Csl,Bib}
impl Format{
    pub fn filename(self)->&'static str{match self{Self::Text=>"References.txt",Self::Csl=>"References.json",Self::Bib=>"References.bib"}}
    pub fn render(self,items:&[Arc<Source>])->Result<String,String>{
        match self{
            Self::Csl=>serde_json::to_string_pretty(&items.iter().map(|v|v.csl()).collect::<Vec<_>>()).map_err(|_|"Couldn’t prepare CSL JSON.".into()),
            Self::Text=>Ok(items.iter().map(|v|v.citation()).collect::<Vec<_>>().join("\n\n")),
            Self::Bib=>Ok(items.iter().map(|v|v.bib()).collect::<Vec<_>>().join("\n\n")),
        }
    }
}
