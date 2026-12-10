//! Shared authenticated read-only client. The CLI and Slint use the same
//! request, identity, cookie and DPAPI implementation.
use super::{AuthPrompt, Probe, Result, Service, bars, mail, session};
use serde_json::{Value,json};
use serde::{Deserialize,Serialize};
use crate::protected_store as store;

#[derive(Clone,PartialEq,Eq,Serialize,Deserialize)]
pub struct BarsSnapshot {
    pub identity: String,
    pub disciplines: Vec<(String, Vec<Vec<String>>)>,
    pub weekly: Vec<Vec<String>>,
    pub attendance: Vec<Vec<String>>,
    pub profile: String,
    pub semester: String,
}
fn restore(service: Service) -> Result<(Probe,String)> {
    let (identity,cookies)=session::load(&session::path(service)?)?;
    let mut probe=Probe::new(service)?;probe.cookies=cookies;Ok((probe,identity))
}
pub fn saved(service: Service) -> bool { session::path(service).is_ok_and(|p|p.is_file()) }
pub fn disconnect(service: Service) -> Result<()> {
    let p=session::path(service)?;
    if p.exists(){std::fs::remove_file(p).map_err(|_|"Could not remove local session.")?;}
    store::clear(service)?;
    Ok(())
}
pub fn grades(prompt: Option<&mut dyn AuthPrompt>) -> Result<BarsSnapshot> {
    let path=session::path(Service::Bars)?;
    let snapshot=match prompt {
        Some(p)=>bars::snapshot(&mut Probe::new(Service::Bars)?,None,&path,p),
        None=>{
            let (mut probe,id)=restore(Service::Bars)?;
            bars::snapshot(&mut probe,Some(&id),&path,&mut super::TerminalPrompt)
        }
    }?;
    store::cache_bars(&snapshot);
    Ok(snapshot)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub glyph: String,
    pub distinguished: bool,
    pub items: bool,
    #[serde(default)] pub unread_count: Option<u64>,
}
impl Folder {
    fn standard(id:&str,name:&str,glyph:&str,items:bool)->Self{Self{id:id.into(),name:name.into(),glyph:glyph.into(),distinguished:true,items,unread_count:None}}
    fn base_id(&self)->Value {
        if self.distinguished {json!({"__type":"DistinguishedFolderId:#Exchange","Id":self.id})}
        else {json!({"__type":"FolderId:#Exchange","Id":self.id})}
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Message {
    pub id:String,pub sender:String,pub address:String,pub subject:String,pub preview:String,
    pub date:String,pub unread:bool,pub attachment:bool,pub item:bool,
}
fn txt(value:&Value)->String{value.as_str().unwrap_or("").to_owned()}
#[derive(Clone,Serialize,Deserialize)]
pub struct Mailbox { pub identity:String, pub folders:Vec<Folder>, pub messages:Vec<Message>, pub total:u64 }
// All GUI mail operations are serialized by the caller. A separate gate also
// bounds automatic sign-in attempts if a library caller retries immediately.
#[derive(Default)]
struct RecoveryGate { last:Option<std::time::Instant>, blocked:bool }
impl RecoveryGate {
    fn begin(&mut self,now:std::time::Instant)->bool{
        if self.blocked||self.last.is_some_and(|t|now.saturating_duration_since(t)<std::time::Duration::from_secs(60)){return false;}
        self.last=Some(now);true
    }
}
static RECOVERY:std::sync::Mutex<RecoveryGate>=std::sync::Mutex::new(RecoveryGate{last:None,blocked:false});
struct SavedMailPrompt(String,String);
impl AuthPrompt for SavedMailPrompt{
    fn credentials(&mut self,s:Service)->Result<(String,String)>{
        if s!=Service::Mail{return Err("Unexpected authentication service.".into());}
        Ok((self.0.clone(),self.1.clone()))
    }
    fn confirm_max(&mut self)->Result<bool>{Ok(false)}
    fn max_code(&mut self)->Result<String>{Err("Interactive sign-in required.".into())}
}
pub fn mail_session_expired(e:&str)->bool{
    ["HTTP 401:","HTTP 440:","Saved cookies expired","No saved Rust session","Missing or ambiguous X-OWA-CANARY","Empty X-OWA-CANARY","Unexpected redirect; stopped.","Mail session expired"].iter().any(|v|e.contains(v))
}
fn finish_mail(mut probe:Probe,identity:String,expected:Option<&str>)->Result<(Probe,String)>{
    if expected.is_some_and(|v|v!=identity){return Err("Saved session belongs to another mailbox.".into());}
    save_mail(&probe,&identity)?;probe.auth=None;Ok((probe,identity))
}
fn recover_mail(expected:&str)->Result<(Probe,String)>{
    let Some((name,password))=store::credentials(Service::Mail)else{return Err("Mail session expired; save the mail login and password to reconnect automatically.".into());};
    let mut gate=RECOVERY.lock().map_err(|_|"Mail recovery unavailable.")?;
    if !gate.begin(std::time::Instant::now()){return Err("Mail session expired; automatic sign-in paused. Connect manually.".into());}
    let result=(||{
        let mut probe=Probe::new(Service::Mail)?;
        let identity=mail::login(&mut probe,&mut SavedMailPrompt(name,password))?;
        finish_mail(probe,identity,Some(expected))
    })();
    if result.is_err(){gate.blocked=true;}
    result.map_err(|e|format!("Mail session expired; automatic sign-in failed: {e}"))
}
fn expected_mail_identity()->Result<String>{
    session::saved_identity(&session::path(Service::Mail)?).or_else(|_|store::cached_mailbox().map(|m|m.identity).ok_or_else(||"No saved Rust session; run login first.".into()))
}
fn open_mail(expected:&str,verify_identity:bool)->Result<(Probe,String,bool)>{
    let result: Result<(Probe,String)>=(||{
        let (mut probe,id)=restore(Service::Mail)?;
        if id!=expected{return Err("Saved session belongs to another mailbox.".into());}
        if verify_identity {mail::verify(&mut probe,Some(expected)).map_err(|e|{
            if e.contains("HTTP 403:")||e.contains("Authenticated mailbox identity missing")||e.contains("Unexpected JSON response"){
                format!("Mail session expired: {e}")
            }else{e}
        })?;}
        probe.auth=None;Ok((probe,id))
    })();
    match result{
        Ok((p,id))=>Ok((p,id,false)),
        Err(e) if mail_session_expired(&e)=>recover_mail(expected).map(|(p,id)|(p,id,true)),
        Err(e)=>Err(e)
    }
}
// Only read-only operations can be replayed, and at most once.
fn mail_read<T>(account:&str,mut work:impl FnMut(&mut Probe,&str)->Result<T>)->Result<T>{
    mail_read_inner(account,false,&mut work)
}
fn mail_read_inner<T>(account:&str,verify_identity:bool,mut work:impl FnMut(&mut Probe,&str)->Result<T>)->Result<T>{
    let (mut probe,id,recovered)=open_mail(account,verify_identity)?;
    match work(&mut probe,&id){
        Err(e) if !recovered&&mail_session_expired(&e)=>{
            let (mut probe,id)=recover_mail(account)?;work(&mut probe,&id)
        }
        // A 403 or non-JSON response may also be a permission or protocol
        // error. Check identity only in this exceptional case; do not
        // reauthenticate unless that check establishes an expired session.
        Err(e) if !recovered&&(e.contains("HTTP 403:")||e.contains("Unexpected JSON response"))=>{
            let (mut probe,id,recovered)=open_mail(account,true)?;
            if recovered{work(&mut probe,&id)}else{Err(e)}
        }
        result=>result
    }
}
fn save_mail(probe:&Probe,id:&str)->Result<()> {session::save(&session::path(Service::Mail)?,id,&probe.cookies)}
fn folders(probe:&mut Probe)->Result<Vec<Folder>> {
    let mut result=vec![Folder::standard("inbox","Входящие","inbox",false),Folder::standard("sentitems","Отправленные","send",false)];
    let mut offset=0;
    for _ in 0..5{
        let r=mail::service(probe,"FindFolder",mail::folder_body(offset))?;
        let root=&r["ResponseMessages"]["Items"][0]["RootFolder"];
        mail::verify_exchange(&r["ResponseMessages"]["Items"][0])?;
        let rows=root["Folders"].as_array().ok_or("Missing folder list.")?;
        for row in rows {
            let id=txt(&row["FolderId"]["Id"]);let name=txt(&row["DisplayName"]);
            let cls=txt(&row["FolderClass"]);let kind=txt(&row["__type"]);
            let hidden=row["IsHidden"].as_bool().unwrap_or(false) || row["ExtendedProperty"].as_array().is_some_and(|p|p.iter().any(|p|{
                let tag=p["ExtendedFieldUri"]["PropertyTag"].as_str().or(p["ExtendedFieldURI"]["PropertyTag"].as_str()).unwrap_or("");
                (tag.eq_ignore_ascii_case("0x10f4")||tag=="4340")&&(p["Value"].as_bool()==Some(true)||p["Value"].as_str().is_some_and(|s|s.eq_ignore_ascii_case("true")))
            }));
            if id.is_empty()||name.trim().is_empty()||hidden||(!cls.is_empty()&&!cls.eq_ignore_ascii_case("IPF.Note"))||["CalendarFolder","ContactsFolder","TasksFolder"].iter().any(|s|kind.starts_with(s)){continue;}
            let lower=name.to_lowercase();
            let folder=match lower.as_str(){
                "inbox"|"входящие"=>{result[0].unread_count=row["UnreadCount"].as_u64();continue;},
                "sent"|"sent items"|"sentitems"|"отправленные"=>continue,
                "drafts"|"черновики"=>Folder::standard("drafts","Черновики","draft",true),
                "deleted items"|"deleteditems"|"удаленные"|"удалённые"|"корзина"=>Folder::standard("deleteditems","Удалённые","trash",true),
                "junk"|"junk email"|"junk e-mail"|"junk mail"|"junkemail"|"спам"|"нежелательная почта"=>Folder::standard("junkemail","Спам","spam",true),
                "notes"|"заметки"|"conversation action settings"|"working set"|"journal"|"outbox"|"исходящие"|"search folders"|"sync issues"|"local failures"|"server failures"|"conflicts"|"quick step settings"=>continue,
                _=>Folder{id,name:if lower=="archive"{"Архив".into()}else{name},glyph:if lower.contains("архив")||lower=="archive"{"archive".into()}else{"folder".into()},distinguished:false,items:false,unread_count:None}
            };
            if !result.iter().any(|f| f.id==folder.id){result.push(folder);}
        }
        if root["IncludesLastItemInRange"].as_bool().unwrap_or(rows.len()<100)||rows.is_empty(){break;}
        let next=root["IndexedPagingOffset"].as_u64().unwrap_or(offset+rows.len() as u64);
        if next<=offset{return Err("Folder pagination did not advance.".into());}offset=next;
    }
    Ok(result)
}
fn conversations(probe:&mut Probe,folder:&Folder,offset:u64)->Result<(Vec<Message>,u64)> {
    if folder.items { return items(probe,folder,offset); }
    let mut request=mail::inbox_body();
    request["ParentFolderId"]["BaseFolderId"]=folder.base_id();request["Paging"]=mail::paging(offset,50);
    let data=mail::service(probe,"FindConversation",request)?;
    let rows=data["Conversations"].as_array().ok_or("Missing conversation list.")?;
    let total=data["TotalConversationsInView"].as_u64().unwrap_or(rows.len() as u64);
    let messages=rows.iter().filter_map(|r|{
        let id=txt(&r["ConversationId"]["Id"]);if id.is_empty(){return None;}
        Some(Message{id,sender:txt(&r["UniqueSenders"][0]),address:String::new(),subject:txt(&r["ConversationTopic"]),
            preview:txt(&r["Preview"]),date:txt(&r["LastDeliveryTime"]),unread:r["UnreadCount"].as_u64().unwrap_or(0)>0,
            attachment:r["HasAttachments"].as_bool().unwrap_or(false),item:false})
    }).collect();Ok((messages,total))
}
fn items(probe:&mut Probe,folder:&Folder,offset:u64)->Result<(Vec<Message>,u64)>{
    let request=json!({"__type":"FindItemRequest:#Exchange","ItemShape":{"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly"},"ParentFolderIds":[folder.base_id()],"Traversal":"Shallow","Paging":mail::paging(offset,50),"ViewFilter":"All","IsWarmUpSearch":false,"ShapeName":"MailListItem","SortOrder":[{"__type":"SortResults:#Exchange","Order":"Descending","Path":{"__type":"PropertyUri:#Exchange","FieldURI":if folder.id=="drafts"{"DateTimeCreated"}else{"DateTimeReceived"}}}]});
    let r=mail::service(probe,"FindItem",request)?;
    let first=&r["ResponseMessages"]["Items"][0];mail::verify_exchange(first)?;
    let root=&first["RootFolder"];let rows=root["Items"].as_array().ok_or("Missing folder items.")?;
    let total=root["TotalItemsInView"].as_u64().unwrap_or(rows.len() as u64);
    Ok((rows.iter().filter_map(|r|{
        let id=txt(&r["ItemId"]["Id"]);if id.is_empty(){return None;}
        let from=r.get("From").or_else(||r.get("Sender")).unwrap_or(&Value::Null);
        Some(Message{id,sender:txt(&from["Mailbox"]["Name"]),address:txt(&from["Mailbox"]["EmailAddress"]),subject:txt(&r["Subject"]),preview:txt(&r["Preview"]),date:txt(&r["DateTimeReceived"]),
            unread:!r["IsRead"].as_bool().unwrap_or(true),attachment:r["HasAttachments"].as_bool().unwrap_or(false),item:true})
    }).collect(),total))
}
pub fn mailbox(prompt:Option<&mut dyn AuthPrompt>)->Result<Mailbox>{
    fn fetch(probe:&mut Probe,identity:&str)->Result<Mailbox>{
        let folders=folders(probe)?;
        let (messages,total)=conversations(probe,&folders[0],0)?;
        save_mail(probe,identity)?;
        let mailbox=Mailbox{identity:identity.to_owned(),folders,messages,total};store::cache_mailbox(&mailbox);Ok(mailbox)
    }
    if let Some(prompt)=prompt{
        let mut probe=Probe::new(Service::Mail)?;
        let id=mail::login(&mut probe,prompt)?;
        let (mut probe,id)=finish_mail(probe,id,None)?;
        if let Ok(mut gate)=RECOVERY.lock(){*gate=RecoveryGate::default();}
        fetch(&mut probe,&id)
    }else{
        let id=expected_mail_identity()?;mail_read_inner(&id,true,fetch)
    }
}
pub struct FolderSearch{pub messages:Vec<Message>,pub scanned:u64,pub total:u64,pub complete:bool}
fn matches_summary(m:&Message,query:&str)->bool{
    [&m.sender,&m.address,&m.subject,&m.preview].iter().any(|field|field.to_lowercase().contains(query))
}
// Search uses verified list requests rather than guessing an undocumented OWA
// indexed-search shape. It never writes search results into normal folder caches.
pub fn search_folder(account:&str,folder:&Folder,query:&str)->Result<FolderSearch>{
    let query=query.trim().to_lowercase();
    if query.is_empty()||query.chars().count()>250{return Err("Enter a search term (1–250 characters).".into());}
    mail_read(account,|probe,id|{
        let mut scanned=0u64;let mut total=0u64;let mut messages=vec![];let mut complete=false;
        let mut seen=std::collections::HashSet::new();let started=std::time::Instant::now();
        for _ in 0..20{
            if started.elapsed()>=std::time::Duration::from_secs(30){break;}
            let (rows,n)=conversations(probe,folder,scanned)?;total=n;
            if rows.is_empty(){complete=scanned>=total;break;}
            let count=rows.len() as u64;
            let mut fresh=0;
            for row in rows{
                if seen.insert(row.id.clone()){fresh+=1;if matches_summary(&row,&query){messages.push(row);}}
            }
            scanned+=count;
            if fresh==0{break;}
            if scanned>=total{complete=true;break;}
        }
        save_mail(probe,id)?;
        Ok(FolderSearch{messages,scanned,total,complete})
    })
}
pub fn folder_page(account:&str,folder:&Folder,offset:u64)->Result<(Vec<Message>,u64,Option<u64>)>{
    mail_read(account,|probe,identity|{
        let result=conversations(probe,folder,offset)?;
        let count=if folder.id=="inbox" && folder.distinguished && offset==0 {folders(probe)?.first().and_then(|f|f.unread_count)}else{folder.unread_count};
        save_mail(probe,identity)?;store::cache_page(identity,folder,offset,&result,count);Ok((result.0,result.1,count))
    })
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
pub struct Attachment {pub id:String,pub name:String,pub size:u64}
#[derive(Clone,Serialize,Deserialize)]
pub struct Detail {pub body:String,pub address:String,#[serde(default)] pub attachments:Vec<Attachment>,#[serde(default)] pub links:Vec<String>}
fn collect_attachments(item:&Value,files:&mut Vec<Attachment>){
    if let Some(rows)=item["Attachments"].as_array(){for a in rows{
        if a["IsInline"].as_bool().unwrap_or(false){continue;}
        let id=txt(&a["AttachmentId"]["Id"]);if id.is_empty()||files.iter().any(|f|f.id==id){continue;}
        let name=txt(&a["Name"]);files.push(Attachment{id,name:if name.is_empty(){"attachment".into()}else{name},size:a["Size"].as_u64().unwrap_or(0)});
    }}
}
fn thread_date(raw:&str)->String {
    chrono::DateTime::parse_from_rfc3339(raw).ok().map(|d|d.with_timezone(&chrono::FixedOffset::east_opt(3*3600).unwrap()).format("%d.%m.%Y %H:%M").to_string()).unwrap_or_default()
}
/// Trim transport/HTML-conversion padding and cap empty lines, while preserving
/// meaningful paragraph breaks and indentation inside non-empty lines.
pub fn normalize_mail_body(raw:&str)->String{
    let raw=raw.replace("\r\n","\n").replace('\r',"\n").replace('\u{a0}'," ");
    let mut lines=Vec::new();let mut blank=false;
    for line in raw.lines(){
        let line=line.trim_end();
        if line.trim().is_empty(){blank=!lines.is_empty();continue;}
        if blank{lines.push("");blank=false;}
        lines.push(line);
    }
    lines.join("\n").trim().to_owned()
}
// Links are inert data until the user explicitly opens one. Never resolve
// relative URLs, fetch remote images, or allow file/script/custom schemes.
pub fn safe_mail_link(raw:&str)->Option<String>{
    if raw.len()>4096||raw.chars().any(|c|c.is_control()||c.is_whitespace()||c=='\\'){return None;}
    let url=reqwest::Url::parse(raw).ok()?;
    if !matches!(url.scheme(),"http"|"https")||url.host_str().is_none()||!url.username().is_empty()||url.password().is_some(){return None;}
    Some(url.to_string())
}
fn add_link(links:&mut Vec<String>,raw:&str){
    if links.len()>=64{return;}
    if let Some(url)=safe_mail_link(raw){if !links.contains(&url){links.push(url);}}
}
pub fn text_mail_links(body:&str)->Vec<String>{
    let mut links=vec![];
    for token in body.split_whitespace(){
        let token=token.trim_matches(['<','>','"','\'','«','»','(',')','[',']','{','}']);
        let token=token.trim_end_matches(['.',',',';',':','!']);
        if token.starts_with("https://")||token.starts_with("http://"){add_link(&mut links,token);}
    }
    links
}
fn collect_links(item:&Value,body:&str,links:&mut Vec<String>){
    let raw=item.get("UniqueBody").or_else(||item.get("NormalizedBody")).or_else(||item.get("Body")).unwrap_or(&Value::Null);
    if raw["BodyType"].as_str().is_some_and(|s|s.eq_ignore_ascii_case("HTML")){
        let doc=scraper::Html::parse_fragment(&txt(&raw["Value"]));
        let selector=scraper::Selector::parse("a[href]").expect("constant selector");
        for a in doc.select(&selector){
            if let Some(href)=a.value().attr("href"){add_link(links,href);}
        }
    }
    for link in text_mail_links(body){add_link(links,&link);}
}
fn plain_body(item:&Value)->String{
    let raw=item.get("UniqueBody").or_else(||item.get("NormalizedBody")).or_else(||item.get("Body")).unwrap_or(&Value::Null);
    let body=txt(&raw["Value"]);
    if raw["BodyType"].as_str().is_some_and(|s|s.eq_ignore_ascii_case("HTML")){
        // Convert HTML locally. Retain paragraph and explicit break boundaries,
        // without treating the source's formatting indentation as visible text.
        let doc=scraper::Html::parse_fragment(&body);
        let mut out=String::new();
        for node in doc.root_element().descendants(){
            if node.ancestors().any(|a|a.value().as_element().is_some_and(|e|matches!(e.name(),"script"|"style"|"head"|"title"|"noscript"))){continue;}
            if let Some(e)=node.value().as_element(){
                match e.name(){
                    "br"=>out.push('\n'),
                    "p"|"div"|"blockquote"|"section"|"article"|"tr"|"h1"|"h2"|"h3"|"h4"|"h5"|"h6"=>{if !out.is_empty(){out.push_str("\n\n");}},
                    "li"=>{out.push('\n');out.push_str("• ");},
                    "td"|"th"=>{if !out.ends_with('\n')&&!out.is_empty(){out.push(' ');}},
                    _=>{}
                }
            }else if let Some(t)=node.value().as_text(){
                for ch in t.chars(){
                    if ch.is_whitespace(){if !out.is_empty()&&!out.ends_with([' ','\n']){out.push(' ');}}
                    else{out.push(ch);}
                }
            }
        }
        normalize_mail_body(&out)
    }else{normalize_mail_body(&body)}
}
pub fn message_detail(account:&str,message:&Message)->Result<Detail>{
    mail_read(account,|probe,identity|message_detail_inner(probe,identity,message))
}
fn message_detail_inner(probe:&mut Probe,identity:&str,message:&Message)->Result<Detail>{
    let mut parts=vec![];let mut address=String::new();let mut single_body=String::new();let mut attachments=vec![];let mut links=vec![];
    if message.item {
        let req=json!({"__type":"GetItemRequest:#Exchange","ItemIds":[{"__type":"ItemId:#Exchange","Id":message.id}],"ItemShape":{"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly","FilterHtmlContent":true,"BlockExternalImagesIfSenderUntrusted":true,"AddBlankTargetToLinks":true,"ClientSupportsIrm":true,"MaximumBodySize":2097152,"MaximumRecipientsToReturn":10}});
        let r=mail::service(probe,"GetItem",req)?;
        let first=&r["ResponseMessages"]["Items"][0];mail::verify_exchange(first)?;
        let entries=first["Items"].as_array().ok_or("Missing message.")?;
        for item in entries {collect_attachments(item,&mut attachments);let body=plain_body(item);collect_links(item,&body,&mut links);parts.push(body);address=txt(&item["From"]["Mailbox"]["EmailAddress"]);}
    } else {
        let req=json!({"__type":"GetConversationItemsRequest:#Exchange","Conversations":[{"__type":"ConversationRequestType:#Exchange","ConversationId":{"__type":"ItemId:#Exchange","Id":message.id},"SyncState":""}],"ItemShape":{"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly","FilterHtmlContent":true,"BlockExternalImagesIfSenderUntrusted":true,"AddBlankTargetToLinks":true,"ClientSupportsIrm":false,"MaximumBodySize":2097152,"MaximumRecipientsToReturn":10},"ShapeName":"ItemPartUniqueBody","SortOrder":"DateOrderDescending","MaxItemsToReturn":100});
        let r=mail::service(probe,"GetConversationItems",req)?;
        let first=&r["ResponseMessages"]["Items"][0];mail::verify_exchange(first)?;
        let nodes=first["Conversation"]["ConversationNodes"].as_array().ok_or("Missing conversation.")?;
        for node in nodes{if let Some(items)=node["Items"].as_array(){for item in items{
            let from=item.get("From").or_else(||item.get("Sender")).unwrap_or(&Value::Null);
            if address.is_empty(){address=txt(&from["Mailbox"]["EmailAddress"]);}
            let sender=txt(&from["Mailbox"]["Name"]);
            collect_attachments(item,&mut attachments);let body=plain_body(item);collect_links(item,&body,&mut links);single_body=body.clone();
            let date=thread_date(&txt(&item["DateTimeReceived"]));
            let heading=if date.is_empty(){sender}else{format!("{sender} · {date}")};
            parts.push(format!("{heading}\n{body}"));
        }}}
    }
    if parts.is_empty(){return Err("Message body unavailable.".into());}
    save_mail(probe,identity)?;
    let detail=Detail{body:if parts.len()==1&&!message.item{single_body}else{parts.join("\n\n──────────\n\n")},address,attachments,links};store::cache_detail(identity,message,&detail);Ok(detail)
}

fn confirmed(response:&Value)->Result<&Value>{
    let item=&response["ResponseMessages"]["Items"][0];
    if item["ResponseCode"].as_str()!=Some("NoError")||item["ResponseClass"].as_str()!=Some("Success"){
        return Err("Exchange did not confirm the requested action.".into());
    }
    Ok(item)
}
fn account_probe(account:&str)->Result<(Probe,String)>{
    let (probe,identity,_)=open_mail(account,true)?;Ok((probe,identity))
}
pub fn download_attachment(account:&str,a:&Attachment)->Result<Vec<u8>>{
    use base64::{Engine as _,engine::general_purpose::STANDARD};
    if a.id.is_empty()||a.size>21_000_000{return Err("Attachment exceeds download limit or lacks an ID.".into());}
    mail_read(account,|probe,id|{
    let req=json!({"__type":"GetAttachmentRequest:#Exchange","AttachmentIds":[{"__type":"AttachmentId:#Exchange","Id":a.id}]});
    let r=mail::service(probe,"GetAttachment",req)?;
    let item=confirmed(&r)?;
    let encoded=item["Attachments"][0]["Content"].as_str().ok_or("Missing attachment content.")?;
    if encoded.len()>29_000_000{return Err("Attachment exceeds download limit.".into());}
    let bytes=STANDARD.decode(encoded).map_err(|_|"Invalid attachment encoding.")?;
    if bytes.len()>21_000_000{return Err("Attachment exceeds download limit.".into());}
    save_mail(probe,id)?;Ok(bytes)
    })
}
// Use a one-time folder-scoped move. Never use AlwaysMove or permanent deletion.
fn folder_target(folder:&Folder)->Value{
    json!({"__type":"TargetFolderId:#Exchange","BaseFolderId":folder.base_id()})
}
fn move_request(message:&Message,source:&Folder,dest:&Folder)->Result<(&'static str,Value)>{
    if message.id.is_empty()||source.id.is_empty()||dest.id.is_empty()||(source.id==dest.id&&source.distinguished==dest.distinguished){
        return Err("Select a different destination folder.".into());
    }
    // Item-list folders expose individual item IDs; conversation lists expose
    // conversation IDs, which must not be used in a MoveItem request.
    if message.item{
        return Ok(("MoveItem",json!({"__type":"MoveItemRequest:#Exchange","ItemIds":[{"__type":"ItemId:#Exchange","Id":message.id}],"ToFolderId":folder_target(dest),"ReturnNewItemIds":true})));
    }
    // LastDeliveryTime was supplied by FindConversation, not the local clock.
    // Avoid including messages that arrive after the displayed conversation.
    let date=chrono::DateTime::parse_from_rfc3339(&message.date)
        .map(|v|v.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Millis,true))
        .or_else(|_|{
            let raw=message.date.strip_prefix("/Date(").ok_or(())?;
            let first=raw.split(['+','-',')']).next().ok_or(())?;
            let ms=first.parse::<i64>().map_err(|_|())?;
            chrono::DateTime::from_timestamp_millis(ms).map(|d|d.to_rfc3339_opts(chrono::SecondsFormat::Millis,true)).ok_or(())
        }).map_err(|_|"Conversation date missing; cannot move safely.")?;
    Ok(("ApplyConversationAction",json!({"__type":"ApplyConversationActionRequest:#Exchange","ConversationActions":[{"__type":"ConversationAction:#Exchange","Action":"Move","ConversationId":{"__type":"ItemId:#Exchange","Id":message.id},"ContextFolderId":folder_target(source),"DestinationFolderId":folder_target(dest),"ConversationLastSyncTime":date,"ProcessRightAway":true}]})))
}
pub fn move_message(account:&str,message:&Message,source:&Folder,dest:&Folder)->Result<Option<u64>>{
    let (action,request)=move_request(message,source,dest)?;
    let (mut probe,id)=account_probe(account)?;
    // No automatic replay: an interrupted response does not imply the move failed.
    let r=mail::service(&mut probe,action,request).map_err(|_|"Move not confirmed. Refresh the source and destination folders before trying again.")?;
    confirmed(&r).map_err(|_|"Move not confirmed. Refresh the source and destination folders before trying again.")?;
    let count=folders(&mut probe).ok().and_then(|f|f.first().and_then(|f|f.unread_count));
    let _=save_mail(&probe,&id);
    store::invalidate_moved_message(&id,message,source,dest,count);
    Ok(count)
}
pub fn set_read(account:&str,message:&Message,read:bool)->Result<Option<u64>>{
    if message.item||message.id.is_empty(){return Err("Read-state changes are supported for conversations only.".into());}
    let (mut probe,id)=account_probe(account)?;
    let req=json!({"__type":"ApplyConversationActionRequest:#Exchange","ConversationActions":[{"__type":"ConversationAction:#Exchange","Action":"SetReadState","IsRead":read,"ProcessRightAway":true,"ConversationId":{"__type":"ItemId:#Exchange","Id":message.id}}]});
    let r=mail::service(&mut probe,"ApplyConversationAction",req)?;confirmed(&r)?;
    // The mutation was confirmed; subsequent refresh/storage errors must not make
    // the UI report it as failed or cause the operation to be repeated.
    let count=folders(&mut probe).ok().and_then(|f|f.first().and_then(|f|f.unread_count));
    let _=save_mail(&probe,&id);store::update_read(&id,&message.id,read,count);
    Ok(count)
}
fn recipients(raw:&str)->Vec<&str>{raw.split([',',';','\n']).map(str::trim).filter(|s|!s.is_empty()).collect()}
fn valid_address(s:&str)->bool{
    let Some((local,domain))=s.split_once('@')else{return false;};
    !local.is_empty()&&domain.contains('.')&&!domain.starts_with('.')&&!domain.ends_with('.')&&!s.chars().any(|c|c.is_whitespace()||c.is_control()||matches!(c,'<'|'>'|','|';'))&&!domain.contains('@')
}
fn mailboxes(input:&str)->Vec<Value>{recipients(input).into_iter().map(|a|json!({"Name":a,"EmailAddress":a,"RoutingType":"SMTP","MailboxType":"Mailbox","OriginalDisplayName":a,"SipUri":""})).collect()}
fn send_request(to:&str,cc:&str,bcc:&str,subject:&str,body:&str)->Result<Value>{
    let all=[recipients(to),recipients(cc),recipients(bcc)];
    if all[0].is_empty()||all.iter().map(Vec::len).sum::<usize>()>100||all.iter().flatten().any(|a|!valid_address(a)){return Err("Invalid recipient address.".into());}
    if subject.chars().count()>998||body.len()>1_000_000{return Err("Message too long.".into());}
    let html=format!("<div>{}</div>",body.replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace("\r\n","\n").replace('\r',"\n").replace('\n',"<br>"));
    Ok(json!({"__type":"CreateItemRequest:#Exchange","Items":[{"__type":"Message:#Exchange","Subject":subject,"Body":{"__type":"BodyContentType:#Exchange","BodyType":"HTML","Value":html},"Importance":"Normal","From":null,"ToRecipients":mailboxes(to),"CcRecipients":mailboxes(cc),"BccRecipients":mailboxes(bcc),"Sensitivity":"Normal","IsDeliveryReceiptRequested":false,"IsReadReceiptRequested":false}],"ClientSupportsIrm":true,"OutboundCharset":"AutoDetect","MessageDisposition":"SendAndSaveCopy","ComposeOperation":"newMail"}))
}
pub const MAX_OUTGOING_FILE:usize=10*1024*1024;
pub const MAX_OUTGOING_TOTAL:usize=18*1024*1024;
pub const MAX_OUTGOING_COUNT:usize=8;
pub struct OutgoingFile{pub name:String,pub bytes:Vec<u8>}
fn attachment_request(id:&str,key:&str,file:&OutgoingFile)->Value{
    use base64::{Engine as _,engine::general_purpose::STANDARD};
    json!({"__type":"CreateAttachmentRequest:#Exchange","ParentItemId":{"__type":"ItemId:#Exchange","Id":id,"ChangeKey":key},"Attachments":[{"__type":"FileAttachment:#Exchange","Content":STANDARD.encode(&file.bytes),"IsContactPhoto":false,"ContentType":"application/octet-stream","IsInline":false,"Name":file.name,"Size":file.bytes.len()}],"RequireImageType":false,"IncludeContentIdInResponse":false,"ClientSupportsIrm":true,"CancellationId":null})
}
fn set_field(name:&str,value:Value)->Value{
    let mut item=json!({"__type":"Message:#Exchange"});item[name]=value;
    json!({"__type":"SetItemField:#Exchange","Path":{"__type":"PropertyUri:#Exchange","FieldURI":name},"Item":item})
}
fn draft_send_request(id:&str,key:&str,create:&Value)->Value{
    let mut updates=vec![
        json!({"__type":"DeleteItemField:#Exchange","Path":{"__type":"ExtendedPropertyUri:#Exchange","PropertyId":35356,"DistinguishedPropertySetId":"Sharing","PropertyType":"CLSID"}}),
        json!({"__type":"DeleteItemField:#Exchange","Path":{"__type":"PropertyUri:#Exchange","FieldURI":"From"}})
    ];
    for field in ["CcRecipients","BccRecipients","ToRecipients","IsReadReceiptRequested","IsDeliveryReceiptRequested","Subject","Importance","Body","Sensitivity"]{
        updates.push(set_field(field,create["Items"][0][field].clone()));
    }
    json!({"__type":"UpdateItemRequest:#Exchange","ItemChanges":[{"__type":"ItemChange:#Exchange","Updates":updates,"ItemId":{"__type":"ItemId:#Exchange","Id":id,"ChangeKey":key}}],"ConflictResolution":"AlwaysOverwrite","ClientSupportsIrm":true,"SendCalendarInvitationsOrCancellations":"SendToNone","MessageDisposition":"SendAndSaveCopy","SuppressReadReceipts":false,"ComposeOperation":"newMail","OutboundCharset":"AutoDetect","PromoteInlineAttachments":false,"SendOnNotFoundError":false,"InternetMessageId":format!("<{}@mpei.ru>",uuid::Uuid::new_v4())})
}
fn validate_files(files:&[OutgoingFile])->Result<()>{
    if files.len()>MAX_OUTGOING_COUNT||files.iter().any(|f|f.name.trim().is_empty()||f.bytes.len()>MAX_OUTGOING_FILE)||files.iter().map(|f|f.bytes.len()).sum::<usize>()>MAX_OUTGOING_TOTAL{return Err("Attachment limit: 8 files, 10 MiB each, 18 MiB total.".into());}
    Ok(())
}
pub fn send_with_files(account:&str,to:&str,cc:&str,bcc:&str,subject:&str,body:&str,files:Vec<OutgoingFile>)->Result<()>{
    validate_files(&files)?;
    if files.is_empty(){return send_text(account,to,cc,bcc,subject,body);}
    let mut create=send_request(to,cc,bcc,subject,body)?;
    create["MessageDisposition"]=json!("SaveOnly");
    let (mut probe,identity)=account_probe(account)?;
    // No retries after the first write. A partial failure may leave a server draft.
    let r=mail::service(&mut probe,"CreateItem",create.clone()).map_err(|_|"Draft creation not confirmed. Check Drafts before trying again.")?;
    let item=&confirmed(&r)?["Items"][0]["ItemId"];
    let id=txt(&item["Id"]);let mut key=txt(&item["ChangeKey"]);
    if id.is_empty()||key.is_empty(){return Err("Draft created without a usable ID or change key. Check Drafts.".into());}
    for file in &files{
        let r=mail::service(&mut probe,"CreateAttachment",attachment_request(&id,&key,file)).map_err(|_|"Attachment upload interrupted. Message not sent; check Drafts.")?;
        let attached=confirmed(&r).map_err(|_|"Attachment upload not confirmed. Message not sent; check Drafts.")?;
        key=txt(&attached["Attachments"][0]["AttachmentId"]["RootItemChangeKey"]);
        if key.is_empty(){return Err("Attachment change key missing. Message not sent; check Drafts.".into());}
    }
    let r=mail::service(&mut probe,"UpdateItem",draft_send_request(&id,&key,&create)).map_err(|_|"Send outcome unknown. Check Sent Items and Drafts before sending again.")?;
    confirmed(&r).map_err(|_|"Send not confirmed. Check Sent Items and Drafts before sending again.")?;
    let _=save_mail(&probe,&identity);Ok(())
}
pub fn send_text(account:&str,to:&str,cc:&str,bcc:&str,subject:&str,body:&str)->Result<()>{
    let req=send_request(to,cc,bcc,subject,body)?;
    let (mut probe,id)=account_probe(account)?;
    let r=mail::service(&mut probe,"CreateItem",req).map_err(|_|"Send outcome unknown. Check Sent Items before sending again.")?;
    confirmed(&r).map_err(|_|"Send not confirmed. Check Sent Items before sending again.")?;
    let _=save_mail(&probe,&id);Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn move_request_is_one_time_and_folder_scoped(){
        let src=Folder::standard("inbox","Inbox","inbox",false);
        let dst=Folder::standard("deleteditems","Deleted","trash",true);
        let mut m=Message{id:"conversation".into(),sender:String::new(),address:String::new(),subject:String::new(),preview:String::new(),date:"2026-12-08T12:00:00+03:00".into(),unread:false,attachment:false,item:false};
        let (action,r)=move_request(&m,&src,&dst).unwrap();
        assert_eq!(action,"ApplyConversationAction");
        let a=&r["ConversationActions"][0];
        assert_eq!(a["Action"],"Move");
        assert_eq!(a["ContextFolderId"]["BaseFolderId"]["Id"],"inbox");
        assert_eq!(a["DestinationFolderId"]["BaseFolderId"]["Id"],"deleteditems");
        assert_eq!(a["ConversationLastSyncTime"],"2026-12-08T09:00:00.000Z");
        assert!(move_request(&m,&src,&src).is_err());
        m.date.clear();assert!(move_request(&m,&src,&dst).is_err());
        m.item=true;
        let (action,r)=move_request(&m,&dst,&src).unwrap();
        assert_eq!(action,"MoveItem");
        assert_eq!(r["ItemIds"][0]["Id"],"conversation");
        assert_eq!(r["ToFolderId"]["BaseFolderId"]["Id"],"inbox");
    }
    #[test] fn mail_links_are_explicit_http_urls_only(){
        let body="See https://example.org/a, and https://example.org/a. file:///C:/test.exe";
        assert_eq!(text_mail_links(body),vec!["https://example.org/a".to_owned()]);
        assert!(safe_mail_link("javascript:alert(1)").is_none());
        assert!(safe_mail_link("https://user:pass@example.org/").is_none());
        assert!(safe_mail_link("file:///C:/test.exe").is_none());
        assert!(safe_mail_link("https://example.org/\n").is_none());
        let item=json!({"Body":{"BodyType":"HTML","Value":"<a href='https://example.org/real'>click</a><a href='file:///x'>bad</a>"}});
        let mut links=vec![];collect_links(&item,"",&mut links);
        assert_eq!(links,vec!["https://example.org/real".to_owned()]);
    }
    #[test] fn mail_body_removes_padding_but_keeps_paragraphs(){
        assert_eq!(normalize_mail_body(" \r\n \n Добрый день!  \n\n \nМатериалы\n \n"),"Добрый день!\n\nМатериалы");
        assert_eq!(normalize_mail_body("a\n    indented\n\n\n b\n"),"a\n    indented\n\n b");
        let item=json!({"Body":{"BodyType":"HTML","Value":"<div>Добрый день!</div>\n<p>Материалы<br>Лектор</p><script>hidden</script>"}});
        assert_eq!(plain_body(&item),"Добрый день!\n\nМатериалы\nЛектор");
    }
    #[test] fn summary_search_is_case_insensitive(){
        let m=Message{id:"x".into(),sender:"Иванов".into(),address:"".into(),subject:"Экзамен".into(),preview:"Материалы".into(),date:"".into(),unread:false,attachment:false,item:false};
        assert!(matches_summary(&m,"экзамен"));assert!(matches_summary(&m,"иванов"));assert!(!matches_summary(&m,"нет"));
    }
    #[test] fn recovery_is_bounded_and_only_for_session_errors(){
        let now=std::time::Instant::now();let mut gate=RecoveryGate::default();
        assert!(gate.begin(now));assert!(!gate.begin(now+std::time::Duration::from_secs(30)));
        assert!(gate.begin(now+std::time::Duration::from_secs(60)));
        gate.blocked=true;assert!(!gate.begin(now+std::time::Duration::from_secs(600)));
        assert!(mail_session_expired("HTTP 401: access refused"));
        assert!(mail_session_expired("HTTP 440: expired"));
        assert!(!mail_session_expired("HTTP 429: rate limited"));
        assert!(!mail_session_expired("Saved session belongs to another mailbox."));
        assert!(!mail_session_expired("HTTP 500; stopped."));
    }
    #[test] fn attachment_send_schema_matches_android(){
        let mut create=send_request("one@example.org","","","Test","body").unwrap();
        create["MessageDisposition"]=json!("SaveOnly");
        let file=OutgoingFile{name:"a.txt".into(),bytes:b"abc".to_vec()};
        let req=attachment_request("draft","key",&file);
        assert_eq!(req["Attachments"][0]["Content"],"YWJj");
        assert_eq!(req["ParentItemId"]["ChangeKey"],"key");
        assert!(validate_files(&[file]).is_ok());
        let send=draft_send_request("draft","updated",&create);
        assert_eq!(send["ItemChanges"][0]["ItemId"]["ChangeKey"],"updated");
        assert_eq!(send["MessageDisposition"],"SendAndSaveCopy");
        assert_eq!(send["SendOnNotFoundError"],false);
        assert_eq!(send["ItemChanges"][0]["Updates"].as_array().unwrap().len(),11);
    }
    #[test] fn compose_matches_android_and_escapes_text(){
        let r=send_request("one@example.org;two@example.org","","","Test","<x>&\nnext").unwrap();
        assert_eq!(r["MessageDisposition"],"SendAndSaveCopy");
        assert_eq!(r["Items"][0]["ToRecipients"].as_array().unwrap().len(),2);
        assert_eq!(r["Items"][0]["Body"]["Value"],"<div>&lt;x&gt;&amp;<br>next</div>");
        assert!(send_request("not an address","","","","").is_err());
        assert!(confirmed(&json!({"ResponseMessages":{"Items":[{}]}})).is_err());
    }
    #[test] fn attachments_skip_inline_and_duplicates(){
        let a=json!({"Attachments":[{"AttachmentId":{"Id":"a"},"Name":"file.pdf","Size":20},{"AttachmentId":{"Id":"b"},"IsInline":true}]});
        let mut files=vec![];collect_attachments(&a,&mut files);collect_attachments(&a,&mut files);
        assert_eq!(files.len(),1);assert_eq!(files[0].size,20);
    }
    #[test] fn thread_dates_are_localized(){
        assert_eq!(thread_date("2026-12-08T12:53:35Z"),"08.12.2026 15:53");
        assert_eq!(thread_date("unexpected"),"");
    }
}
