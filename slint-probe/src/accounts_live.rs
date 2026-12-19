use crate::{AccountData,DemoSession,MainWindow,MailData};
use mpei_rust_probe::{AuthPrompt,Service,Result,authenticated as backend, protected_store as store};
use slint::{ComponentHandle,Model,ModelRc,VecModel};
use std::{
    cell::RefCell,rc::Rc,collections::{HashMap,VecDeque},
    sync::mpsc::{self,Receiver,Sender},
    time::{Duration,Instant},
};
type Reply = Option<(String,String,bool)>;
type AuthChannel = Rc<RefCell<Option<Sender<Reply>>>>;
#[derive(Default)]
struct MailState {
    identity:String, folders:Vec<backend::Folder>,messages:Vec<backend::Message>,
    folder:usize,total:u64,attachments:Vec<backend::Attachment>,draft_files:Vec<DraftFile>,search_active:bool,last_draft:Option<store::LocalDraft>,reader:ReaderQueue,arrival:crate::desktop::InboxArrival,updated:HashMap<usize,i64>,
}
fn now_ts()->i64{chrono::Utc::now().timestamp()}
fn update_bars_label(ui:&MainWindow,updated:Option<i64>,now:i64){
    let g=ui.global::<AccountData>();
    let text=updated.map(|ts|crate::format_relative_time(ts,now)).unwrap_or_default();
    crate::set_text_if_changed(g.get_bars_updated(),&text,|v|g.set_bars_updated(v));
}
fn update_mail_label(ui:&MainWindow,state:&MailState,now:i64){
    let g=ui.global::<AccountData>();
    let text=state.updated.get(&state.folder).copied().map(|ts|crate::format_relative_time(ts,now)).unwrap_or_default();
    crate::set_text_if_changed(g.get_mail_updated(),&text,|v|g.set_mail_updated(v));
}
type MailStateRef=Rc<RefCell<MailState>>;
#[derive(Clone)]
struct ReaderRequest{ticket:u64,message:backend::Message,has_cache:bool}
#[derive(Default)]
struct ReaderQueue{
    ticket:u64,pending:Option<ReaderRequest>,marks:VecDeque<backend::Message>,mark_in_flight:Option<String>,
}
impl ReaderQueue{
    fn select(&mut self,message:backend::Message,has_cache:bool){
        self.ticket=self.ticket.wrapping_add(1);
        self.pending=Some(ReaderRequest{ticket:self.ticket,message,has_cache});
    }
    fn matches(&self,ticket:u64,id:&str,selected:&str)->bool{self.ticket==ticket&&id==selected}
    fn mark(&mut self,message:&backend::Message){
        if message.unread&&!message.item&&self.mark_in_flight.as_deref()!=Some(&message.id)&&!self.marks.iter().any(|m|m.id==message.id){self.marks.push_back(message.clone());}
    }
    fn remove_mark(&mut self,id:&str){self.marks.retain(|m|m.id!=id);}
}

use store::DraftFile;
trait DraftFileInfo{fn name(&self)->String;fn size(&self)->Option<u64>;}
impl DraftFileInfo for DraftFile{
    fn name(&self)->String{match self{Self::Local(p)=>p.file_name().unwrap_or_default().to_string_lossy().into_owned(),Self::Forward(a)=>a.name.clone()}}
    fn size(&self)->Option<u64>{match self{Self::Local(p)=>std::fs::metadata(p).ok().filter(|m|m.is_file()).map(|m|m.len()),Self::Forward(a)=>Some(a.size)}}
}
fn render_draft_files(ui:&MainWindow,state:&MailState){
    ui.global::<MailData>().set_draft_files(model(state.draft_files.iter().map(|f|f.name().into()).collect::<Vec<slint::SharedString>>()));
}
fn draft_snapshot(ui:&MainWindow,state:&MailState)->store::LocalDraft{
    let g=ui.global::<MailData>();
    store::LocalDraft{to:g.get_draft_to().to_string(),cc:g.get_draft_cc().to_string(),bcc:g.get_draft_bcc().to_string(),subject:g.get_draft_subject().to_string(),body:g.get_draft_body().to_string(),files:state.draft_files.clone(),send_pending:g.get_send_pending()}
}
fn flush_draft(ui:&MainWindow,state:&mut MailState)->Result<()>{
    if state.identity.is_empty(){return Ok(());}
    let draft=draft_snapshot(ui,state);
    if state.last_draft.as_ref()!=Some(&draft){
        store::save_draft(&state.identity,&draft)?;state.last_draft=Some(draft);
    }
    Ok(())
}
fn restore_draft(ui:&MainWindow,state:&mut MailState){
    let d=store::load_draft(&state.identity).unwrap_or_default();
    let g=ui.global::<MailData>();
    g.set_draft_to(d.to.clone().into());g.set_draft_cc(d.cc.clone().into());g.set_draft_bcc(d.bcc.clone().into());
    g.set_draft_subject(d.subject.clone().into());g.set_draft_body(d.body.clone().into());g.set_send_pending(d.send_pending);
    state.draft_files=d.files.clone();state.last_draft=Some(d);
    render_draft_files(ui,state);
}
fn reset_draft(ui:&MainWindow,state:&mut MailState){
    let g=ui.global::<MailData>();
    g.set_draft_to("".into());g.set_draft_cc("".into());g.set_draft_bcc("".into());g.set_draft_subject("".into());g.set_draft_body("".into());g.set_send_pending(false);
    state.draft_files.clear();render_draft_files(ui,state);
}
fn check_draft_files(files:&[DraftFile])->Result<()>{
    if files.len()>backend::MAX_OUTGOING_COUNT{return Err("Максимум 8 вложений".into());}
    let mut total=0u64;
    for file in files{
        let size=file.size().ok_or("Файл недоступен")?;
        if size>backend::MAX_OUTGOING_FILE as u64{return Err("Вложение больше 10 МиБ".into());}
        total+=size;
    }
    if total>backend::MAX_OUTGOING_TOTAL as u64{return Err("Вложения больше 18 МиБ суммарно".into());}
    Ok(())
}
fn load_draft_files(account:&str,files:&[DraftFile])->Result<Vec<backend::OutgoingFile>>{
    use std::io::Read;
    check_draft_files(files)?;
    let mut result=Vec::new();let mut total=0;
    for file in files{
        let bytes=match file{
            DraftFile::Local(path)=>{
                let mut bytes=Vec::new();std::fs::File::open(path).map_err(|_|"Файл недоступен")?.take(backend::MAX_OUTGOING_FILE as u64+1).read_to_end(&mut bytes).map_err(|_|"Не удалось прочитать файл")?;bytes
            }
            DraftFile::Forward(a)=>backend::download_attachment(account,a)?,
        };
        total+=bytes.len();
        if bytes.len()>backend::MAX_OUTGOING_FILE||total>backend::MAX_OUTGOING_TOTAL{return Err("Превышен размер вложений".into());}
        result.push(backend::OutgoingFile{name:file.name(),bytes});
    }
    Ok(result)
}

struct GuiPrompt { weak:slint::Weak<MainWindow>, rx:Receiver<Reply>, use_saved:bool, candidate:Option<(String,String,bool)> }
impl GuiPrompt {
    fn request(&self,stage:i32)->Result<(String,String,bool)> {
        self.weak.upgrade_in_event_loop(move |ui|ui.global::<AccountData>().set_auth_stage(stage))
            .map_err(|_|"Sign-in cancelled.")?;
        self.rx.recv_timeout(Duration::from_secs(600)).ok().flatten().ok_or("Sign-in cancelled.".into())
    }
}
impl AuthPrompt for GuiPrompt {
    fn credentials(&mut self,s:Service)->Result<(String,String)> {
        if self.use_saved{
            if let Some(c)=store::credentials(s){return Ok(c);}
            if let Some(password)=store::shared_password(){
                let (account,_,_)=self.request(5)?;let account=account.trim().to_owned();
                self.candidate=Some((account.clone(),password.clone(),true));return Ok((account,password));
            }
        }
        let (account,password,remember)=self.request(2)?;
        let account=account.trim().to_owned();
        self.candidate=Some((account.clone(),password.clone(),remember));Ok((account,password))
    }
    fn confirm_max(&mut self)->Result<bool>{Ok(self.request(3)?.0=="yes")}
    fn max_code(&mut self)->Result<String>{Ok(self.request(4)?.0)}
}
fn model<T:Clone+'static>(v:Vec<T>)->ModelRc<T>{ModelRc::new(VecModel::from(v))}
fn busy(ui:&MainWindow,service:Service)->bool{
    let g=ui.global::<AccountData>();
    match service{Service::Bars=>g.get_bars_busy(),Service::Mail=>g.get_mail_busy()}
}
fn set_busy(ui:&MainWindow,s:Service,v:bool){
    let g=ui.global::<AccountData>();match s{Service::Bars=>g.set_bars_busy(v),Service::Mail=>g.set_mail_busy(v)}
}
fn set_status(ui:&MainWindow,s:Service,text:String){
    let g=ui.global::<AccountData>();match s{Service::Bars=>g.set_bars_status(text.into()),Service::Mail=>g.set_mail_status(text.into())}
}
fn connected(ui:&MainWindow,s:Service)->bool{
    let g=ui.global::<DemoSession>();match s{Service::Bars=>g.get_bars_connected(),Service::Mail=>g.get_mail_connected()}
}
fn set_connected(ui:&MainWindow,s:Service,v:bool){
    let g=ui.global::<DemoSession>();match s{Service::Bars=>g.set_bars_connected(v),Service::Mail=>g.set_mail_connected(v)}
}
fn needs_auth(ui:&MainWindow,s:Service)->bool{let g=ui.global::<AccountData>();match s{Service::Bars=>g.get_bars_needs_auth(),Service::Mail=>g.get_mail_needs_auth()}}
fn set_needs_auth(ui:&MainWindow,s:Service,v:bool){let g=ui.global::<AccountData>();match s{Service::Bars=>g.set_bars_needs_auth(v),Service::Mail=>g.set_mail_needs_auth(v)}}
fn set_cached(ui:&MainWindow,s:Service,v:bool){let g=ui.global::<AccountData>();match s{Service::Bars=>g.set_bars_cached(v),Service::Mail=>g.set_mail_cached(v)}}
fn update_remembered(ui:&MainWindow,s:Service){let g=ui.global::<AccountData>();let v=store::has_credentials(s);g.set_bars_remembered(v);g.set_mail_remembered(v);}
fn notice(ui:&MainWindow,v:String){ui.global::<DemoSession>().set_notice(v.into());}
fn readable_error(err:&str)->String{if err.contains("cancelled"){"Вход отменён".into()}else if expired(err){"Сессия истекла. Подключитесь снова.".into()}else{format!("Ошибка: {err}")}}
fn expired(err:&str)->bool{
    backend::mail_session_expired(err)||["HTTP 401","HTTP 403","HTTP 440","Session expired","Saved cookies expired","No saved Rust session","Valid ses_bars cookie missing","Sign-in not accepted","another mailbox","Unexpected authenticated route","identity mismatch","Study route or student identity mismatch"].iter().any(|e|err.contains(e))
}
fn format_date(s:&str)->String{
    if let Ok(date)=chrono::DateTime::parse_from_rfc3339(s){
        let tz=chrono::FixedOffset::east_opt(3*3600).unwrap();
        let date=date.with_timezone(&tz);
        if date.date_naive()==chrono::Utc::now().with_timezone(&tz).date_naive(){return date.format("%H:%M").to_string();}
        return date.format("%d.%m").to_string();
    }
    // Exchange may return /Date(milliseconds+offset)/.
    if let Some(raw)=s.strip_prefix("/Date("){
        let first=raw.split(['+','-',')']).next().unwrap_or("");
        if let Some(date)=first.parse::<i64>().ok().and_then(chrono::DateTime::from_timestamp_millis){
            return date.with_timezone(&chrono::FixedOffset::east_opt(3*3600).unwrap()).format("%d.%m").to_string();
        }
    }
    s.chars().take(10).collect()
}
fn single_line(text:&str)->String{text.split_whitespace().collect::<Vec<_>>().join(" ")}
fn render_mail(ui:&MainWindow,state:&MailState,reset:bool){
    let g=ui.global::<MailData>();
    g.set_folders(model(state.folders.iter().map(|f|crate::Folder{name:f.name.clone().into(),glyph:f.glyph.clone().into()}).collect()));
    g.set_folder(state.folder as i32);
    g.set_move_folders(model(state.folders.iter().map(|f|slint::SharedString::from(f.name.as_str())).collect()));
    g.set_archive_index(state.folders.iter().position(|f|f.glyph=="archive").map(|i|i as i32).unwrap_or(-1));
    g.set_trash_index(state.folders.iter().position(|f|f.distinguished&&f.id=="deleteditems").map(|i|i as i32).unwrap_or(-1));
    g.set_messages(model(state.messages.iter().map(|m|crate::Message{id:m.id.clone().into(),folder:state.folder as i32,sender:m.sender.clone().into(),address:m.address.clone().into(),subject:if m.subject.is_empty(){"(без темы)".into()}else{m.subject.clone().into()},preview:single_line(&m.preview).into(),body:"".into(),date:format_date(&m.date).into(),attachment:m.attachment,unread:m.unread}).collect()));
    g.set_unread(state.folders.first().and_then(|f|f.unread_count).map(|n|n.min(i32::MAX as u64) as i32).unwrap_or(-1));
    g.set_search_active(state.search_active);g.set_more(!state.search_active&&(state.messages.len() as u64)<state.total);
    g.set_status(if state.messages.is_empty(){"Нет писем".into()}else{"".into()});
    if reset{
        g.set_reader_body("".into());g.set_reader_address("".into());g.set_reader_error("".into());g.set_reader_links(model(vec![]));g.set_attachments(model(vec![]));g.set_detail_ready(false);g.set_reader_loading(false);g.set_can_mark(false);g.set_reader_id("".into());
        g.set_revision(g.get_revision().wrapping_add(1));
    }
}
fn clear_mail(ui:&MainWindow,state:&MailStateRef){
    let mut state=state.borrow_mut();if !state.identity.is_empty(){if let Err(e)=store::forget_attachment_locations(&state.identity){notice(ui,e);}}reset_draft(ui,&mut state);if let Err(e)=flush_draft(ui,&mut state){notice(ui,e);}*state=MailState::default();render_mail(ui,&state,true);let g=ui.global::<MailData>();g.set_sent_revision(g.get_sent_revision().wrapping_add(1));
}
enum Data{Bars(backend::BarsSnapshot),Mail(backend::Mailbox)}
fn apply_data(ui:&MainWindow,s:Service,result:Result<Data>,mail:&MailStateRef,bars_updated:&Rc<RefCell<Option<i64>>>){
    set_busy(ui,s,false);update_remembered(ui,s);
    match result{
        Ok(Data::Bars(snapshot))=>{
            let now=now_ts();*bars_updated.borrow_mut()=Some(now);update_bars_label(ui,Some(now),now);
            crate::bars_live::apply(ui,snapshot);set_connected(ui,s,true);set_cached(ui,s,false);set_needs_auth(ui,s,false);set_status(ui,s,"Подключён · HTTP".into());
        }
        Ok(Data::Mail(data))=>{
            let mut state=mail.borrow_mut();let same=state.identity==data.identity;
            if !same{if let Err(e)=flush_draft(ui,&mut state){notice(ui,e);}}
            let draft_files=if same{std::mem::take(&mut state.draft_files)}else{vec![]};
            let last_draft=if same{state.last_draft.take()}else{None};
            let selected=ui.global::<MailData>().get_reader_id();
            let preserve=same&&state.folder==0&&!state.search_active&&!selected.is_empty()&&data.messages.iter().any(|m|m.id==selected.as_str());
            let mut reader=if same{std::mem::take(&mut state.reader)}else{ReaderQueue::default()};
            if !preserve{reader.pending=None;}
            let attachments=if preserve{std::mem::take(&mut state.attachments)}else{vec![]};
            let mut arrival=std::mem::take(&mut state.arrival);crate::desktop::inbox_observed(ui,&mut arrival,&data.identity,&data.messages);
            let mut updated=if same{std::mem::take(&mut state.updated)}else{HashMap::new()};
            let now=now_ts();updated.insert(0,now);
            *state=MailState{identity:data.identity,folders:data.folders,messages:data.messages,folder:0,total:data.total,attachments,draft_files,search_active:false,last_draft,reader,arrival,updated};
            update_mail_label(ui,&state,now);
            if !same{restore_draft(ui,&mut state);let g=ui.global::<MailData>();g.set_sent_revision(g.get_sent_revision().wrapping_add(1));}else{render_draft_files(ui,&state);}
            render_mail(ui,&state,!preserve);if preserve{restore_reader_index(ui,&state);}set_connected(ui,s,true);set_cached(ui,s,false);set_needs_auth(ui,s,false);set_status(ui,s,"Подключена · HTTP".into());
        }
        Err(error)=>{
            let text=readable_error(&error);
            set_status(ui,s,text.clone());
            if expired(&error)||!backend::saved(s){set_needs_auth(ui,s,true);}
            if connected(ui,s){set_cached(ui,s,true);}

            notice(ui,text);
        }
    }
}
// Rust callbacks run only on the GUI thread. Background requests return owned
// plain data through a private callback mailbox, never sharing Slint models.
enum Completed{BarsPoll(Result<backend::BarsSnapshot>),Move(Result<Option<u64>>,usize),Search(Result<backend::FolderSearch>),Account(Service,Result<Data>,bool,Option<String>),Page(Result<(Vec<backend::Message>,u64,Option<u64>)>,usize,bool),Detail(Result<backend::Detail>,ReaderRequest),Poll(Result<(Vec<backend::Message>,u64,Option<u64>)>),Download(Result<(String,String,std::path::PathBuf)>),ReadState(Result<Option<u64>>,String,bool),Send(Result<()>)}
fn start_account(ui:&MainWindow,s:Service,login:bool,use_saved:bool,auth:&AuthChannel,tx:&Sender<Completed>){
    let g=ui.global::<AccountData>();
    if busy(ui,s)||login&&g.get_auth_stage()!=0{return;}
    set_busy(ui,s,true);set_status(ui,s,"Соединение…".into());
    let mut prompt=if login{
        let (sender,receiver)=mpsc::channel();*auth.borrow_mut()=Some(sender);
        g.set_auth_service(if s==Service::Bars{1}else{2});g.set_auth_stage(1);
        Some(GuiPrompt{weak:ui.as_weak(),rx:receiver,use_saved,candidate:None})
    }else{None};
    let tx=tx.clone();
    std::thread::spawn(move||{
        let result=match s{Service::Bars=>backend::grades(prompt.as_mut().map(|p|p as &mut dyn AuthPrompt)).map(Data::Bars),Service::Mail=>backend::mailbox(prompt.as_mut().map(|p|p as &mut dyn AuthPrompt)).map(Data::Mail)};
        let warning=if result.is_ok(){prompt.and_then(|p|p.candidate).and_then(|(name,password,remember)|{
            let result=if remember{store::save_credentials(s,&name,&password)}else{store::forget_credentials(s)};
            result.err().map(|_|"Не удалось изменить сохранённый пароль.".to_owned())
        })}else{None};
        let _=tx.send(Completed::Account(s,result,login,warning));
    });
}
fn page(ui:&MainWindow,s:&MailStateRef,folder:usize,append:bool,tx:&Sender<Completed>){
    if busy(ui,Service::Mail)||!connected(ui,Service::Mail){return;}
    let state=s.borrow();
    let Some(target)=state.folders.get(folder).cloned()else{return;};
    let account=state.identity.clone();let offset=if append{state.messages.len() as u64}else{0};
    drop(state);
    let g=ui.global::<MailData>();
    if !append{
        let mut state=s.borrow_mut();state.folder=folder;state.search_active=false;
        update_mail_label(ui,&state,now_ts());
        let cached=store::cached_folder(&account,&target);
        let present=cached.is_some();let (rows,total)=cached.unwrap_or_default();
        state.messages=rows;state.total=total;render_mail(ui,&state,true);
        if needs_auth(ui,Service::Mail){g.set_status(if present{"Кэш · войдите снова"}else{"Нет сохранённых писем в папке"}.into());g.set_more(false);return;}
        g.set_status(if present{"Кэш · обновление…"}else{"Загрузка…"}.into());
    }else if needs_auth(ui,Service::Mail){return;}
    set_busy(ui,Service::Mail,true);g.set_more(false);
    let tx=tx.clone();
    std::thread::spawn(move||{let _=tx.send(Completed::Page(backend::folder_page(&account,&target,offset),folder,append));});
}
fn search(ui:&MainWindow,state:&MailStateRef,query:&str,tx:&Sender<Completed>){
    if busy(ui,Service::Mail)||needs_auth(ui,Service::Mail)||!connected(ui,Service::Mail){return;}
    let state=state.borrow();let Some(folder)=state.folders.get(state.folder).cloned()else{return;};let account=state.identity.clone();drop(state);
    let query=query.trim().to_owned();if query.is_empty(){return;}
    set_busy(ui,Service::Mail,true);let g=ui.global::<MailData>();g.set_search_running(true);g.set_more(false);g.set_status("Поиск по папке…".into());let tx=tx.clone();
    std::thread::spawn(move||{let _=tx.send(Completed::Search(backend::search_folder(&account,&folder,&query)));});
}
fn render_detail(ui:&MainWindow,state:&MailStateRef,d:backend::Detail){
    let g=ui.global::<MailData>();
    let mut links=d.links;
    for link in backend::text_mail_links(&d.body){if links.len()<64&&!links.contains(&link){links.push(link);}}
    g.set_reader_links(model(links.into_iter().filter_map(|s|backend::safe_mail_link(&s)).map(slint::SharedString::from).collect()));
    g.set_reader_body(backend::normalize_mail_body(&d.body).into());g.set_reader_address(d.address.into());
    let mut state=state.borrow_mut();state.attachments=d.attachments;render_attachments(ui,&state);g.set_detail_ready(true);
}
fn open_mail_link(ui:&MainWindow,raw:&str){
    // Accept only a link from the currently displayed reader, then validate again.
    let g=ui.global::<MailData>();
    if !g.get_detail_ready()||!g.get_reader_links().iter().any(|v|v.as_str()==raw){return;}
    let Some(url)=backend::safe_mail_link(raw)else{return;};
    #[cfg(windows)] {
        let target=url.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let verb="open\0".encode_utf16().collect::<Vec<_>>();
        let result=unsafe{windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(),verb.as_ptr(),target.as_ptr(),std::ptr::null(),std::ptr::null(),1)};
        if result as isize<=32{notice(ui,"Не удалось открыть ссылку.".into());}
    }
    #[cfg(not(windows))] {let _=url;notice(ui,"Открытие ссылки доступно в Windows".into());}
}
fn openable_attachment(path:&std::path::Path)->bool{
    // Do not hand executable/script/shortcut files to Windows ShellExecute.
    // Common document/media formats open through their registered application.
    path.is_file()&&path.extension().and_then(|e|e.to_str()).is_some_and(|e|matches!(e.to_ascii_lowercase().as_str(),
        "pdf"|"doc"|"docx"|"odt"|"rtf"|"txt"|"csv"|"xls"|"xlsx"|"ods"|"ppt"|"pptx"|"odp"|"png"|"jpg"|"jpeg"|"gif"|"webp"|"bmp"|"tif"|"tiff"|"mp3"|"wav"|"ogg"|"flac"|"mp4"|"mkv"|"webm"|"zip"|"7z"|"rar"|"epub"))
}
fn render_attachments(ui:&MainWindow,state:&MailState){
    let locations=store::attachment_locations(&state.identity);
    ui.global::<MailData>().set_attachments(model(state.attachments.iter().map(|f|crate::MailAttachment{
        id:f.id.clone().into(),name:f.name.clone().into(),
        size_label:if f.size==0{"".into()}else{format!("{} КБ",f.size.div_ceil(1024)).into()},
        can_open:locations.get(&f.id).is_some_and(|p|openable_attachment(p)),
    }).collect()));
}
fn open_attachment(ui:&MainWindow,state:&MailStateRef,id:&str){
    let state=state.borrow();if !state.attachments.iter().any(|f|f.id==id){return;}
    let locations=store::attachment_locations(&state.identity);
    let Some(path)=locations.get(id).filter(|p|openable_attachment(p))else{
        render_attachments(ui,&state);notice(ui,"Файл перемещён, удалён или имеет неподдерживаемый тип. Сохраните его заново.".into());return;
    };
    #[cfg(windows)] {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let file=path.as_os_str().encode_wide().chain(Some(0)).collect::<Vec<_>>();
        let verb="open\0".encode_utf16().collect::<Vec<_>>();
        let result=unsafe{ShellExecuteW(std::ptr::null_mut(),verb.as_ptr(),file.as_ptr(),std::ptr::null(),std::ptr::null(),1)};
        if result as isize<=32{notice(ui,"Не удалось открыть файл в Windows.".into());}
    }
    #[cfg(not(windows))] {let _=path;notice(ui,"Открытие файла доступно в Windows".into());}
}
fn download(ui:&MainWindow,state:&MailStateRef,id:&str,tx:&Sender<Completed>){
    if busy(ui,Service::Mail)||needs_auth(ui,Service::Mail)||!connected(ui,Service::Mail){return;}
    let state=state.borrow();let Some(file)=state.attachments.iter().find(|f|f.id==id).cloned()else{return;};let account=state.identity.clone();drop(state);
    #[cfg(windows)]
    {
        let safe=file.name.chars().map(|c|if c.is_control()||matches!(c,'/'|'\\'|':'|'*'|'?'|'"'|'<'|'>'|'|'){'_'}else{c}).take(180).collect::<String>();
        let safe=safe.trim_matches(['.',' ']);let safe=if safe.is_empty(){"attachment"}else{safe};
        let Some(path)=rfd::FileDialog::new().set_file_name(safe).save_file()else{return;};
        set_busy(ui,Service::Mail,true);let tx=tx.clone();
        std::thread::spawn(move||{
            let result=backend::download_attachment(&account,&file).and_then(|bytes|{
                use std::io::Write;
                let mut out=std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|_|"Cannot create file (existing files are never overwritten).")?;
                if out.write_all(&bytes).is_err(){drop(out);let _=std::fs::remove_file(&path);return Err("Unable to save attachment.".into());}
                drop(out);
                Ok((account.clone(),file.id.clone(),path))
            });let _=tx.send(Completed::Download(result));
        });
    }
    #[cfg(not(windows))]
    {let _=(file,account,tx);notice(ui,"Сохранение вложений доступно в Windows".into());}
}
fn restore_reader_index(ui:&MainWindow,state:&MailState){
    let g=ui.global::<MailData>();let selected=g.get_reader_id();
    g.set_poll_index(state.messages.iter().position(|msg|msg.id==selected.as_str()).map(|i|i as i32).unwrap_or(-1));
    g.set_poll_revision(g.get_poll_revision().wrapping_add(1));
}
fn detail(ui:&MainWindow,state:&MailStateRef,id:&str,tx:&Sender<Completed>){
    if !connected(ui,Service::Mail){return;}
    let (msg,account)={
        let state=state.borrow();
        let Some(msg)=state.messages.iter().find(|m|m.id==id).cloned()else{return;};
        (msg,state.identity.clone())
    };
    let g=ui.global::<MailData>();g.set_reader_id(id.into());g.set_reader_error("".into());g.set_reader_links(model(vec![]));
    state.borrow_mut().attachments.clear();g.set_attachments(model(vec![]));g.set_detail_ready(false);g.set_can_mark(!msg.item);
    let cache=store::cached_detail(&account,&msg);let has_cache=cache.is_some();
    let offline=needs_auth(ui,Service::Mail);
    g.set_reader_loading(!offline);
    if let Some(d)=cache{
        render_detail(ui,state,d);
        if !offline{state.borrow_mut().reader.mark(&msg);}
    }else{
        g.set_reader_body(if offline{"Письмо не сохранено в кэше"}else{"Загрузка письма…"}.into());
        g.set_reader_address(msg.address.clone().into());
    }
    if offline{let mut s=state.borrow_mut();s.reader.pending=None;s.reader.ticket=s.reader.ticket.wrapping_add(1);return;}
    state.borrow_mut().reader.select(msg,has_cache);
    pump_reader(ui,state,tx);
}
// Keep the cookie store and mutations serialized, but never block local selection.
// The newest pending body load takes priority over background read-state changes.
fn pump_reader(ui:&MainWindow,state:&MailStateRef,tx:&Sender<Completed>){
    if busy(ui,Service::Mail)||!connected(ui,Service::Mail){return;}
    let g=ui.global::<MailData>();
    if needs_auth(ui,Service::Mail){
        let mut s=state.borrow_mut();s.reader.pending=None;s.reader.marks.clear();
        if g.get_reader_loading(){g.set_reader_loading(false);g.set_reader_error("Сессия истекла. Подключитесь снова.".into());if !g.get_detail_ready(){g.set_reader_body("".into());}}
        return;
    }
    let mut s=state.borrow_mut();let account=s.identity.clone();
    if let Some(request)=s.reader.pending.take(){
        if request.message.id==g.get_reader_id().as_str(){
            drop(s);set_busy(ui,Service::Mail,true);let tx=tx.clone();
            mpei_rust_probe::log("[mail:reader] starting detail request");
            std::thread::spawn(move||{let result=backend::message_detail(&account,&request.message);let _=tx.send(Completed::Detail(result,request));});return;
        }
    }
    if let Some(msg)=s.reader.marks.pop_front(){
        s.reader.mark_in_flight=Some(msg.id.clone());
        drop(s);set_busy(ui,Service::Mail,true);let tx=tx.clone();
        mpei_rust_probe::log("[mail:reader] starting queued read-state update");
        std::thread::spawn(move||{let result=backend::set_read(&account,&msg,true);let _=tx.send(Completed::ReadState(result,msg.id,true));});
    }
}
// Preserve the previously loaded tail only when it overlaps the refreshed
// inbox head. Preserve the active reader by ID, even if its item moved away.
fn merge_inbox(mut head:Vec<backend::Message>,old:&[backend::Message],selected:&str)->Vec<backend::Message>{
    let overlap=head.last().and_then(|last|old.iter().position(|m|m.id==last.id));
    if let Some(i)=overlap{for msg in &old[i+1..]{if !head.iter().any(|m|m.id==msg.id){head.push(msg.clone());}}}
    if !selected.is_empty()&&!head.iter().any(|m|m.id==selected){
        if let Some(msg)=old.iter().find(|m|m.id==selected){head.push(msg.clone());}
    }
    head
}
fn poll(ui:&MainWindow,state:&MailStateRef,tx:&Sender<Completed>){
    let state=state.borrow();
    let Some(inbox)=state.folders.first().cloned()else{return;};
    let account=state.identity.clone();drop(state);
    set_busy(ui,Service::Mail,true);let tx=tx.clone();
    std::thread::spawn(move||{let _=tx.send(Completed::Poll(backend::folder_page(&account,&inbox,0)));});
}
fn service(i:i32)->Option<Service>{match i{1=>Some(Service::Bars),2=>Some(Service::Mail),_=>None}}

pub fn init(ui:&MainWindow)->slint::Timer{
    let g=ui.global::<AccountData>();g.set_live(true);
    ui.global::<DemoSession>().set_bars_connected(false);ui.global::<DemoSession>().set_mail_connected(false);
    crate::bars_live::clear(ui);
    let mail=Rc::new(RefCell::new(MailState::default()));
    let bars_updated=Rc::new(RefCell::new(None::<i64>));
    let auth:AuthChannel=Rc::new(RefCell::new(None));
    let (tx,rx)=mpsc::channel::<Completed>();
    let (weak,auth_ref,tx2)=(ui.as_weak(),auth.clone(),tx.clone());
    g.on_connect(move|i|{if let(Some(ui),Some(s))=(weak.upgrade(),service(i)){start_account(&ui,s,true,store::has_credentials(s)&&store::credentials(s).is_none(),&auth_ref,&tx2);}});
    let (weak,auth_ref,tx2,mail_ref)=(ui.as_weak(),auth.clone(),tx.clone(),mail.clone());
    g.on_refresh(move|i|{if let(Some(ui),Some(s))=(weak.upgrade(),service(i)){
        if needs_auth(&ui,s)||!backend::saved(s){start_account(&ui,s,true,s!=Service::Mail||store::credentials(s).is_none(),&auth_ref,&tx2);}
        else if s==Service::Mail&&connected(&ui,s){let folder=mail_ref.borrow().folder;page(&ui,&mail_ref,folder,false,&tx2);}
        else{start_account(&ui,s,false,false,&auth_ref,&tx2);}
    }});
    let (weak,mail_ref,bars_ref)=(ui.as_weak(),mail.clone(),bars_updated.clone());
    g.on_disconnect(move|i|{if let(Some(ui),Some(s))=(weak.upgrade(),service(i)){
        if busy(&ui,s){return;}
        match backend::disconnect(s){Ok(())=>{
            set_connected(&ui,s,false);set_cached(&ui,s,false);set_needs_auth(&ui,s,true);update_remembered(&ui,s);set_status(&ui,s,"".into());
            match s{
                Service::Bars=>{*bars_ref.borrow_mut()=None;update_bars_label(&ui,None,now_ts());crate::bars_live::clear(&ui)}
                Service::Mail=>{clear_mail(&ui,&mail_ref);update_mail_label(&ui,&mail_ref.borrow(),now_ts());}
            }
        },Err(e)=>notice(&ui,readable_error(&e))}
    }});
    let weak=ui.as_weak();
    g.on_forget(move|i|{if let(Some(ui),Some(s))=(weak.upgrade(),service(i)){
        if ui.global::<AccountData>().get_auth_stage()==0&&!busy(&ui,Service::Bars)&&!busy(&ui,Service::Mail){match store::forget_credentials(s){Ok(())=>update_remembered(&ui,s),Err(e)=>notice(&ui,readable_error(&e))}}
    }});
    let (weak,auth_ref)=(ui.as_weak(),auth.clone());
    g.on_submit(move|a,b,remember|{
        let Some(ui)=weak.upgrade()else{return;};let g=ui.global::<AccountData>();
        if g.get_auth_stage()<=1{return;}
        if let Some(sender)=auth_ref.borrow().as_ref(){
            g.set_auth_stage(1);let _=sender.send(Some((a.to_string(),b.to_string(),remember)));
        }
    });
    let (weak,auth_ref)=(ui.as_weak(),auth.clone());
    g.on_cancel(move||{
        let Some(ui)=weak.upgrade()else{return;};let g=ui.global::<AccountData>();if g.get_auth_stage()<=1{return;}
        if let Some(sender)=auth_ref.borrow().as_ref(){g.set_auth_stage(1);let _=sender.send(None);}
    });
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_search_folder(move|q|{if let Some(ui)=weak.upgrade(){search(&ui,&m,q.as_str(),&t);}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_exit_search(move||{if let Some(ui)=weak.upgrade(){let folder=m.borrow().folder;page(&ui,&m,folder,false,&t);}});
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_persist_draft(move||{if let Some(ui)=weak.upgrade(){if let Err(e)=flush_draft(&ui,&mut m.borrow_mut()){notice(&ui,e);}}});
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_discard_draft(move||{if let Some(ui)=weak.upgrade(){if ui.global::<MailData>().get_sending(){return;}let mut state=m.borrow_mut();reset_draft(&ui,&mut state);if let Err(e)=flush_draft(&ui,&mut state){notice(&ui,e);}}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_open_folder(move|i|{if let Some(ui)=weak.upgrade(){if i>=0{page(&ui,&m,i as usize,false,&t);}}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_more_messages(move||{if let Some(ui)=weak.upgrade(){let folder=m.borrow().folder;page(&ui,&m,folder,true,&t);}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_open_message(move|id|{if let Some(ui)=weak.upgrade(){detail(&ui,&m,id.as_str(),&t);}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_download(move|id|{if let Some(ui)=weak.upgrade(){download(&ui,&m,id.as_str(),&t);}});
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_open_attachment(move|id|{if let Some(ui)=weak.upgrade(){open_attachment(&ui,&m,id.as_str());}});
    let weak=ui.as_weak();
    ui.global::<MailData>().on_open_link(move|url|{if let Some(ui)=weak.upgrade(){open_mail_link(&ui,url.as_str());}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_move_message(move|id,dest|{
        let Some(ui)=weak.upgrade()else{return;};
        if busy(&ui,Service::Mail)||needs_auth(&ui,Service::Mail)||!connected(&ui,Service::Mail)||dest<0{return;}
        let state=m.borrow();
        let source_index=state.folder;
        if dest as usize==source_index||ui.global::<MailData>().get_reader_id().as_str()!=id.as_str(){return;}
        let Some(source)=state.folders.get(source_index).cloned()else{return;};
        let Some(target)=state.folders.get(dest as usize).cloned()else{return;};
        let Some(msg)=state.messages.iter().find(|msg|msg.id==id.as_str()).cloned()else{return;};
        let account=state.identity.clone();drop(state);
        set_busy(&ui,Service::Mail,true);let t=t.clone();
        std::thread::spawn(move||{let result=backend::move_message(&account,&msg,&source,&target);let _=t.send(Completed::Move(result,source_index));});
    });
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_set_read(move|id,read|{
        let Some(ui)=weak.upgrade()else{return;};if busy(&ui,Service::Mail)||needs_auth(&ui,Service::Mail)||!connected(&ui,Service::Mail){return;}
        let mut state=m.borrow_mut();let Some(msg)=state.messages.iter().find(|msg|msg.id==id.as_str()&&!msg.item).cloned()else{return;};let account=state.identity.clone();state.reader.remove_mark(id.as_str());state.reader.mark_in_flight=Some(msg.id.clone());drop(state);
        set_busy(&ui,Service::Mail,true);let t=t.clone();
        std::thread::spawn(move||{let result=backend::set_read(&account,&msg,read);let _=t.send(Completed::ReadState(result,msg.id,read));});
    });
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_send_text(move|to,cc,bcc,subject,body|{
        let Some(ui)=weak.upgrade()else{return;};if busy(&ui,Service::Mail)||needs_auth(&ui,Service::Mail)||!connected(&ui,Service::Mail){return;}
        let mut state=m.borrow_mut();let g=ui.global::<MailData>();if g.get_send_pending(){notice(&ui,"Проверьте отправленные и черновики перед повторной отправкой.".into());return;}
        let account=state.identity.clone();let files=state.draft_files.clone();
        g.set_send_pending(true);if let Err(e)=flush_draft(&ui,&mut state){g.set_send_pending(false);notice(&ui,e);return;}drop(state);
        set_busy(&ui,Service::Mail,true);g.set_sending(true);let t=t.clone();
        let (to,cc,bcc,subject,body)=(to.to_string(),cc.to_string(),bcc.to_string(),subject.to_string(),body.to_string());
        std::thread::spawn(move||{let result=match load_draft_files(&account,&files){Ok(files)=>backend::send_with_files(&account,&to,&cc,&bcc,&subject,&body,files),Err(e)=>Err(e)};let _=t.send(Completed::Send(result));});
    });
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_add_files(move||{
        let Some(ui)=weak.upgrade()else{return;};if ui.global::<MailData>().get_sending(){return;}
        #[cfg(windows)] {
            if let Some(paths)=rfd::FileDialog::new().pick_files(){
                let mut state=m.borrow_mut();let mut files=state.draft_files.clone();
                for path in paths{if !files.iter().any(|f|matches!(f,DraftFile::Local(p) if p==&path)){files.push(DraftFile::Local(path));}}
                match check_draft_files(&files){Ok(())=>{state.draft_files=files;render_draft_files(&ui,&state);},Err(e)=>notice(&ui,e)}
            }
        }
        #[cfg(not(windows))] {let _=&m;notice(&ui,"Выбор файлов доступен в Windows".into());}
    });
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_remove_file(move|i|{
        let Some(ui)=weak.upgrade()else{return;};if ui.global::<MailData>().get_sending(){return;}
        let mut state=m.borrow_mut();if i>=0&&(i as usize)<state.draft_files.len(){state.draft_files.remove(i as usize);render_draft_files(&ui,&state);}
    });
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_prepare_reply(move|forward|{
        let Some(ui)=weak.upgrade()else{return false;};if busy(&ui,Service::Mail){return false;}
        let mut state=m.borrow_mut();
        if !draft_snapshot(&ui,&state).empty(){notice(&ui,"Сначала завершите или удалите текущий черновик.".into());return false;}
        let files=if forward{state.attachments.iter().cloned().map(DraftFile::Forward).collect()}else{vec![]};
        if let Err(e)=check_draft_files(&files){notice(&ui,e);return false;}
        state.draft_files=files;render_draft_files(&ui,&state);true
    });
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_acknowledge_send(move||{if let Some(ui)=weak.upgrade(){if ui.global::<MailData>().get_sending(){return;}ui.global::<MailData>().set_send_pending(false);if let Err(e)=flush_draft(&ui,&mut m.borrow_mut()){notice(&ui,e);}}});
    let (weak,m,a,poll_tx,bars_ref)=(ui.as_weak(),mail.clone(),auth.clone(),tx.clone(),bars_updated.clone());
    let mut grade_tracker=crate::bars_live::GradeArrival::default();
    let mut displayed_bars:Option<backend::BarsSnapshot>=None;
    let mut deferred_bars:Option<backend::BarsSnapshot>=None;
    let mut last_bars=Instant::now();let mut bars_backoff=Duration::ZERO;
    let mut last_mail=Instant::now();let mut was_busy=false;let mut backoff=Duration::ZERO;let mut draft_tick=Instant::now();let mut draft_error=false;let mut updated_tick=Instant::now();
    let timer=slint::Timer::default();
    timer.start(slint::TimerMode::Repeated,Duration::from_millis(40),move||{
        let Some(ui)=weak.upgrade()else{return;};
        while let Ok(done)=rx.try_recv(){
            if !matches!(&done,Completed::Account(Service::Bars,..)|Completed::BarsPoll(_)){last_mail=Instant::now();}
            match done{
                Completed::BarsPoll(result)=>{
                    last_bars=Instant::now();set_busy(&ui,Service::Bars,false);
                    match result{
                        Ok(snapshot)=>{
                            bars_backoff=Duration::ZERO;
                            let now=now_ts();*bars_ref.borrow_mut()=Some(now);update_bars_label(&ui,Some(now),now);
                            crate::bars_live::observe_grades(&ui,&mut grade_tracker,&snapshot);
                            set_cached(&ui,Service::Bars,false);set_needs_auth(&ui,Service::Bars,false);
                            set_status(&ui,Service::Bars,"Подключён · HTTP".into());
                            if displayed_bars.as_ref()!=Some(&snapshot){deferred_bars=Some(snapshot);}else{deferred_bars=None;}
                        }
                        Err(e)=>{
                            bars_backoff=if bars_backoff.is_zero(){Duration::from_secs(900)}else{(bars_backoff*2).min(Duration::from_secs(3600))};
                            set_cached(&ui,Service::Bars,true);
                            if expired(&e){set_needs_auth(&ui,Service::Bars,true);}
                            set_status(&ui,Service::Bars,readable_error(&e));
                            mpei_rust_probe::log("[bars:poll] refresh failed; waiting for next interval or manual sign-in");
                        }
                    }
                }
                Completed::Move(result,folder)=>{
                    set_busy(&ui,Service::Mail,false);
                    match result{
                        Ok(count)=>{
                            let mut state=m.borrow_mut();
                            if let Some(inbox)=state.folders.first_mut(){inbox.unread_count=count;}
                            state.messages.clear();state.total=0;state.search_active=false;state.attachments.clear();
                            render_mail(&ui,&state,true);drop(state);
                            notice(&ui,"Перемещено. Обновление папки…".into());
                            page(&ui,&m,folder,false,&poll_tx);
                        }
                        Err(e)=>{if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_cached(&ui,Service::Mail,true);}notice(&ui,readable_error(&e));}
                    }
                }
                Completed::Search(result)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();g.set_search_running(false);
                    match result{
                        Ok(found)=>{let mut state=m.borrow_mut();state.search_active=true;state.total=found.messages.len() as u64;state.messages=found.messages;render_mail(&ui,&state,true);
                            g.set_status(format!("{} совпадений · проверено {} из {}{}",state.total,found.scanned,found.total,if found.complete{""}else{" · поиск неполный"}).into());set_cached(&ui,Service::Mail,false);}
                        Err(e)=>{let state=m.borrow();g.set_more(!state.search_active&&(state.messages.len() as u64)<state.total);g.set_status(readable_error(&e).into());if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_cached(&ui,Service::Mail,true);}}
                    }
                }
                Completed::Account(s,result,login,warning)=>{
                    if login{ui.global::<AccountData>().set_auth_stage(0);ui.global::<AccountData>().set_auth_service(0);*a.borrow_mut()=None;}
                    if s==Service::Bars{
                        last_bars=Instant::now();
                        if let Ok(Data::Bars(snapshot))=&result{
                            if login{grade_tracker=Default::default();}
                            crate::bars_live::observe_grades(&ui,&mut grade_tracker,snapshot);
                            displayed_bars=Some(snapshot.clone());deferred_bars=None;bars_backoff=Duration::ZERO;
                        }
                    }
                    apply_data(&ui,s,result,&m,&bars_ref);if let Some(w)=warning{notice(&ui,w);}
                }
                Completed::Page(result,folder,append)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();
                    match result{
                        Ok((rows,total,unread))=>{
                            let mut state=m.borrow_mut();
                            if folder==0&&!append{let account=state.identity.clone();crate::desktop::inbox_observed(&ui,&mut state.arrival,&account,&rows);}
                            if !append{let now=now_ts();state.updated.insert(folder,now);update_mail_label(&ui,&state,now);}
                            state.folder=folder;if let Some(f)=state.folders.get_mut(folder){f.unread_count=unread;}if !append{state.messages.clear();}
                            let empty=rows.is_empty();
                            for row in rows{if !state.messages.iter().any(|r|r.id==row.id){state.messages.push(row);}}
                            state.total=if empty{state.messages.len() as u64}else{total};let selected=g.get_reader_id();let preserve=!selected.is_empty()&&state.messages.iter().any(|msg|msg.id==selected.as_str());render_mail(&ui,&state,!append&&!preserve);if preserve{restore_reader_index(&ui,&state);}set_cached(&ui,Service::Mail,false);
                        }
                        Err(e)=>{let text=readable_error(&e);g.set_status(text.clone().into());set_cached(&ui,Service::Mail,true);if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_status(&ui,Service::Mail,text);}}
                    }
                }
                Completed::Poll(result)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();
                    match result{
                        Ok((rows,total,count))=>{
                            backoff=Duration::ZERO;let mut state=m.borrow_mut();
                            let now=now_ts();state.updated.insert(0,now);update_mail_label(&ui,&state,now);
                            let account=state.identity.clone();crate::desktop::inbox_observed(&ui,&mut state.arrival,&account,&rows);
                            if let Some(inbox)=state.folders.first_mut(){inbox.unread_count=count;}
                            if state.folder==0&&!state.search_active{
                                let selected=g.get_reader_id();state.messages=merge_inbox(rows,&state.messages,selected.as_str());state.total=total;
                                render_mail(&ui,&state,false);
                                g.set_poll_index(state.messages.iter().position(|msg|msg.id==selected.as_str()).map(|i|i as i32).unwrap_or(-1));
                                g.set_poll_revision(g.get_poll_revision().wrapping_add(1));
                            }else{g.set_unread(count.map(|n|n.min(i32::MAX as u64) as i32).unwrap_or(-1));}
                            set_cached(&ui,Service::Mail,false);set_needs_auth(&ui,Service::Mail,false);set_status(&ui,Service::Mail,"Подключена · HTTP".into());
                        }
                        Err(e)=>{
                            backoff=if backoff.is_zero(){Duration::from_secs(120)}else{(backoff*2).min(Duration::from_secs(900))};
                            set_cached(&ui,Service::Mail,true);if expired(&e){set_needs_auth(&ui,Service::Mail,true);}
                            set_status(&ui,Service::Mail,readable_error(&e));
                        }
                    }
                }
                Completed::Download(result)=>{
                    set_busy(&ui,Service::Mail,false);
                    match result{Ok((account,id,path))=>{
                        set_cached(&ui,Service::Mail,false);
                        match store::remember_attachment(&account,&id,&path){
                            Ok(())=>{let state=m.borrow();if state.identity==account{render_attachments(&ui,&state);}notice(&ui,"Вложение сохранено".into());}
                            Err(e)=>notice(&ui,format!("Вложение сохранено, но путь не запомнен: {e}")),
                        }
                    },Err(e)=>{if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_cached(&ui,Service::Mail,true);}notice(&ui,readable_error(&e));}}
                }
                Completed::ReadState(result,id,read)=>{
                    set_busy(&ui,Service::Mail,false);
                    let mut state=m.borrow_mut();state.reader.mark_in_flight=None;state.reader.remove_mark(&id);
                    match result{
                        Ok(count)=>{
                            if let Some(msg)=state.messages.iter_mut().find(|msg|msg.id==id){msg.unread=!read;}
                            if let Some(inbox)=state.folders.first_mut(){inbox.unread_count=count;}
                            // Update only the list and unread count; leave current reader/search status intact.
                            let g=ui.global::<MailData>();let status=g.get_status();let more=g.get_more();
                            render_mail(&ui,&state,false);g.set_status(status);g.set_more(more);restore_reader_index(&ui,&state);
                        }
                        Err(e)=>{if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_cached(&ui,Service::Mail,true);}notice(&ui,format!("Не удалось обновить статус прочтения: {}",readable_error(&e)));}
                    }
                }
                Completed::Send(result)=>{
                    set_busy(&ui,Service::Mail,false);ui.global::<MailData>().set_sending(false);
                    match result{Ok(())=>{let mut state=m.borrow_mut();reset_draft(&ui,&mut state);let g=ui.global::<MailData>();g.set_sent_revision(g.get_sent_revision().wrapping_add(1));match flush_draft(&ui,&mut state){Ok(())=>notice(&ui,"Письмо отправлено".into()),Err(e)=>notice(&ui,format!("Письмо отправлено, но не удалось удалить локальный черновик: {e}"))}},Err(e)=>{
                        // Only unknown delivery or partial server draft failures need a manual acknowledgement.
                        let pending=e.contains("Check Sent Items")||e.contains("check Drafts")||e.contains("Check Drafts");
                        ui.global::<MailData>().set_send_pending(pending);
                        let _=flush_draft(&ui,&mut m.borrow_mut());notice(&ui,readable_error(&e));
                    }}
                }
                Completed::Detail(result,request)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();
                    let current=m.borrow().reader.matches(request.ticket,&request.message.id,g.get_reader_id().as_str());
                    match result{
                        Ok(d)=>{
                            set_cached(&ui,Service::Mail,false);set_needs_auth(&ui,Service::Mail,false);
                            if current{
                                render_detail(&ui,&m,d);g.set_reader_loading(false);g.set_reader_error("".into());
                                let mut state=m.borrow_mut();
                                // Use the latest confirmed unread status, not a stale request snapshot.
                                if let Some(msg)=state.messages.iter().find(|msg|msg.id==request.message.id).cloned(){state.reader.mark(&msg);}
                            }
                        }
                        Err(e)=>{
                            let text=readable_error(&e);set_cached(&ui,Service::Mail,true);
                            if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_status(&ui,Service::Mail,text.clone());}
                            if current{
                                g.set_reader_loading(false);
                                g.set_reader_error(if request.has_cache{format!("Кэш · не удалось обновить: {text}")}else{format!("Не удалось загрузить: {text}")}.into());
                                if !request.has_cache{g.set_reader_body("".into());}
                            }
                        }
                    }
                }
            }
        }
        if updated_tick.elapsed()>=Duration::from_secs(1){
            updated_tick=Instant::now();
            let now=now_ts();
            update_bars_label(&ui,*bars_ref.borrow(),now);
            update_mail_label(&ui,&m.borrow(),now);
        }
        if draft_tick.elapsed()>=Duration::from_secs(1){
            draft_tick=Instant::now();
            match flush_draft(&ui,&mut m.borrow_mut()){Ok(())=>draft_error=false,Err(e)=>{if !draft_error{notice(&ui,e);draft_error=true;}}}
        }
        // Keep the open inspector and its local forecast intact until it is
        // closed. Background notifications need not reset interactive UI.
        if !connected(&ui,Service::Bars){
            grade_tracker=Default::default();displayed_bars=None;deferred_bars=None;bars_backoff=Duration::ZERO;
        }else if !busy(&ui,Service::Bars){
            if ui.global::<crate::BarsData>().get_selected_index()<0{
                if let Some(snapshot)=deferred_bars.take(){displayed_bars=Some(snapshot.clone());crate::bars_live::apply(&ui,snapshot);}
            }
            let minutes=ui.global::<DemoSession>().get_bars_interval().clamp(0,60);
            if minutes>0&&!needs_auth(&ui,Service::Bars)&&last_bars.elapsed()>=Duration::from_secs(minutes as u64*60).max(bars_backoff){
                last_bars=Instant::now();set_busy(&ui,Service::Bars,true);
                let tx=poll_tx.clone();
                std::thread::spawn(move||{let _=tx.send(Completed::BarsPoll(backend::grades(None)));});
            }
        }
        pump_reader(&ui,&m,&poll_tx);
        let current_busy=busy(&ui,Service::Mail);
        if was_busy&&!current_busy{last_mail=Instant::now();}
        was_busy=current_busy;
        let interval=Duration::from_secs((ui.global::<DemoSession>().get_mail_interval().clamp(1,15) as u64)*60);
        if !current_busy&&connected(&ui,Service::Mail)&&!needs_auth(&ui,Service::Mail)&&last_mail.elapsed()>=interval.max(backoff){
            last_mail=Instant::now();poll(&ui,&m,&poll_tx);
        }
    });
    if let Some(snapshot)=store::cached_bars(){crate::bars_live::apply(ui,snapshot);set_connected(ui,Service::Bars,true);set_cached(ui,Service::Bars,true);}
    if let Some(data)=store::cached_mailbox(){let mut state=mail.borrow_mut();*state=MailState{identity:data.identity,folders:data.folders,messages:data.messages,folder:0,total:data.total,attachments:vec![],draft_files:vec![],search_active:false,last_draft:None,reader:ReaderQueue::default(),arrival:Default::default(),updated:HashMap::new()};restore_draft(ui,&mut state);render_mail(ui,&state,true);set_connected(ui,Service::Mail,true);set_cached(ui,Service::Mail,true);}
    for s in [Service::Bars,Service::Mail]{update_remembered(ui,s);let saved=backend::saved(s);set_needs_auth(ui,s,!saved);if saved||(s==Service::Mail&&connected(ui,s)&&store::credentials(s).is_some()){start_account(ui,s,false,false,&auth,&tx);}else if connected(ui,s){set_status(ui,s,"Кэш · войдите снова".into());}}
    timer
}

#[cfg(test)]
mod poll_tests{
    use super::*;
    fn msg(id:&str)->backend::Message{backend::Message{id:id.into(),sender:String::new(),address:String::new(),subject:String::new(),preview:String::new(),date:String::new(),unread:false,attachment:false,item:false}}
    #[test]fn rapid_selection_keeps_only_latest_request_and_drops_stale_results(){
        let mut q=ReaderQueue::default();q.select(msg("a"),false);let first=q.pending.take().unwrap();
        q.select(msg("b"),false);q.select(msg("c"),true);
        assert!(!q.matches(first.ticket,"a","c"));
        let last=q.pending.take().unwrap();assert_eq!(last.message.id,"c");assert!(q.matches(last.ticket,"c","c"));assert!(!q.matches(last.ticket,"c",""));
    }
    #[test]fn auto_read_is_deduplicated_and_never_uses_conversation_action_for_items(){
        let mut q=ReaderQueue::default();let mut unread=msg("a");unread.unread=true;
        q.mark(&unread);q.mark(&unread);assert_eq!(q.marks.len(),1);
        q.mark_in_flight=Some(q.marks.pop_front().unwrap().id);q.mark(&unread);assert!(q.marks.is_empty());
        unread.id="item".into();unread.item=true;q.mark(&unread);q.mark(&msg("already read"));assert!(q.marks.is_empty());
    }
    #[test]fn preview_is_single_line(){assert_eq!(single_line("  hello\n\n world\t test"),"hello world test");}
    #[test]fn inbox_poll_preserves_loaded_tail_and_selected_id(){
        let old=vec![msg("a"),msg("b"),msg("c")];let rows=merge_inbox(vec![msg("new"),msg("a"),msg("b")],&old,"c");
        assert_eq!(rows.iter().map(|m|m.id.as_str()).collect::<Vec<_>>(),vec!["new","a","b","c"]);
        let rows=merge_inbox(vec![msg("new")],&old,"b");assert_eq!(rows.iter().map(|m|m.id.as_str()).collect::<Vec<_>>(),vec!["new","b"]);
    }
}
