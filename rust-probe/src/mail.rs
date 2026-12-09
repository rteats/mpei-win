use super::{MAIL, Options, Page, Probe, Result, Service, form_body, AuthPrompt, TerminalPrompt, json_body, session};
use reqwest::Url;
use scraper::{Html, Selector};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, BTreeSet}, path::Path};
const ROOT: &str = "https://mail.mpei.ru/owa/";
fn url(path: &str) -> Url { Service::Mail.url(path) }
fn select(s: &str) -> Selector { Selector::parse(s).expect("fixed selector") }
struct Form { action: Url, fields: Vec<(String,String)>, user: String, password: String }
fn login_form(page: &Page) -> Result<Form> {
    let doc = Html::parse_document(&page.body);
    let fs = select("form"); let ins = select("input[name]:not([disabled])");
    let mut forms = doc.select(&fs).filter(|f| f.select(&ins).any(|i| i.value().attr("type").unwrap_or("").eq_ignore_ascii_case("password")));
    let f = forms.next().ok_or("No recognized password form; no credentials requested.")?;
    if forms.next().is_some() || !f.value().attr("method").unwrap_or("").eq_ignore_ascii_case("post") { return Err("Ambiguous or invalid login form.".into()); }
    let action = page.url.join(f.value().attr("action").unwrap_or("")).map_err(|_| "Invalid form action.")?;
    if !Service::Mail.trusted(&action) || !action.path().eq_ignore_ascii_case("/CookieAuth.dll") { return Err("Untrusted login action.".into()); }
    let inputs: Vec<_> = f.select(&ins).collect();
    let passwords: Vec<_> = inputs.iter().filter(|i| i.value().attr("type").unwrap_or("").eq_ignore_ascii_case("password")).collect();
    let users: Vec<_> = inputs.iter().filter(|i| matches!(i.value().attr("type").unwrap_or("").to_ascii_lowercase().as_str(), "text" | "email" | "")).collect();
    let preferred: Vec<_> = users.iter().copied().filter(|i| { let n = i.value().attr("name").unwrap_or("").to_ascii_lowercase(); ["user","login","account","email"].iter().any(|w| n.contains(*w)) }).collect();
    let users = if preferred.is_empty() { users } else { preferred };
    if users.len() != 1 || passwords.len() != 1 { return Err("Ambiguous credential fields.".into()); }
    let user = users[0].value().attr("name").unwrap_or("").to_owned();
    let password = passwords[0].value().attr("name").unwrap_or("").to_owned();
    let fields = inputs.iter().filter_map(|i| {
        let name = i.value().attr("name")?;
        if name == user || name == password { return None; }
        let kind = i.value().attr("type").unwrap_or("").to_ascii_lowercase();
        let value = i.value().attr("value").unwrap_or("");
        if kind == "hidden" { Some((name.into(), value.into())) }
        else if matches!(kind.as_str(), "checkbox"|"radio") && i.value().attr("checked").is_some() { Some((name.into(), if value.is_empty() { "on" } else { value }.into())) }
        else { None }
    }).collect();
    Ok(Form { action, fields, user, password })
}
pub(super) fn login(probe: &mut Probe, prompt: &mut dyn AuthPrompt) -> Result<String> {
    let page = probe.get("login page",url("/owa/"),Options { follow_redirects:true,allow_basic:true,..Options::default() })?;
    if page.status == 401 {
        println!("Server requested HTTP Basic authentication over HTTPS.");
        let (account,password)=prompt.credentials(Service::Mail)?;
        if account.is_empty() || account.contains(':') || password.is_empty() { return Err("Empty or invalid credentials.".into()); }
        probe.auth = Some((account,password));
        probe.get("Basic authentication",page.url,Options {follow_redirects:true,skip_body:true,..Options::default()})?;
    } else {
        let form = login_form(&page)?;
        let (account,password)=prompt.credentials(Service::Mail)?;
        if account.is_empty() || password.is_empty() { return Err("Empty credentials.".into()); }
        let mut fields = form.fields; fields.push((form.user,account)); fields.push((form.password,password));
        let mut opt = Options::default().referer(&page.url).header("Origin",MAIL).header("Content-Type","application/x-www-form-urlencoded"); opt.allow_redirect = true; opt.skip_body = true;
        probe.post("credentials",form.action,form_body(&fields),opt)?;
        probe.get("landing",url("/owa/"),Options { follow_redirects:true,skip_body:true,..Options::default() })?;
    }
    verify(probe,None)
}
pub(super) fn verify(probe: &mut Probe, expected: Option<&str>) -> Result<String> {
    let data = probe.post("session verification",url("/owa/sessiondata.ashx?appcacheclient=0"),vec![],Options::default().header("Origin",MAIL).header("Referer",ROOT).header("Accept","*/*"))?.json()?;
    let settings = &data["owaUserConfig"]["SessionSettings"];
    let identity = ["UserPrincipalName","UserEmailAddress","LogonEmailAddress"].iter().find_map(|k| settings[*k].as_str().map(str::trim).filter(|s| !s.is_empty())).ok_or("Authenticated mailbox identity missing.")?;
    let account = format!("{:x}",Sha256::digest(identity.to_lowercase().as_bytes()));
    if expected.is_some_and(|s| s != account) { return Err("Saved session belongs to another mailbox.".into()); }
    println!("SUCCESS: authenticated mailbox identity verified.");
    Ok(account)
}
pub(super) fn verify_exchange(value: &Value) -> Result<()> {
    if !value.is_object() || value["ResponseCode"].as_str().unwrap_or("NoError") != "NoError" || value["ResponseClass"].as_str().unwrap_or("Success") != "Success" { return Err("Exchange rejected the read-only request.".into()); }
    Ok(())
}
// Match Python insertion order: WCF's __type discriminator must come first.
fn envelope(action: &str, body: Value) -> Value {
    json!({"__type":format!("{action}JsonRequest:#Exchange"),"Header":{"__type":"JsonRequestHeaders:#Exchange","RequestServerVersion":"Exchange2013","TimeZoneContext":{"__type":"TimeZoneContext:#Exchange","TimeZoneDefinition":{"__type":"TimeZoneDefinitionType:#Exchange","Id":"Russian Standard Time"}}},"Body":body})
}
pub(super) fn service(probe: &mut Probe, action: &str, body: Value) -> Result<Value> {
    let (action_id,action_name) = match action { "FindFolder" => ("-8","FindFolder"), "FindConversation" => ("-5","Browse_All"), "GetConversationItems" => ("-8","GetConversationItemsAction"), "FindItem" => ("-35","Browse_All"), "GetItem" => ("-37","GetMailItem"), "GetAttachment" => ("-8","GetAttachment"), "ApplyConversationAction" => ("-8","ApplyConversationAction"), "MoveItem" => ("-8","MoveItem"), "CreateItem" if body["MessageDisposition"]=="SaveOnly" => ("-38","CreateMessageForCompose"), "CreateItem" => ("-37","CreateMessageForComposeSend"), "CreateAttachment" => ("-39","CreateAttachmentAction"), "UpdateItem" => ("-40","UpdateMessageForComposeSend"), _ => return Err("Unsupported mailbox action.".into()) };
    let mut route = url("/owa/service.svc"); route.query_pairs_mut().append_pair("action",action).append_pair("ID",action_id).append_pair("AC","1");
    let values: BTreeSet<String> = probe.cookies.get_request_values(&route).filter(|(k,_)| k.eq_ignore_ascii_case("X-OWA-CANARY")).map(|(_,v)| v.to_owned()).collect();
    if values.len() != 1 { return Err("Missing or ambiguous X-OWA-CANARY cookie.".into()); }
    let canary = values.into_iter().next().unwrap();
    if canary.is_empty() { return Err("Empty X-OWA-CANARY cookie.".into()); }
    let payload = envelope(action, body);
    let opt = Options::default().header("X-OWA-CANARY",&canary).header("Action",action).header("X-OWA-ActionName",action_name)
        .header("X-OWA-ActionId",action_id).header("X-OWA-Attempt","1").header("X-Requested-With","XMLHttpRequest")
        .header("Content-Type","application/json; charset=UTF-8").header("Accept","*/*").header("Origin",MAIL).header("Referer",ROOT);
    let value = probe.post(action,route,json_body(&payload)?,opt)?.json()?;
    let body = &value["Body"]; verify_exchange(body)?; Ok(body.clone())
}
pub(super) fn paging(offset: u64,count: u64) -> Value { json!({"__type":"IndexedPageView:#Exchange","BasePoint":"Beginning","Offset":offset,"MaxEntriesReturned":count}) }
pub(super) fn folder_body(offset: u64) -> Value { json!({"__type":"FindFolderRequest:#Exchange","Traversal":"Deep","FolderShape":{"__type":"FolderResponseShape:#Exchange","BaseShape":"AllProperties","AdditionalProperties":[{"__type":"ExtendedPropertyUri:#Exchange","PropertyTag":"0x10f4","PropertyType":"Boolean"}]},"ParentFolderIds":[{"__type":"DistinguishedFolderId:#Exchange","Id":"msgfolderroot"}],"Paging":paging(offset,100)}) }
pub(super) fn inbox_body() -> Value { json!({"__type":"FindConversationRequest:#Exchange","ParentFolderId":{"__type":"TargetFolderId:#Exchange","BaseFolderId":{"__type":"DistinguishedFolderId:#Exchange","Id":"inbox"}},"ConversationShape":{"__type":"ConversationResponseShape:#Exchange","BaseShape":"IdOnly"},"ShapeName":"ConversationListView","Paging":paging(0,10),"ViewFilter":"All","SortOrder":[{"__type":"SortResults:#Exchange","Order":"Descending","Path":{"__type":"PropertyUri:#Exchange","FieldURI":"ConversationLastDeliveryTime"}}]}) }
fn folders(probe: &mut Probe) -> Result<Vec<String>> {
    let mut found = BTreeMap::new(); let mut offset = 0;
    for _ in 0..5 {
        let result = service(probe,"FindFolder",folder_body(offset))?;
        let first = result["ResponseMessages"]["Items"].as_array().and_then(|a| a.first()).ok_or("Missing folder response.")?;
        verify_exchange(first)?;
        let root = &first["RootFolder"];
        let rows = root["Folders"].as_array().ok_or("Missing folder list.")?;
        for row in rows {
            if let (Some(id),Some(name)) = (row["FolderId"]["Id"].as_str(),row["DisplayName"].as_str()) {
                if !id.is_empty() && !name.is_empty() { found.insert(id.to_owned(),name.to_owned()); }
            }
        }
        if root["IncludesLastItemInRange"].as_bool().unwrap_or(rows.len() < 100) || rows.is_empty() { break; }
        let next = root["IndexedPagingOffset"].as_u64().unwrap_or(offset + rows.len() as u64);
        if next <= offset { return Err("Folder pagination did not advance.".into()); } offset = next;
    }
    println!("SUCCESS: received {} folder(s).",found.len()); Ok(found.into_values().collect())
}
fn inbox(probe: &mut Probe) -> Result<Vec<Value>> {
    let data = service(probe,"FindConversation",inbox_body())?;
    let rows = data["Conversations"].as_array().ok_or("Missing inbox conversations.")?;
    if rows.iter().any(|row| row["ConversationId"]["Id"].as_str().is_none_or(str::is_empty)) { return Err("Malformed inbox metadata.".into()); }
    let total = data["TotalConversationsInView"].as_u64().unwrap_or(rows.len() as u64);
    let unread: u64 = rows.iter().filter_map(|row| row["UnreadCount"].as_u64()).sum();
    println!("SUCCESS: received {} inbox conversation(s); total={total}, unread messages on page={unread}.",rows.len());
    Ok(rows.clone())
}
pub fn run(probe: &mut Probe, expected: Option<&str>, path: &Path, show: bool) -> Result<()> {
    let account = match expected { Some(id) => verify(probe,Some(id))?, None => login(probe,&mut TerminalPrompt)? };
    session::save(path,&account,&probe.cookies)?;
    let folders = folders(probe)?;
    let rows = inbox(probe)?;
    session::save(path,&account,&probe.cookies)?;
    println!("SUCCESS: verified Mail session, folders and inbox without a browser.");
    if show {
        println!("Folders: {}",folders.join(", "));
        for row in rows {
            println!("{} | {} | {}",row["LastDeliveryTime"].as_str().unwrap_or(""),row["UniqueSenders"][0].as_str().unwrap_or(""),row["ConversationTopic"].as_str().unwrap_or(""));
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn assert_type_position(value: &Value) {
        if let Some(map) = value.as_object() {
            if map.contains_key("__type") {
                assert_eq!(map.keys().next().map(String::as_str), Some("__type"));
            }
            for child in map.values() { assert_type_position(child); }
        } else if let Some(items) = value.as_array() {
            for child in items { assert_type_position(child); }
        }
    }
    #[test] fn exchange_wire_order() {
        for (action, body) in [("FindFolder", folder_body(0)), ("FindConversation", inbox_body())] {
            let raw = json_body(&envelope(action, body)).unwrap();
            assert!(raw.starts_with(b"{\"__type\":"));
            let parsed: Value = serde_json::from_slice(&raw).unwrap();
            assert_type_position(&parsed);
        }
    }
    #[test] fn form_and_payload() {
        let page = Page{url:url("/CookieAuth.dll"),status:200,body:"<form method='post' action='/CookieAuth.dll'><input name='user' type='text'><input name='password' type='password'><input type='hidden' name='destination' value='/owa/'></form>".into()};
        let form=login_form(&page).unwrap(); assert_eq!(form.user,"user"); assert_eq!(form.fields[0].1,"/owa/");
        assert_eq!(inbox_body()["ParentFolderId"]["BaseFolderId"]["Id"],"inbox");
    }
}

