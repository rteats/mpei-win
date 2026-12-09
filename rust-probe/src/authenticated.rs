//! Shared authenticated read-only client. The CLI and Slint use the same
//! request, identity, cookie and DPAPI implementation.
use super::{AuthPrompt, Probe, Result, Service, bars, mail, session};
use serde_json::{Value,json};
use serde::{Deserialize,Serialize};
use crate::protected_store as store;

#[derive(Clone,Serialize,Deserialize)]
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
fn verified_mail(prompt:Option<&mut dyn AuthPrompt>)->Result<(Probe,String)> {
    let (mut probe,id)=match prompt{
        Some(p)=>{let mut probe=Probe::new(Service::Mail)?;let id=mail::login(&mut probe,p)?;(probe,id)}
        None=>{let (mut p,id)=restore(Service::Mail)?;mail::verify(&mut p,Some(&id))?;(p,id)}
    };
    // Persist only identity and cookies. Drop credentials before later data requests.
    session::save(&session::path(Service::Mail)?,&id,&probe.cookies)?;
    probe.auth=None;
    Ok((probe,id))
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
    let (mut probe,identity)=verified_mail(prompt)?;
    let folders=folders(&mut probe)?;
    let (messages,total)=conversations(&mut probe,&folders[0],0)?;
    save_mail(&probe,&identity)?;
    let mailbox=Mailbox{identity,folders,messages,total};store::cache_mailbox(&mailbox);Ok(mailbox)
}
pub fn folder_page(account:&str,folder:&Folder,offset:u64)->Result<(Vec<Message>,u64,Option<u64>)>{
    let (mut probe,identity)=verified_mail(None)?;
    if identity!=account{return Err("Saved session belongs to another mailbox.".into());}
    let result=conversations(&mut probe,folder,offset)?;
    let count=if folder.id=="inbox" && folder.distinguished && offset==0 {folders(&mut probe).ok().and_then(|f|f.first().and_then(|f|f.unread_count))}else{folder.unread_count};
    save_mail(&probe,&identity)?;store::cache_page(&identity,folder,offset,&result,count);Ok((result.0,result.1,count))
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Detail {pub body:String,pub address:String}
fn thread_date(raw:&str)->String {
    chrono::DateTime::parse_from_rfc3339(raw).ok().map(|d|d.with_timezone(&chrono::FixedOffset::east_opt(3*3600).unwrap()).format("%d.%m.%Y %H:%M").to_string()).unwrap_or_default()
}
fn plain_body(item:&Value)->String{
    let raw=item.get("UniqueBody").or_else(||item.get("NormalizedBody")).or_else(||item.get("Body")).unwrap_or(&Value::Null);
    let body=txt(&raw["Value"]);
    if raw["BodyType"].as_str().is_some_and(|s|s.eq_ignore_ascii_case("HTML")){
        // No HTML renderer, network content, script, images or links are loaded.
        let doc=scraper::Html::parse_fragment(&body);
        doc.root_element().text().collect::<Vec<_>>().join(" ")
    }else{body}
}
pub fn message_detail(account:&str,message:&Message)->Result<Detail>{
    let (mut probe,identity)=verified_mail(None)?;
    if identity!=account{return Err("Saved session belongs to another mailbox.".into());}
    let mut parts=vec![];let mut address=String::new();let mut single_body=String::new();
    if message.item {
        let req=json!({"__type":"GetItemRequest:#Exchange","ItemIds":[{"__type":"ItemId:#Exchange","Id":message.id}],"ItemShape":{"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly","FilterHtmlContent":true,"BlockExternalImagesIfSenderUntrusted":true,"AddBlankTargetToLinks":true,"ClientSupportsIrm":true,"MaximumBodySize":2097152,"MaximumRecipientsToReturn":10}});
        let r=mail::service(&mut probe,"GetItem",req)?;
        let first=&r["ResponseMessages"]["Items"][0];mail::verify_exchange(first)?;
        let entries=first["Items"].as_array().ok_or("Missing message.")?;
        for item in entries {parts.push(plain_body(item));address=txt(&item["From"]["Mailbox"]["EmailAddress"]);}
    } else {
        let req=json!({"__type":"GetConversationItemsRequest:#Exchange","Conversations":[{"__type":"ConversationRequestType:#Exchange","ConversationId":{"__type":"ItemId:#Exchange","Id":message.id},"SyncState":""}],"ItemShape":{"__type":"ItemResponseShape:#Exchange","BaseShape":"IdOnly","FilterHtmlContent":true,"BlockExternalImagesIfSenderUntrusted":true,"AddBlankTargetToLinks":true,"ClientSupportsIrm":false,"MaximumBodySize":2097152,"MaximumRecipientsToReturn":10},"ShapeName":"ItemPartUniqueBody","SortOrder":"DateOrderDescending","MaxItemsToReturn":100});
        let r=mail::service(&mut probe,"GetConversationItems",req)?;
        let first=&r["ResponseMessages"]["Items"][0];mail::verify_exchange(first)?;
        let nodes=first["Conversation"]["ConversationNodes"].as_array().ok_or("Missing conversation.")?;
        for node in nodes{if let Some(items)=node["Items"].as_array(){for item in items{
            let from=item.get("From").or_else(||item.get("Sender")).unwrap_or(&Value::Null);
            if address.is_empty(){address=txt(&from["Mailbox"]["EmailAddress"]);}
            let sender=txt(&from["Mailbox"]["Name"]);
            let body=plain_body(item);single_body=body.clone();
            let date=thread_date(&txt(&item["DateTimeReceived"]));
            let heading=if date.is_empty(){sender}else{format!("{sender} · {date}")};
            parts.push(format!("{heading}\n{body}"));
        }}}
    }
    if parts.is_empty(){return Err("Message body unavailable.".into());}
    save_mail(&probe,&identity)?;
    let detail=Detail{body:if parts.len()==1&&!message.item{single_body}else{parts.join("\n\n──────────\n\n")},address};store::cache_detail(&identity,message,&detail);Ok(detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn thread_dates_are_localized(){
        assert_eq!(thread_date("2026-12-08T12:53:35Z"),"08.12.2026 15:53");
        assert_eq!(thread_date("unexpected"),"");
    }
}
