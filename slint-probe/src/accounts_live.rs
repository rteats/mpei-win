use crate::{AccountData,DemoSession,MainWindow,MailData};
use mpei_rust_probe::{AuthPrompt,Service,Result,authenticated as backend, protected_store as store};
use slint::{ComponentHandle,ModelRc,VecModel};
use std::{
    cell::RefCell,rc::Rc,
    sync::mpsc::{self,Receiver,Sender},
    time::{Duration,Instant},
};
type Reply = Option<(String,String,bool)>;
type AuthChannel = Rc<RefCell<Option<Sender<Reply>>>>;
#[derive(Default)]
struct MailState {
    identity:String, folders:Vec<backend::Folder>,messages:Vec<backend::Message>,
    folder:usize,total:u64,attachments:Vec<backend::Attachment>,draft_files:Vec<DraftFile>,
}
type MailStateRef=Rc<RefCell<MailState>>;
#[derive(Clone)]
enum DraftFile{Local(std::path::PathBuf),Forward(backend::Attachment)}
impl DraftFile{
    fn name(&self)->String{match self{Self::Local(p)=>p.file_name().unwrap_or_default().to_string_lossy().into_owned(),Self::Forward(a)=>a.name.clone()}}
    fn size(&self)->Option<u64>{match self{Self::Local(p)=>std::fs::metadata(p).ok().filter(|m|m.is_file()).map(|m|m.len()),Self::Forward(a)=>Some(a.size)}}
}
fn render_draft_files(ui:&MainWindow,state:&MailState){
    ui.global::<MailData>().set_draft_files(model(state.draft_files.iter().map(|f|f.name().into()).collect::<Vec<slint::SharedString>>()));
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
fn render_mail(ui:&MainWindow,state:&MailState,reset:bool){
    let g=ui.global::<MailData>();
    g.set_folders(model(state.folders.iter().map(|f|crate::Folder{name:f.name.clone().into(),glyph:f.glyph.clone().into()}).collect()));
    g.set_folder(state.folder as i32);
    g.set_messages(model(state.messages.iter().map(|m|crate::Message{id:m.id.clone().into(),folder:state.folder as i32,sender:m.sender.clone().into(),address:m.address.clone().into(),subject:if m.subject.is_empty(){"(без темы)".into()}else{m.subject.clone().into()},preview:m.preview.clone().into(),body:"".into(),date:format_date(&m.date).into(),attachment:m.attachment,unread:m.unread}).collect()));
    g.set_unread(state.folders.first().and_then(|f|f.unread_count).map(|n|n.min(i32::MAX as u64) as i32).unwrap_or(-1));
    g.set_more((state.messages.len() as u64)<state.total);
    g.set_status(if state.messages.is_empty(){"Нет писем".into()}else{"".into()});
    if reset{
        g.set_reader_body("".into());g.set_reader_address("".into());g.set_attachments(model(vec![]));g.set_detail_ready(false);g.set_can_mark(false);g.set_reader_id("".into());
        g.set_revision(g.get_revision().wrapping_add(1));
    }
}
fn clear_mail(ui:&MainWindow,state:&MailStateRef){
    *state.borrow_mut()=MailState::default();render_mail(ui,&state.borrow(),true);render_draft_files(ui,&state.borrow());let g=ui.global::<MailData>();g.set_sent_revision(g.get_sent_revision().wrapping_add(1));
}
enum Data{Bars(backend::BarsSnapshot),Mail(backend::Mailbox)}
fn apply_data(ui:&MainWindow,s:Service,result:Result<Data>,mail:&MailStateRef){
    set_busy(ui,s,false);update_remembered(ui,s);
    match result{
        Ok(Data::Bars(snapshot))=>{
            crate::bars_live::apply(ui,snapshot);set_connected(ui,s,true);set_cached(ui,s,false);set_needs_auth(ui,s,false);set_status(ui,s,"Подключён · HTTP".into());
        }
        Ok(Data::Mail(data))=>{
            let mut state=mail.borrow_mut();let same=state.identity==data.identity;let draft_files=if same{std::mem::take(&mut state.draft_files)}else{vec![]};*state=MailState{identity:data.identity,folders:data.folders,messages:data.messages,folder:0,total:data.total,attachments:vec![],draft_files};render_draft_files(ui,&state);if !same{let g=ui.global::<MailData>();g.set_sent_revision(g.get_sent_revision().wrapping_add(1));}
            render_mail(ui,&state,true);set_connected(ui,s,true);set_cached(ui,s,false);set_needs_auth(ui,s,false);set_status(ui,s,"Подключена · HTTP".into());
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
enum Completed{Account(Service,Result<Data>,bool,Option<String>),Page(Result<(Vec<backend::Message>,u64,Option<u64>)>,usize,bool),Detail(Result<backend::Detail>,bool),Poll(Result<(Vec<backend::Message>,u64,Option<u64>)>),Download(Result<()>),ReadState(Result<Option<u64>>,String,bool),Send(Result<()>)}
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
        let mut state=s.borrow_mut();state.folder=folder;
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
fn render_detail(ui:&MainWindow,state:&MailStateRef,d:backend::Detail){
    let g=ui.global::<MailData>();
    g.set_reader_body(d.body.into());g.set_reader_address(d.address.into());
    g.set_attachments(model(d.attachments.iter().map(|f|crate::MailAttachment{id:f.id.clone().into(),name:f.name.clone().into(),size_label:if f.size==0{"".into()}else{format!("{} КБ",f.size.div_ceil(1024)).into()}}).collect()));
    state.borrow_mut().attachments=d.attachments;g.set_detail_ready(true);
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
                Ok(())
            });let _=tx.send(Completed::Download(result));
        });
    }
    #[cfg(not(windows))]
    {let _=(file,account,tx);notice(ui,"Сохранение вложений доступно в Windows".into());}
}
fn detail(ui:&MainWindow,state:&MailStateRef,id:&str,tx:&Sender<Completed>){
    if busy(ui,Service::Mail)||!connected(ui,Service::Mail){return;}
    let state_ref=state;let state=state.borrow();
    let Some(msg)=state.messages.iter().find(|m|m.id==id).cloned()else{return;};
    let account=state.identity.clone();drop(state);
    let g=ui.global::<MailData>();g.set_reader_id(id.into());state_ref.borrow_mut().attachments.clear();g.set_attachments(model(vec![]));g.set_detail_ready(false);g.set_can_mark(!msg.item);let cache=store::cached_detail(&account,&msg);let has_cache=cache.is_some();
    if let Some(d)=cache{render_detail(ui,state_ref,d);}
    else{g.set_reader_body(if needs_auth(ui,Service::Mail){"Письмо не сохранено в кэше"}else{"Загрузка письма…"}.into());g.set_reader_address(msg.address.clone().into());}
    if needs_auth(ui,Service::Mail){return;}
    set_busy(ui,Service::Mail,true);
    let tx=tx.clone();
    std::thread::spawn(move||{let _=tx.send(Completed::Detail(backend::message_detail(&account,&msg),has_cache));});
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
    let (weak,mail_ref)=(ui.as_weak(),mail.clone());
    g.on_disconnect(move|i|{if let(Some(ui),Some(s))=(weak.upgrade(),service(i)){
        if busy(&ui,s){return;}
        match backend::disconnect(s){Ok(())=>{
            set_connected(&ui,s,false);set_cached(&ui,s,false);set_needs_auth(&ui,s,true);update_remembered(&ui,s);set_status(&ui,s,"".into());match s{Service::Bars=>crate::bars_live::clear(&ui),Service::Mail=>clear_mail(&ui,&mail_ref)}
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
    ui.global::<MailData>().on_open_folder(move|i|{if let Some(ui)=weak.upgrade(){if i>=0{page(&ui,&m,i as usize,false,&t);}}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_more_messages(move||{if let Some(ui)=weak.upgrade(){let folder=m.borrow().folder;page(&ui,&m,folder,true,&t);}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_open_message(move|id|{if let Some(ui)=weak.upgrade(){detail(&ui,&m,id.as_str(),&t);}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_download(move|id|{if let Some(ui)=weak.upgrade(){download(&ui,&m,id.as_str(),&t);}});
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_set_read(move|id,read|{
        let Some(ui)=weak.upgrade()else{return;};if busy(&ui,Service::Mail)||needs_auth(&ui,Service::Mail)||!connected(&ui,Service::Mail){return;}
        let state=m.borrow();let Some(msg)=state.messages.iter().find(|msg|msg.id==id.as_str()&&!msg.item).cloned()else{return;};let account=state.identity.clone();drop(state);
        set_busy(&ui,Service::Mail,true);let t=t.clone();
        std::thread::spawn(move||{let result=backend::set_read(&account,&msg,read);let _=t.send(Completed::ReadState(result,msg.id,read));});
    });
    let (weak,m,t)=(ui.as_weak(),mail.clone(),tx.clone());
    ui.global::<MailData>().on_send_text(move|to,cc,bcc,subject,body|{
        let Some(ui)=weak.upgrade()else{return;};if busy(&ui,Service::Mail)||needs_auth(&ui,Service::Mail)||!connected(&ui,Service::Mail){return;}
        let state=m.borrow();let account=state.identity.clone();let files=state.draft_files.clone();drop(state);set_busy(&ui,Service::Mail,true);ui.global::<MailData>().set_sending(true);let t=t.clone();
        let (to,cc,bcc,subject,body)=(to.to_string(),cc.to_string(),bcc.to_string(),subject.to_string(),body.to_string());
        std::thread::spawn(move||{let result=load_draft_files(&account,&files).and_then(|files|backend::send_with_files(&account,&to,&cc,&bcc,&subject,&body,files));let _=t.send(Completed::Send(result));});
    });
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_add_files(move||{
        let Some(ui)=weak.upgrade()else{return;};if busy(&ui,Service::Mail){return;}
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
        let Some(ui)=weak.upgrade()else{return;};if busy(&ui,Service::Mail){return;}
        let mut state=m.borrow_mut();if i>=0&&(i as usize)<state.draft_files.len(){state.draft_files.remove(i as usize);render_draft_files(&ui,&state);}
    });
    let (weak,m)=(ui.as_weak(),mail.clone());
    ui.global::<MailData>().on_prepare_reply(move|forward|{
        let Some(ui)=weak.upgrade()else{return false;};if busy(&ui,Service::Mail){return false;}
        let mut state=m.borrow_mut();
        let files=if forward{state.attachments.iter().cloned().map(DraftFile::Forward).collect()}else{vec![]};
        if let Err(e)=check_draft_files(&files){notice(&ui,e);return false;}
        state.draft_files=files;render_draft_files(&ui,&state);true
    });
    let (weak,m,a,poll_tx)=(ui.as_weak(),mail.clone(),auth.clone(),tx.clone());
    let mut last_mail=Instant::now();let mut was_busy=false;let mut backoff=Duration::ZERO;
    let timer=slint::Timer::default();
    timer.start(slint::TimerMode::Repeated,Duration::from_millis(40),move||{
        let Some(ui)=weak.upgrade()else{return;};
        while let Ok(done)=rx.try_recv(){
            if !matches!(&done,Completed::Account(Service::Bars,..)){last_mail=Instant::now();}
            match done{
                Completed::Account(s,result,login,warning)=>{
                    if login{ui.global::<AccountData>().set_auth_stage(0);ui.global::<AccountData>().set_auth_service(0);*a.borrow_mut()=None;}
                    apply_data(&ui,s,result,&m);if let Some(w)=warning{notice(&ui,w);}
                }
                Completed::Page(result,folder,append)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();
                    match result{
                        Ok((rows,total,unread))=>{
                            let mut state=m.borrow_mut();state.folder=folder;if let Some(f)=state.folders.get_mut(folder){f.unread_count=unread;}if !append{state.messages.clear();}
                            let empty=rows.is_empty();
                            for row in rows{if !state.messages.iter().any(|r|r.id==row.id){state.messages.push(row);}}
                            state.total=if empty{state.messages.len() as u64}else{total};render_mail(&ui,&state,!append);set_cached(&ui,Service::Mail,false);
                        }
                        Err(e)=>{let text=readable_error(&e);g.set_status(text.clone().into());set_cached(&ui,Service::Mail,true);if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_status(&ui,Service::Mail,text);}}
                    }
                }
                Completed::Poll(result)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();
                    match result{
                        Ok((rows,total,count))=>{
                            backoff=Duration::ZERO;let mut state=m.borrow_mut();
                            if let Some(inbox)=state.folders.first_mut(){inbox.unread_count=count;}
                            if state.folder==0{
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
                    match result{Ok(())=>{set_cached(&ui,Service::Mail,false);notice(&ui,"Вложение сохранено".into());},Err(e)=>{if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_cached(&ui,Service::Mail,true);}notice(&ui,readable_error(&e));}}
                }
                Completed::ReadState(result,id,read)=>{
                    set_busy(&ui,Service::Mail,false);
                    match result{
                        Ok(count)=>{let mut state=m.borrow_mut();if let Some(msg)=state.messages.iter_mut().find(|msg|msg.id==id){msg.unread=!read;}if let Some(inbox)=state.folders.first_mut(){inbox.unread_count=count;}render_mail(&ui,&state,false);}
                        Err(e)=>notice(&ui,readable_error(&e))
                    }
                }
                Completed::Send(result)=>{
                    set_busy(&ui,Service::Mail,false);ui.global::<MailData>().set_sending(false);
                    match result{Ok(())=>{let mut state=m.borrow_mut();state.draft_files.clear();render_draft_files(&ui,&state);let g=ui.global::<MailData>();g.set_sent_revision(g.get_sent_revision().wrapping_add(1));notice(&ui,"Письмо отправлено".into());},Err(e)=>notice(&ui,readable_error(&e))}
                }
                Completed::Detail(result,has_cache)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();
                    match result{
                        Ok(d)=>{render_detail(&ui,&m,d);set_cached(&ui,Service::Mail,false);set_needs_auth(&ui,Service::Mail,false);}
                        Err(e)=>{let text=readable_error(&e);if !has_cache{g.set_reader_body(text.clone().into());}else{notice(&ui,text.clone());}set_cached(&ui,Service::Mail,true);if expired(&e){set_needs_auth(&ui,Service::Mail,true);set_status(&ui,Service::Mail,text);}}
                    }
                }
            }
        }
        let current_busy=busy(&ui,Service::Mail);
        if was_busy&&!current_busy{last_mail=Instant::now();}
        was_busy=current_busy;
        let interval=Duration::from_secs((ui.global::<DemoSession>().get_mail_interval().clamp(1,15) as u64)*60);
        if !current_busy&&connected(&ui,Service::Mail)&&!needs_auth(&ui,Service::Mail)&&last_mail.elapsed()>=interval.max(backoff){
            last_mail=Instant::now();poll(&ui,&m,&poll_tx);
        }
    });
    if let Some(snapshot)=store::cached_bars(){crate::bars_live::apply(ui,snapshot);set_connected(ui,Service::Bars,true);set_cached(ui,Service::Bars,true);}
    if let Some(data)=store::cached_mailbox(){let mut state=mail.borrow_mut();*state=MailState{identity:data.identity,folders:data.folders,messages:data.messages,folder:0,total:data.total,attachments:vec![],draft_files:vec![]};render_mail(ui,&state,true);set_connected(ui,Service::Mail,true);set_cached(ui,Service::Mail,true);}
    for s in [Service::Bars,Service::Mail]{update_remembered(ui,s);let saved=backend::saved(s);set_needs_auth(ui,s,!saved);if saved||(s==Service::Mail&&connected(ui,s)&&store::credentials(s).is_some()){start_account(ui,s,false,false,&auth,&tx);}else if connected(ui,s){set_status(ui,s,"Кэш · войдите снова".into());}}
    timer
}

#[cfg(test)]
mod poll_tests{
    use super::*;
    fn msg(id:&str)->backend::Message{backend::Message{id:id.into(),sender:String::new(),address:String::new(),subject:String::new(),preview:String::new(),date:String::new(),unread:false,attachment:false,item:false}}
    #[test]fn inbox_poll_preserves_loaded_tail_and_selected_id(){
        let old=vec![msg("a"),msg("b"),msg("c")];let rows=merge_inbox(vec![msg("new"),msg("a"),msg("b")],&old,"c");
        assert_eq!(rows.iter().map(|m|m.id.as_str()).collect::<Vec<_>>(),vec!["new","a","b","c"]);
        let rows=merge_inbox(vec![msg("new")],&old,"b");assert_eq!(rows.iter().map(|m|m.id.as_str()).collect::<Vec<_>>(),vec!["new","b"]);
    }
}
