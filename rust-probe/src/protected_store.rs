//! Local, current-Windows-user DPAPI storage. Never falls back to plaintext.
use crate::{Result, Service, session, authenticated::{BarsSnapshot, Mailbox, Folder, Message, Detail}};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{path::PathBuf, sync::Mutex, collections::BTreeMap};
const MAX: usize = 16 * 1024 * 1024;
static LOCK: Mutex<()> = Mutex::new(());
fn path(name:&str)->Result<PathBuf>{
    Ok(PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA unavailable.")?)
        .join("MPEI Lite").join("private").join(format!("{name}.dpapi")))
}
fn read<T:DeserializeOwned>(name:&str)->Option<T>{
    let p=path(name).ok()?;
    if std::fs::metadata(&p).ok()?.len()>MAX as u64+65536{return None;}
    let mut sealed=std::fs::read(p).ok()?;
    let mut plain=session::dpapi(&mut sealed,false).ok()?;
    let result=serde_json::from_slice(&plain).ok();plain.fill(0);result
}
fn write<T:Serialize>(name:&str,value:&T)->Result<()> {
    let p=path(name)?;
    let mut plain=serde_json::to_vec(value).map_err(|_|"Local storage serialization failed.")?;
    if plain.len()>MAX {plain.fill(0);return Err("Local storage limit reached.".into());}
    let sealed=session::dpapi(&mut plain,true);plain.fill(0);
    std::fs::create_dir_all(p.parent().ok_or("Storage directory missing.")?).map_err(|_|"Cannot create local storage.")?;
    let tmp=p.with_extension("tmp");
    std::fs::write(&tmp,sealed?).map_err(|_|"Cannot write protected local storage.")?;
    std::fs::rename(tmp,p).map_err(|_|"Cannot replace protected local storage.".into())
}
fn remove(name:&str)->Result<()>{
    match std::fs::remove_file(path(name)?){Ok(())=>Ok(()),Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(()),Err(_)=>Err("Cannot remove protected local storage.".into())}
}
fn credential_name(s:Service)->String{format!("{}-credentials-v1",s.name())}
fn cache_name(s:Service)->String{format!("{}-cache-v1",s.name())}
// One university password, with independent login names for each endpoint.
#[derive(Default,Serialize,Deserialize)]
struct SharedCredentials {password:String,bars:Option<String>,mail:Option<String>}
const SHARED:&str="university-credentials-v2";
fn shared()->Option<SharedCredentials>{
    if let Some(c)=read(SHARED){return Some(c);}
    let bars:Option<(String,String)>=read(&credential_name(Service::Bars));
    let mail:Option<(String,String)>=read(&credential_name(Service::Mail));
    if matches!((&bars,&mail),(Some(a),Some(b)) if a.1!=b.1){return None;}
    let password=bars.as_ref().or(mail.as_ref())?.1.clone();
    let c=SharedCredentials{password,bars:bars.map(|v|v.0),mail:mail.map(|v|v.0)};
    if write(SHARED,&c).is_ok(){let _=remove(&credential_name(Service::Bars));let _=remove(&credential_name(Service::Mail));}
    Some(c)
}
pub fn credentials(s:Service)->Option<(String,String)>{let _guard=LOCK.lock().ok()?;let c=shared()?;Some((match s{Service::Bars=>c.bars,Service::Mail=>c.mail}?,c.password))}
pub fn shared_password()->Option<String>{let _guard=LOCK.lock().ok()?;Some(shared()?.password)}
pub fn has_credentials(_:Service)->bool{shared_password().is_some()}
pub fn save_credentials(s:Service,account:&str,password:&str)->Result<()>{
    let _guard=LOCK.lock().unwrap();let mut c=shared().unwrap_or_default();
    c.password=password.to_owned();match s{Service::Bars=>c.bars=Some(account.to_owned()),Service::Mail=>c.mail=Some(account.to_owned())}
    write(SHARED,&c)?;remove(&credential_name(Service::Bars))?;remove(&credential_name(Service::Mail))
}
pub fn forget_credentials(_:Service)->Result<()> {let _guard=LOCK.lock().unwrap();remove(SHARED)?;remove(&credential_name(Service::Bars))?;remove(&credential_name(Service::Mail))}
pub fn clear(s:Service)->Result<()> {let _guard=LOCK.lock().unwrap();remove(&cache_name(s))}
// Drafts are independent of the read cache and scoped to the verified mailbox hash.
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
pub enum DraftFile{Local(PathBuf),Forward(crate::authenticated::Attachment)}
#[derive(Clone,Debug,Default,Serialize,Deserialize,PartialEq,Eq)]
pub struct LocalDraft{
    pub to:String,pub cc:String,pub bcc:String,pub subject:String,pub body:String,pub files:Vec<DraftFile>,
    #[serde(default)] pub send_pending:bool,
}
impl LocalDraft{
    pub fn empty(&self)->bool{self.to.is_empty()&&self.cc.is_empty()&&self.bcc.is_empty()&&self.subject.is_empty()&&self.body.is_empty()&&self.files.is_empty()&&!self.send_pending}
}
fn draft_name(identity:&str)->Result<String>{
    if identity.len()!=64||!identity.bytes().all(|b|b.is_ascii_hexdigit()){return Err("Invalid mailbox identity.".into());}
    Ok(format!("mail-draft-v1-{}",identity.to_ascii_lowercase()))
}
pub fn load_draft(identity:&str)->Option<LocalDraft>{let _guard=LOCK.lock().ok()?;read(&draft_name(identity).ok()?)}
pub fn save_draft(identity:&str,draft:&LocalDraft)->Result<()>{
    let _guard=LOCK.lock().map_err(|_|"Local storage unavailable.")?;
    let name=draft_name(identity)?;
    if draft.empty(){remove(&name)}else{write(&name,draft)}
}
// Attachment locations are private, account-scoped metadata, not copies of files.
fn attachment_locations_name(identity:&str)->Result<String>{
    if identity.len()!=64||!identity.bytes().all(|b|b.is_ascii_hexdigit()){return Err("Invalid mailbox identity.".into());}
    Ok(format!("mail-attachment-locations-v1-{}",identity.to_ascii_lowercase()))
}
pub fn attachment_locations(identity:&str)->BTreeMap<String,PathBuf>{
    let Ok(_guard)=LOCK.lock()else{return BTreeMap::new();};
    attachment_locations_name(identity).ok().and_then(|name|read(&name)).unwrap_or_default()
}
pub fn remember_attachment(identity:&str,id:&str,path:&std::path::Path)->Result<()>{
    if id.is_empty()||!path.is_absolute()||!path.is_file(){return Err("Attachment path unavailable.".into());}
    let _guard=LOCK.lock().map_err(|_|"Local storage unavailable.")?;
    let name=attachment_locations_name(identity)?;
    let mut locations:BTreeMap<String,PathBuf>=read(&name).unwrap_or_default();
    locations.retain(|_,p|p.is_file());
    locations.insert(id.to_owned(),path.to_owned());
    while locations.len()>1000{
        if let Some(key)=locations.keys().find(|k|k.as_str()!=id).cloned(){locations.remove(&key);}else{break;}
    }
    write(&name,&locations)
}
pub fn forget_attachment_locations(identity:&str)->Result<()>{
    let _guard=LOCK.lock().map_err(|_|"Local storage unavailable.")?;
    remove(&attachment_locations_name(identity)?)
}
pub fn cached_bars()->Option<BarsSnapshot>{let _guard=LOCK.lock().ok()?;read(&cache_name(Service::Bars))}
pub(crate) fn cache_bars(snapshot:&BarsSnapshot){let _guard=LOCK.lock().unwrap();let _=write(&cache_name(Service::Bars),snapshot);}
#[derive(Clone,Serialize,Deserialize)]
struct Page {messages:Vec<Message>,total:u64}
#[derive(Default,Serialize,Deserialize)]
struct MailCache {identity:String,folders:Vec<Folder>,pages:BTreeMap<String,Page>,details:BTreeMap<String,Detail>}
fn mail_cache()->Option<MailCache>{read(&cache_name(Service::Mail))}
fn save_mail(cache:&MailCache){let _=write(&cache_name(Service::Mail),cache);}
fn key(f:&Folder)->String{format!("{}:{}",f.distinguished,f.id)}
fn message_key(m:&Message)->String{format!("{}:{}",m.item,m.id)}
fn put_page(cache:&mut MailCache,f:&Folder,offset:u64,rows:&[Message],total:u64){
    let k=key(f); let page=cache.pages.entry(k.clone()).or_insert_with(||Page{messages:vec![],total});
    if offset==0 {
        // Keep older loaded pages only if the new list still overlaps them.
        let mut merged=rows.to_vec();
        if let Some(last)=rows.last(){if let Some(i)=page.messages.iter().position(|m|m.id==last.id){merged.extend_from_slice(&page.messages[i+1..]);}}
        page.messages=merged;
    }else if offset <= page.messages.len() as u64 {
        for row in rows {if !page.messages.iter().any(|m|m.id==row.id){page.messages.push(row.clone());}}
    }
    page.messages.truncate(200);page.total=total;
    while cache.pages.len()>12 {
        if let Some(v)=cache.pages.keys().find(|p|**p!=k&&p.as_str()!="true:inbox").cloned(){cache.pages.remove(&v);}else{break;}
    }
}
pub(crate) fn cache_mailbox(mail:&Mailbox){
    let _guard=LOCK.lock().unwrap();
    let mut cache=mail_cache().filter(|c|c.identity==mail.identity).unwrap_or_default();
    cache.identity=mail.identity.clone();cache.folders=mail.folders.clone();
    if let Some(inbox)=mail.folders.first(){put_page(&mut cache,inbox,0,&mail.messages,mail.total);}
    save_mail(&cache);
}
pub fn cached_mailbox()->Option<Mailbox>{
    let _guard=LOCK.lock().ok()?;let mut c=mail_cache()?;
    let p=c.pages.remove(&key(c.folders.first()?))?;
    Some(Mailbox{identity:c.identity,folders:c.folders,messages:p.messages,total:p.total})
}
pub fn cached_folder(account:&str,f:&Folder)->Option<(Vec<Message>,u64)>{
    let _guard=LOCK.lock().ok()?;let mut c=mail_cache().filter(|c|c.identity==account)?;
    let p=c.pages.remove(&key(f))?;Some((p.messages,p.total))
}
pub(crate) fn cache_page(account:&str,f:&Folder,offset:u64,result:&(Vec<Message>,u64),unread:Option<u64>){
    let _guard=LOCK.lock().unwrap();
    if let Some(mut c)=mail_cache().filter(|c|c.identity==account){put_page(&mut c,f,offset,&result.0,result.1);if let Some(folder)=c.folders.iter_mut().find(|r|key(r)==key(f)){folder.unread_count=unread;}save_mail(&c);}
}
pub(crate) fn update_read(account:&str,id:&str,read:bool,unread:Option<u64>){
    let _guard=LOCK.lock().unwrap();
    if let Some(mut c)=mail_cache().filter(|c|c.identity==account){
        for page in c.pages.values_mut(){for m in &mut page.messages{if m.id==id&&!m.item{m.unread=!read;}}}
        if let Some(inbox)=c.folders.first_mut(){inbox.unread_count=unread;}
        save_mail(&c);
    }
}
pub(crate) fn invalidate_moved_message(account:&str,m:&Message,source:&Folder,dest:&Folder,unread:Option<u64>){
    let _guard=LOCK.lock().unwrap();
    if let Some(mut c)=mail_cache().filter(|c|c.identity==account){
        // A move may change an item ID, or split/merge a conversation. Do not
        // fabricate destination records. Invalidate those pages and the detail.
        c.pages.remove(&key(source));c.pages.remove(&key(dest));c.details.remove(&message_key(m));
        if let Some(inbox)=c.folders.first_mut(){inbox.unread_count=unread;}
        save_mail(&c);
    }
}
pub fn cached_detail(account:&str,m:&Message)->Option<Detail>{
    let _guard=LOCK.lock().ok()?;mail_cache().filter(|c|c.identity==account)?.details.remove(&message_key(m))
}
pub(crate) fn cache_detail(account:&str,m:&Message,d:&Detail){
    if d.body.len()>250_000{return;}
    let _guard=LOCK.lock().unwrap();
    if let Some(mut c)=mail_cache().filter(|c|c.identity==account){
        let key=message_key(m);
        while c.details.len()>=40 {if let Some(k)=c.details.keys().find(|k|**k!=key).cloned(){c.details.remove(&k);}else{break;}}
        c.details.insert(key,d.clone());save_mail(&c);
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[cfg(windows)]
    #[test] fn windows_dpapi_round_trip(){
        let mut plain=b"synthetic test credential".to_vec();
        let mut sealed=session::dpapi(&mut plain,true).unwrap();
        assert_ne!(sealed,plain);
        assert_eq!(session::dpapi(&mut sealed,false).unwrap(),plain);
        plain.fill(0);
    }
    #[test] fn attachment_location_keys_are_account_scoped(){
        assert!(attachment_locations_name("../other").is_err());
        assert_ne!(attachment_locations_name(&"a".repeat(64)).unwrap(),attachment_locations_name(&"b".repeat(64)).unwrap());
        let locations=BTreeMap::from([("id".to_owned(),PathBuf::from("fixture.pdf"))]);
        let decoded:BTreeMap<String,PathBuf>=serde_json::from_slice(&serde_json::to_vec(&locations).unwrap()).unwrap();
        assert_eq!(locations,decoded);
    }
    #[test] fn draft_identity_cannot_escape_storage(){
        assert!(draft_name("../other").is_err());
        assert_ne!(draft_name(&"a".repeat(64)).unwrap(),draft_name(&"b".repeat(64)).unwrap());
        let d=LocalDraft{subject:"Тест".into(),files:vec![DraftFile::Local(PathBuf::from("a.txt"))],..Default::default()};
        let decoded:LocalDraft=serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap();
        assert_eq!(d,decoded);assert!(!d.empty());assert!(LocalDraft::default().empty());
    }
    #[test] fn page_cache_merges_without_duplicates(){
        let f=Folder{id:"inbox".into(),name:"Inbox".into(),glyph:"inbox".into(),distinguished:true,items:false,unread_count:None};
        let m=|id:&str|Message{id:id.into(),sender:String::new(),address:String::new(),subject:String::new(),preview:String::new(),date:String::new(),unread:false,attachment:false,item:false};
        let mut cache=MailCache::default();
        put_page(&mut cache,&f,0,&[m("a"),m("b")],3);
        put_page(&mut cache,&f,2,&[m("b"),m("c")],3);
        put_page(&mut cache,&f,0,&[m("a"),m("b")],3);
        assert_eq!(cache.pages[&key(&f)].messages.len(),3);
        let encoded=serde_json::to_vec(&cache).unwrap();
        let decoded:MailCache=serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.pages[&key(&f)].messages[2].id,"c");
    }
}
