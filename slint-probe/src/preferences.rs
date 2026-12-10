//! Local non-sensitive settings. Demo mode never reads or writes this file.
use crate::{DemoSession,MainWindow,Preferences,Theme};
use serde::{Deserialize,Serialize};
use slint::ComponentHandle;
use std::{cell::RefCell,path::{Path,PathBuf},rc::Rc,time::Duration};

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
struct Settings {
    theme:i32,mail_interval:i32,mail_notifications:bool,bars_notifications:bool,bars_interval:i32,close_to_tray:bool,page:i32,
    mail_folder_width:f32,mail_folders_collapsed:bool,mail_list_width:f32,bars_list_share:f32,bars_grade_width:f32,
    window_width:f32,window_height:f32,
}
impl Default for Settings {
    fn default()->Self{Self{theme:0,mail_interval:2,mail_notifications:true,bars_notifications:true,bars_interval:15,close_to_tray:false,page:0,mail_folder_width:142.,mail_folders_collapsed:false,mail_list_width:260.,bars_list_share:0.47,bars_grade_width:0.,window_width:930.,window_height:490.}}
}
fn bounded(value:f32,default:f32,min:f32,max:f32)->f32{
    if value.is_finite(){value.clamp(min,max)}else{default}
}
impl Settings {
    fn sanitize(mut self)->Self{
        let d=Self::default();
        self.theme=if (0..=2).contains(&self.theme){self.theme}else{d.theme};
        self.page=if (0..=3).contains(&self.page){self.page}else{d.page};
        self.mail_interval=if [1,2,5,15].contains(&self.mail_interval){self.mail_interval}else{d.mail_interval};
        self.bars_interval=if [0,5,15,30,60].contains(&self.bars_interval){self.bars_interval}else{d.bars_interval};
        self.mail_folder_width=bounded(self.mail_folder_width,d.mail_folder_width,110.,600.);
        self.mail_list_width=bounded(self.mail_list_width,d.mail_list_width,195.,1200.);
        self.bars_list_share=bounded(self.bars_list_share,d.bars_list_share,0.2,0.8);
        self.bars_grade_width=if self.bars_grade_width==0.{0.}else{bounded(self.bars_grade_width,d.bars_grade_width,72.,1200.)};
        self.window_width=bounded(self.window_width,d.window_width,430.,2400.);
        self.window_height=bounded(self.window_height,d.window_height,350.,1600.);
        self
    }
}
fn path()->Option<PathBuf>{Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("MPEI Lite").join("preferences.json"))}
fn read(path:&Path)->Settings{
    if std::fs::metadata(path).ok().is_some_and(|m|m.len()<=16*1024){
        if let Ok(bytes)=std::fs::read(path){if let Ok(s)=serde_json::from_slice::<Settings>(&bytes){return s.sanitize();}}
    }
    Settings::default()
}
fn write(path:&Path,s:&Settings)->std::io::Result<()>{
    if let Some(dir)=path.parent(){std::fs::create_dir_all(dir)?;}
    let tmp=path.with_extension("tmp");
    let bytes=serde_json::to_vec_pretty(s).map_err(std::io::Error::other)?;
    std::fs::write(&tmp,bytes)?;std::fs::rename(tmp,path)
}
fn apply(ui:&MainWindow,s:&Settings){
    ui.global::<Theme>().invoke_set_mode(s.theme);
    let g=ui.global::<DemoSession>();g.set_mail_interval(s.mail_interval);g.set_mail_notifications(s.mail_notifications);g.set_bars_notifications(s.bars_notifications);g.set_bars_interval(s.bars_interval);
    let p=ui.global::<Preferences>();
    p.set_close_to_tray(s.close_to_tray);p.set_page(s.page);p.set_mail_folder_width(s.mail_folder_width);p.set_mail_folders_collapsed(s.mail_folders_collapsed);p.set_mail_list_width(s.mail_list_width);
    p.set_bars_list_share(s.bars_list_share);p.set_bars_grade_width(s.bars_grade_width);
    ui.window().set_size(slint::LogicalSize::new(s.window_width,s.window_height));
}
fn capture(ui:&MainWindow,old:&Settings)->Settings{
    let g=ui.global::<DemoSession>();let p=ui.global::<Preferences>();let win=ui.window();
    let mut next=Settings{theme:ui.global::<Theme>().get_mode(),mail_interval:g.get_mail_interval(),mail_notifications:g.get_mail_notifications(),bars_notifications:g.get_bars_notifications(),bars_interval:g.get_bars_interval(),close_to_tray:p.get_close_to_tray(),page:p.get_page(),mail_folder_width:p.get_mail_folder_width(),mail_folders_collapsed:p.get_mail_folders_collapsed(),mail_list_width:p.get_mail_list_width(),bars_list_share:p.get_bars_list_share(),bars_grade_width:p.get_bars_grade_width(),window_width:old.window_width,window_height:old.window_height};
    if !win.is_maximized()&&!win.is_fullscreen(){
        let size=slint::LogicalSize::from_physical(win.size(),win.scale_factor());
        if size.width>=430.&&size.height>=350.{next.window_width=size.width.round();next.window_height=size.height.round();}
    }
    next.sanitize()
}
fn flush(ui:&MainWindow,path:&Path,last:&mut Settings){
    let next=capture(ui,last);
    if next!=*last{
        match write(path,&next){
            Ok(())=>*last=next,
            Err(_)=>ui.global::<DemoSession>().set_notice("Не удалось сохранить настройки".into()),
        }
    }
}
pub fn save_now(ui:&MainWindow){if let Some(path)=path(){let mut last=read(&path);flush(ui,&path,&mut last);}}
pub fn init(ui:&MainWindow)->slint::Timer{
    let timer=slint::Timer::default();
    let Some(path)=path()else{ui.window().on_close_requested({let weak=ui.as_weak();move||{if let Some(ui)=weak.upgrade(){return close_request(&ui);}slint::CloseRequestResponse::HideWindow}});return timer;};
    let initial=read(&path);apply(ui,&initial);
    let last=Rc::new(RefCell::new(initial));
    let (weak,last_tick,tick_path)=(ui.as_weak(),last.clone(),path.clone());
    timer.start(slint::TimerMode::Repeated,Duration::from_secs(2),move||{
        if let Some(ui)=weak.upgrade(){flush(&ui,&tick_path,&mut last_tick.borrow_mut());}
    });
    let weak=ui.as_weak();
    ui.window().on_close_requested(move||{
        if let Some(ui)=weak.upgrade(){flush(&ui,&path,&mut last.borrow_mut());return close_request(&ui);}
        slint::CloseRequestResponse::HideWindow
    });
    timer
}
fn close_request(ui:&MainWindow)->slint::CloseRequestResponse{
    let p=ui.global::<Preferences>();
    if ui.global::<crate::MailData>().get_sending()||ui.global::<crate::AccountData>().get_auth_stage()>0{
        ui.global::<DemoSession>().set_notice("Сначала завершите вход или отправку письма.".into());
        return slint::CloseRequestResponse::KeepWindowShown;
    }
    ui.global::<crate::MailData>().invoke_persist_draft();
    if p.get_desktop_available()&&p.get_close_to_tray(){return slint::CloseRequestResponse::HideWindow;}
    let _=slint::quit_event_loop();
    slint::CloseRequestResponse::HideWindow
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn corrupt_or_old_preferences_are_bounded(){
        let s:Settings=serde_json::from_str(r#"{"theme":99,"mail_interval":0,"page":-2,"mail_folder_width":1,"bars_list_share":9,"window_width":10}"#).unwrap();
        let s=s.sanitize();assert_eq!(s.theme,0);assert_eq!(s.mail_interval,2);assert_eq!(s.page,0);
        assert_eq!(s.mail_folder_width,110.);assert_eq!(s.bars_list_share,0.8);assert_eq!(s.window_width,430.);
        assert_eq!(s.window_height,490.);assert_eq!(s.bars_grade_width,0.);
        assert_eq!(serde_json::from_slice::<Settings>(&serde_json::to_vec(&s).unwrap()).unwrap(),s);
    }
}
