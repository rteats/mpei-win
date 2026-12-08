use crate::{AccountData,DemoSession,MainWindow,MailData};
use mpei_rust_probe::{AuthPrompt,Service,Result,authenticated as backend};
use slint::{ComponentHandle,ModelRc,VecModel};
use std::{
    cell::RefCell,rc::Rc,
    sync::mpsc::{self,Receiver,Sender},
    time::Duration,
};
type Reply = Option<(String,String)>;
type AuthChannel = Rc<RefCell<Option<Sender<Reply>>>>;
#[derive(Default)]
struct MailState {
    identity:String, folders:Vec<backend::Folder>,messages:Vec<backend::Message>,
    folder:usize,total:u64,
}
type MailStateRef=Rc<RefCell<MailState>>;

struct GuiPrompt { weak:slint::Weak<MainWindow>, rx:Receiver<Reply> }
impl GuiPrompt {
    fn request(&self,stage:i32)->Result<(String,String)> {
        self.weak.upgrade_in_event_loop(move |ui|ui.global::<AccountData>().set_auth_stage(stage))
            .map_err(|_|"Sign-in cancelled.")?;
        self.rx.recv_timeout(Duration::from_secs(600)).ok().flatten().ok_or("Sign-in cancelled.".into())
    }
}
impl AuthPrompt for GuiPrompt {
    fn credentials(&mut self,_:Service)->Result<(String,String)> {let (account,password)=self.request(2)?;Ok((account.trim().to_owned(),password))}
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
fn notice(ui:&MainWindow,v:String){ui.global::<DemoSession>().set_notice(v.into());}
fn readable_error(err:&str)->String{if err.contains("cancelled"){"Вход отменён".into()}else if expired(err){"Сессия истекла. Подключитесь снова.".into()}else{format!("Ошибка: {err}")}}
fn expired(err:&str)->bool{
    ["HTTP 401","HTTP 403","HTTP 440","Session expired","Saved cookies expired","Sign-in not accepted","another mailbox","Unexpected authenticated route","identity mismatch","Study route or student identity mismatch"].iter().any(|e|err.contains(e))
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
    g.set_unread(state.messages.iter().filter(|m|m.unread).count() as i32);
    g.set_more((state.messages.len() as u64)<state.total);
    g.set_status(if state.messages.is_empty(){"Нет писем".into()}else{"".into()});
    if reset{
        g.set_reader_body("".into());g.set_reader_address("".into());
        g.set_revision(g.get_revision().wrapping_add(1));
    }
}
fn clear_mail(ui:&MainWindow,state:&MailStateRef){
    *state.borrow_mut()=MailState::default();render_mail(ui,&state.borrow(),true);
}
enum Data{Bars(backend::BarsSnapshot),Mail(backend::Mailbox)}
fn apply_data(ui:&MainWindow,s:Service,result:Result<Data>,mail:&MailStateRef){
    set_busy(ui,s,false);
    match result{
        Ok(Data::Bars(snapshot))=>{
            crate::bars_live::apply(ui,snapshot);set_connected(ui,s,true);set_status(ui,s,"Подключён · HTTP".into());
        }
        Ok(Data::Mail(data))=>{
            let mut state=mail.borrow_mut();*state=MailState{identity:data.identity,folders:data.folders,messages:data.messages,folder:0,total:data.total};
            render_mail(ui,&state,true);set_connected(ui,s,true);set_status(ui,s,"Подключена · HTTP".into());
        }
        Err(error)=>{
            let text=readable_error(&error);
            set_status(ui,s,text.clone());
            if !connected(ui,s)||expired(&error){
                set_connected(ui,s,false);
                match s{Service::Bars=>crate::bars_live::clear(ui),Service::Mail=>clear_mail(ui,mail)}
            }
            notice(ui,text);
        }
    }
}
// Rust callbacks run only on the GUI thread. Background requests return owned
// plain data through a private callback mailbox, never sharing Slint models.
enum Completed{Account(Service,Result<Data>,bool),Page(Result<(Vec<backend::Message>,u64)>,usize,bool),Detail(Result<backend::Detail>)}
fn start_account(ui:&MainWindow,s:Service,login:bool,auth:&AuthChannel,tx:&Sender<Completed>){
    let g=ui.global::<AccountData>();
    if busy(ui,s)||login&&g.get_auth_stage()!=0{return;}
    set_busy(ui,s,true);set_status(ui,s,"Соединение…".into());
    let mut prompt=if login{
        let (sender,receiver)=mpsc::channel();*auth.borrow_mut()=Some(sender);
        g.set_auth_service(if s==Service::Bars{1}else{2});g.set_auth_stage(1);
        Some(GuiPrompt{weak:ui.as_weak(),rx:receiver})
    }else{None};
    let tx=tx.clone();
    std::thread::spawn(move||{
        let prompt=prompt.as_mut().map(|p|p as &mut dyn AuthPrompt);
        let result=match s{Service::Bars=>backend::grades(prompt).map(Data::Bars),Service::Mail=>backend::mailbox(prompt).map(Data::Mail)};
        let _=tx.send(Completed::Account(s,result,login));
    });
}
fn page(ui:&MainWindow,s:&MailStateRef,folder:usize,append:bool,tx:&Sender<Completed>){
    if busy(ui,Service::Mail)||!connected(ui,Service::Mail){return;}
    let state=s.borrow();
    let Some(target)=state.folders.get(folder).cloned()else{return;};
    let account=state.identity.clone();let offset=if append{state.messages.len() as u64}else{0};
    drop(state);set_busy(ui,Service::Mail,true);
    let g=ui.global::<MailData>();g.set_status("Загрузка…".into());g.set_more(false);
    if !append{
        let mut state=s.borrow_mut();state.folder=folder;state.messages.clear();state.total=0;render_mail(ui,&state,true);g.set_status("Загрузка…".into());
    }
    let tx=tx.clone();
    std::thread::spawn(move||{let _=tx.send(Completed::Page(backend::folder_page(&account,&target,offset),folder,append));});
}
fn detail(ui:&MainWindow,state:&MailStateRef,id:&str,tx:&Sender<Completed>){
    if busy(ui,Service::Mail)||!connected(ui,Service::Mail){return;}
    let state=state.borrow();
    let Some(msg)=state.messages.iter().find(|m|m.id==id).cloned()else{return;};
    let account=state.identity.clone();drop(state);
    set_busy(ui,Service::Mail,true);
    let g=ui.global::<MailData>();g.set_reader_body("Загрузка письма…".into());g.set_reader_address(msg.address.clone().into());
    let tx=tx.clone();
    std::thread::spawn(move||{let _=tx.send(Completed::Detail(backend::message_detail(&account,&msg)));});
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
    g.on_connect(move|i|{if let(Some(ui),Some(s))=(weak.upgrade(),service(i)){start_account(&ui,s,true,&auth_ref,&tx2);}});
    let (weak,auth_ref,tx2,mail_ref)=(ui.as_weak(),auth.clone(),tx.clone(),mail.clone());
    g.on_refresh(move|i|{if let(Some(ui),Some(s))=(weak.upgrade(),service(i)){
        if s==Service::Mail&&connected(&ui,s){let folder=mail_ref.borrow().folder;page(&ui,&mail_ref,folder,false,&tx2);}
        else{start_account(&ui,s,false,&auth_ref,&tx2);}
    }});
    let (weak,mail_ref)=(ui.as_weak(),mail.clone());
    g.on_disconnect(move|i|{if let(Some(ui),Some(s))=(weak.upgrade(),service(i)){
        if busy(&ui,s){return;}
        match backend::disconnect(s){Ok(())=>{
            set_connected(&ui,s,false);set_status(&ui,s,"".into());match s{Service::Bars=>crate::bars_live::clear(&ui),Service::Mail=>clear_mail(&ui,&mail_ref)}
        },Err(e)=>notice(&ui,readable_error(&e))}
    }});
    let (weak,auth_ref)=(ui.as_weak(),auth.clone());
    g.on_submit(move|a,b|{
        let Some(ui)=weak.upgrade()else{return;};let g=ui.global::<AccountData>();
        if g.get_auth_stage()<=1{return;}
        if let Some(sender)=auth_ref.borrow().as_ref(){
            g.set_auth_stage(1);let _=sender.send(Some((a.to_string(),b.to_string())));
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
    let (weak,m,a)=(ui.as_weak(),mail.clone(),auth.clone());
    let timer=slint::Timer::default();
    timer.start(slint::TimerMode::Repeated,Duration::from_millis(40),move||{
        let Some(ui)=weak.upgrade()else{return;};
        while let Ok(done)=rx.try_recv(){
            match done{
                Completed::Account(s,result,login)=>{
                    if login{ui.global::<AccountData>().set_auth_stage(0);ui.global::<AccountData>().set_auth_service(0);*a.borrow_mut()=None;}
                    apply_data(&ui,s,result,&m);
                }
                Completed::Page(result,folder,append)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();
                    match result{
                        Ok((rows,total))=>{
                            let mut state=m.borrow_mut();state.folder=folder;if !append{state.messages.clear();}
                            let empty=rows.is_empty();
                            for row in rows{if !state.messages.iter().any(|r|r.id==row.id){state.messages.push(row);}}
                            state.total=if empty{state.messages.len() as u64}else{total};render_mail(&ui,&state,!append);
                        }
                        Err(e)=>{let text=readable_error(&e);g.set_status(text.clone().into());if expired(&e){set_connected(&ui,Service::Mail,false);set_status(&ui,Service::Mail,text);clear_mail(&ui,&m);}}
                    }
                }
                Completed::Detail(result)=>{
                    set_busy(&ui,Service::Mail,false);let g=ui.global::<MailData>();
                    match result{
                        Ok(d)=>{g.set_reader_body(d.body.into());g.set_reader_address(d.address.into());}
                        Err(e)=>{let text=readable_error(&e);g.set_reader_body(text.clone().into());if expired(&e){set_connected(&ui,Service::Mail,false);set_status(&ui,Service::Mail,text);clear_mail(&ui,&m);}}
                    }
                }
            }
        }
    });
    for s in [Service::Bars,Service::Mail]{if backend::saved(s){start_account(ui,s,false,&auth,&tx);}}
    timer
}
