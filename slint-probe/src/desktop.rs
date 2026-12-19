//! Windows notification area and inbox-arrival detection. No message contents
//! or authentication information are sent to the shell.
use crate::{DemoSession,MainWindow,Preferences};
use mpei_rust_probe::authenticated::Message;
use slint::ComponentHandle;
use std::collections::HashSet;

#[derive(Default)]
pub struct InboxArrival {
    account:String,
    initialized:bool,
    watermark:Option<i64>,
    at_watermark:HashSet<String>,
}
fn delivery_time(raw:&str)->Option<i64>{
    if let Ok(date)=chrono::DateTime::parse_from_rfc3339(raw){return Some(date.timestamp_millis());}
    let inner=raw.strip_prefix("/Date(")?.strip_suffix(")/")?;
    let end=inner.char_indices().skip(1).find(|(_,c)|matches!(c,'+'|'-')).map(|(i,_)|i).unwrap_or(inner.len());
    inner[..end].parse().ok()
}
impl InboxArrival {
    fn observe(&mut self,account:&str,rows:&[Message])->usize {
        if self.account!=account{*self=Self{account:account.to_owned(),..Default::default()};}
        let mut count=0;let mut unique=HashSet::new();
        let mut high=self.watermark;let mut at=self.at_watermark.clone();
        let mut valid=false;
        for row in rows{
            if row.id.is_empty(){continue;}
            let Some(time)=delivery_time(&row.date)else{continue;};
            valid=true;
            if self.initialized&&row.unread&&unique.insert(&row.id)&&
                (self.watermark.is_none_or(|t|time>t)||(self.watermark==Some(time)&&!self.at_watermark.contains(&row.id))){
                count+=1;
            }
            if high.is_none_or(|t|time>t){high=Some(time);at.clear();}
            if high==Some(time){at.insert(row.id.clone());}
        }
        // Keep the watermark even when a message is moved or a poll is empty.
        // An initial response with unusable dates is not a trusted baseline.
        if valid||rows.is_empty(){self.initialized=true;self.watermark=high;self.at_watermark=at;}
        count
    }
}
pub fn inbox_observed(ui:&MainWindow,state:&mut InboxArrival,account:&str,rows:&[Message]){
    let count=state.observe(account,rows);
    if count>0&&ui.global::<DemoSession>().get_mail_notifications()&&ui.global::<Preferences>().get_desktop_available(){
        ui.global::<Preferences>().invoke_notify_mail(count.min(i32::MAX as usize) as i32);
    }
}

#[cfg(windows)]
mod native {
    use crate::{AccountData,DemoSession,MainWindow,MailData,Preferences};
    use slint::ComponentHandle;
    use std::{cell::{Cell,RefCell},ptr::null_mut,sync::mpsc::{self,Sender,Receiver},time::Duration};
    use windows_sys::Win32::{
        Foundation::{HWND,LPARAM,LRESULT,WPARAM,POINT},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*,WindowsAndMessaging::*},
    };
    const CALLBACK:u32=WM_APP+10;
    enum Command{Notify(i32,bool),Stop}
    #[derive(Clone,Copy)]
    enum Event{Open,Mail,Bars,Exit}
    thread_local! {
        static EVENTS:RefCell<Option<Sender<Event>>>=const{RefCell::new(None)};
        static TASKBAR:Cell<u32>=const{Cell::new(0)};
        static ADDED:Cell<bool>=const{Cell::new(false)};
        static BALLOON_BARS:Cell<bool>=const{Cell::new(false)};
    }
    fn wide(s:&str)->Vec<u16>{s.encode_utf16().chain(Some(0)).collect()}
    fn put(dst:&mut [u16],s:&str){
        for (i,c) in s.encode_utf16().take(dst.len().saturating_sub(1)).enumerate(){dst[i]=c;}
    }
    fn icon_data(hwnd:HWND)->NOTIFYICONDATAW{
        let mut n:NOTIFYICONDATAW=unsafe{std::mem::zeroed()};
        n.cbSize=std::mem::size_of::<NOTIFYICONDATAW>() as u32;n.hWnd=hwnd;n.uID=1;n
    }
    fn load_app_icon()->HICON{
        unsafe{
            let instance=GetModuleHandleW(std::ptr::null());
            let w=GetSystemMetrics(SM_CXSMICON);
            let h=GetSystemMetrics(SM_CYSMICON);
            let icon=LoadImageW(instance,1usize as *const u16,IMAGE_ICON,w,h,LR_SHARED|LR_DEFAULTCOLOR);
            if !icon.is_null(){icon}else{LoadIconW(null_mut(),IDI_APPLICATION)}
        }
    }
    fn add_icon(hwnd:HWND)->bool{
        let mut n=icon_data(hwnd);
        n.uFlags=NIF_MESSAGE|NIF_ICON|NIF_TIP;
        n.uCallbackMessage=CALLBACK;
        n.hIcon=load_app_icon();
        put(&mut n.szTip,"MPEI Lite");
        let ok=unsafe{Shell_NotifyIconW(NIM_ADD,&n)}!=0;
        ADDED.with(|v|v.set(ok));ok
    }
    fn emit(event:Event){EVENTS.with(|v|{if let Some(tx)=v.borrow().as_ref(){let _=tx.send(event);}});}
    fn show_menu(hwnd:HWND){
        unsafe{
            let menu=CreatePopupMenu();if menu.is_null(){return;}
            for (id,label) in [(1,"Открыть MPEI Lite"),(2,"Почта"),(4,"БАРС")]{
                AppendMenuW(menu,MF_STRING,id,wide(label).as_ptr());
            }
            AppendMenuW(menu,MF_SEPARATOR,0,std::ptr::null());
            AppendMenuW(menu,MF_STRING,3,wide("Выход").as_ptr());
            let mut point=POINT{x:0,y:0};
            if GetCursorPos(&mut point)!=0{
                SetForegroundWindow(hwnd);
                let choice=TrackPopupMenu(menu,TPM_RETURNCMD|TPM_RIGHTBUTTON,point.x,point.y,0,hwnd,std::ptr::null());
                match choice{1=>emit(Event::Open),2=>emit(Event::Mail),4=>emit(Event::Bars),3=>emit(Event::Exit),_=>{}}
                PostMessageW(hwnd,WM_NULL,0,0);
            }
            DestroyMenu(menu);
        }
    }
    unsafe extern "system" fn wnd_proc(hwnd:HWND,msg:u32,w:WPARAM,l:LPARAM)->LRESULT{
        if msg==CALLBACK{
            match l as u32{
                WM_LBUTTONUP|WM_LBUTTONDBLCLK=>emit(Event::Open),
                WM_RBUTTONUP|WM_CONTEXTMENU=>show_menu(hwnd),
                NIN_BALLOONUSERCLICK=>emit(if BALLOON_BARS.with(Cell::get){Event::Bars}else{Event::Mail}),
                _=>{}
            }
            return 0;
        }
        if TASKBAR.with(|v|v.get()!=0&&v.get()==msg){
            ADDED.with(|v|v.set(false));add_icon(hwnd);return 0;
        }
        unsafe{DefWindowProcW(hwnd,msg,w,l)}
    }
    fn balloon(hwnd:HWND,count:i32,bars:bool){
        BALLOON_BARS.with(|v|v.set(bars));
        let mut n=icon_data(hwnd);
        n.uFlags=NIF_INFO;
        n.dwInfoFlags=NIIF_INFO|NIIF_RESPECT_QUIET_TIME;
        put(&mut n.szInfoTitle,"MPEI Lite");
        let text=if count==0{"Проверка уведомлений".to_owned()}else if bars{format!("БАРС · новые или изменённые оценки: {count}")}else{format!("Новые письма: {count}")};
        put(&mut n.szInfo,&text);
        if unsafe{Shell_NotifyIconW(NIM_MODIFY,&n)}==0{mpei_rust_probe::log("[desktop] Windows notification was not accepted");}
    }
    fn worker(commands:Receiver<Command>,events:Sender<Event>,ready:Sender<bool>){
        EVENTS.with(|v|*v.borrow_mut()=Some(events));
        let class=wide("MpeiLiteNotificationArea");
        unsafe{
            let instance=GetModuleHandleW(std::ptr::null());
            let mut wc:WNDCLASSW=std::mem::zeroed();
            wc.lpfnWndProc=Some(wnd_proc);wc.hInstance=instance;wc.lpszClassName=class.as_ptr();
            if RegisterClassW(&wc)==0{let _=ready.send(false);return;}
            let hwnd=CreateWindowExW(0,class.as_ptr(),class.as_ptr(),0,0,0,0,0,null_mut(),null_mut(),instance,std::ptr::null());
            if hwnd.is_null(){let _=ready.send(false);return;}
            TASKBAR.with(|v|v.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr())));
            if !add_icon(hwnd)||SetTimer(hwnd,1,100,None)==0{
                Shell_NotifyIconW(NIM_DELETE,&icon_data(hwnd));DestroyWindow(hwnd);let _=ready.send(false);return;
            }
            if ready.send(true).is_err(){Shell_NotifyIconW(NIM_DELETE,&icon_data(hwnd));DestroyWindow(hwnd);return;}
            let mut msg:MSG=std::mem::zeroed();
            let mut retry_ticks=0u32;
            'looping: loop{
                if GetMessageW(&mut msg,null_mut(),0,0)<=0{break;}
                TranslateMessage(&msg);DispatchMessageW(&msg);
                if msg.message==WM_TIMER&&!ADDED.with(|v|v.get()){
                    retry_ticks+=1;if retry_ticks>=50{retry_ticks=0;add_icon(hwnd);}
                }
                loop{
                    match commands.try_recv(){
                        Ok(Command::Notify(count,bars))=>{if ADDED.with(|v|v.get()){balloon(hwnd,count,bars);}},
                        Ok(Command::Stop)|Err(mpsc::TryRecvError::Disconnected)=>break 'looping,
                        Err(mpsc::TryRecvError::Empty)=>break,
                    }
                }
            }
            KillTimer(hwnd,1);
            Shell_NotifyIconW(NIM_DELETE,&icon_data(hwnd));DestroyWindow(hwnd);
        }
    }

    pub struct Desktop {
        commands:Sender<Command>,
        _timer:slint::Timer,
        worker:Option<std::thread::JoinHandle<()>>,
    }
    impl Drop for Desktop{
        fn drop(&mut self){
            let _=self.commands.send(Command::Stop);
            // Give the worker a bounded chance to remove the icon. Never hang
            // application shutdown on an open native menu.
            let start=std::time::Instant::now();
            while self.worker.as_ref().is_some_and(|t|!t.is_finished())&&start.elapsed()<Duration::from_millis(300){std::thread::sleep(Duration::from_millis(10));}
            if self.worker.as_ref().is_some_and(|t|t.is_finished()){if let Some(t)=self.worker.take(){let _=t.join();}}
        }
    }
    fn show(ui:&MainWindow,page:Option<i32>){
        if let Some(page)=page{ui.global::<Preferences>().set_page(page);}
        let _=ui.show();ui.window().set_minimized(false);
        // Best-effort foreground activation, subject to Windows focus rules.
    }
    pub fn init(ui:&MainWindow)->Option<Desktop>{
        let (commands,rx)=mpsc::channel();let (events,event_rx)=mpsc::channel();let (ready,ready_rx)=mpsc::channel();
        let worker=std::thread::Builder::new().name("mpei-notification-area".into()).spawn(move||worker(rx,events,ready)).ok()?;
        if ready_rx.recv_timeout(Duration::from_secs(3))!=Ok(true){
            let _=commands.send(Command::Stop);mpei_rust_probe::log("[desktop] notification area unavailable");return None;
        }
        ui.global::<Preferences>().set_desktop_available(true);
        let sender=commands.clone();
        ui.global::<Preferences>().on_notify_mail(move|count|{let _=sender.send(Command::Notify(count,false));});
        let sender=commands.clone();
        ui.global::<Preferences>().on_notify_bars(move|count|{let _=sender.send(Command::Notify(count,true));});
        let weak=ui.as_weak();
        let timer=slint::Timer::default();
        timer.start(slint::TimerMode::Repeated,Duration::from_millis(100),move||{
            let Some(ui)=weak.upgrade()else{return;};
            loop{
                match event_rx.try_recv(){
                    Ok(Event::Open)=>show(&ui,None),
                    Ok(Event::Mail)=>show(&ui,Some(2)),
                    Ok(Event::Bars)=>show(&ui,Some(1)),
                    Ok(Event::Exit)=>{
                        if ui.global::<MailData>().get_sending()||ui.global::<AccountData>().get_auth_stage()>0{
                            show(&ui,None);ui.global::<DemoSession>().set_notice("Сначала завершите вход или отправку письма.".into());
                        }else{ui.global::<MailData>().invoke_persist_draft();let _=slint::quit_event_loop();}
                    }
                    Err(mpsc::TryRecvError::Empty)=>break,
                    Err(mpsc::TryRecvError::Disconnected)=>{
                        if ui.global::<Preferences>().get_desktop_available(){
                            ui.global::<Preferences>().set_desktop_available(false);show(&ui,None);
                        }
                        break;
                    }
                }
            }
        });
        Some(Desktop{commands,_timer:timer,worker:Some(worker)})
    }
}
#[cfg(windows)]
pub use native::init;
#[cfg(not(windows))]
pub struct Desktop;
#[cfg(not(windows))]
pub fn init(_: &MainWindow)->Option<Desktop>{None}

#[cfg(test)]
mod tests{
    use super::*;
    fn row(id:&str,date:&str,unread:bool)->Message{
        Message{id:id.into(),date:date.into(),unread,sender:String::new(),address:String::new(),subject:String::new(),preview:String::new(),attachment:false,item:false}
    }
    #[test]fn arrivals_do_not_notify_old_inbox_or_repeat(){
        let mut s=InboxArrival::default();
        let a=row("a","2026-12-08T10:00:00+03:00",true);
        let b=row("b","2026-12-08T10:01:00+03:00",true);
        assert_eq!(s.observe("one",&[a.clone()]),0);
        assert_eq!(s.observe("one",&[b.clone(),a.clone()]),1);
        assert_eq!(s.observe("one",&[b.clone(),a.clone()]),0);
        assert_eq!(s.observe("one",&[]),0);
        assert_eq!(s.observe("one",&[a.clone()]),0);
        assert_eq!(s.observe("other",&[b.clone()]),0);
        assert_eq!(s.observe("other",&[row("c","2026-12-08T10:02:00+03:00",false)]),0);
        assert_eq!(s.observe("other",&[row("c","2026-12-08T10:02:00+03:00",true)]),0);
    }
    #[test]fn new_delivery_in_existing_thread_and_tied_timestamps(){
        let mut s=InboxArrival::default();
        assert_eq!(s.observe("one",&[row("a","/Date(1000+0300)/",true)]),0);
        assert_eq!(s.observe("one",&[row("a","/Date(2000+0300)/",true)]),1);
        assert_eq!(s.observe("one",&[row("b","/Date(2000+0300)/",true)]),1);
        assert_eq!(s.observe("one",&[row("a","/Date(2000+0300)/",true),row("b","/Date(2000+0300)/",true)]),0);
    }
    #[test]fn invalid_dates_do_not_create_false_baseline(){
        let mut s=InboxArrival::default();
        assert_eq!(s.observe("one",&[row("a","unknown",true)]),0);
        assert_eq!(s.observe("one",&[row("b","/Date(1000)/",true)]),0);
        assert_eq!(s.observe("one",&[row("c","/Date(2000)/",true)]),1);
    }
}
