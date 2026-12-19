use crate::{Lesson, MainWindow, ScheduleCell, ScheduleData, ScheduleRow, Slot, WEEKDAYS, WeekDay};
use chrono::{Days, Local, NaiveDate};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}},
    time::Duration,
};

const API: &str = "https://ts.mpei.ru/api/";
const KIND: [&str; 3] = ["group", "lecturer", "auditorium"];
const SLOTS: [(&str, &str); 6] = [
    ("09:20","10:55"), ("11:10","12:45"), ("13:45","15:20"),
    ("15:35","17:10"), ("17:20","18:55"), ("19:05","20:40"),
];
type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
struct Target {
    id: i64,
    label: String,
    #[serde(rename = "type")]
    kind: String,
}
impl Target {
    fn key(&self) -> String { format!("{}:{}", self.kind, self.id) }
    fn valid(&self) -> bool { self.id > 0 && !self.label.trim().is_empty() && KIND.contains(&self.kind.as_str()) }
    fn category(&self) -> i32 { KIND.iter().position(|k| *k == self.kind).unwrap_or(0) as i32 + 1 }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Class {
    date: String,
    begin_lesson: String,
    end_lesson: String,
    discipline: String,
    auditorium: Option<String>,
    kind_of_work: Option<String>,
    lecturer: Option<String>,
    group: Option<String>,
    stream: Option<String>,
    sub_group: Option<String>,
}
#[derive(Default, Deserialize, Serialize)]
struct Preferences {
    selected: Option<Target>,
    favorites: Vec<Target>,
    #[serde(default)]
    known: Vec<Target>,
}
#[derive(Default)]
struct State {
    prefs: Preferences,
    results: Vec<Target>,
    cache: HashMap<(String, NaiveDate), Vec<Class>>,
    updated: HashMap<(String, NaiveDate), i64>,
}
fn update_schedule_label(ui: &MainWindow, state: &State, target_key: Option<&str>, date: Option<NaiveDate>) {
    let text = target_key
        .zip(date)
        .and_then(|(k, d)| state.updated.get(&(k.to_owned(), d)).copied())
        .map(|ts| crate::format_relative_time(ts, chrono::Utc::now().timestamp()))
        .unwrap_or_default();
    let g = ui.global::<ScheduleData>();
    crate::set_text_if_changed(g.get_updated(), &text, |v| g.set_updated(v));
}
struct Controller {
    state: Mutex<State>,
    search_generation: AtomicU64,
    week_generation: AtomicU64,
    client: Client,
    preferences_path: Option<PathBuf>,
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> { ModelRc::new(VecModel::from(rows)) }
fn client() -> Result<Client> {
    Client::builder().https_only(true).http1_only()
        .redirect(reqwest::redirect::Policy::none()).retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(8)).timeout(Duration::from_secs(20))
        .user_agent("MPEI-Lite-Win/0.1").build().map_err(|_| "Не удалось создать HTTP-клиент".into())
}
fn fetch<T: serde::de::DeserializeOwned>(c: &Client, url: &str, params: &[(&str, &str)]) -> Result<T> {
    let mut url = reqwest::Url::parse(url).map_err(|_| "Некорректный адрес расписания")?;
    url.query_pairs_mut().extend_pairs(params.iter().copied());
    let resp = c.get(url).header("Accept", "application/json").send()
        .map_err(|_| "Нет связи с расписанием МЭИ".to_owned())?;
    if !resp.status().is_success() { return Err(format!("Сервер расписания: HTTP {}", resp.status().as_u16())); }
    let mut raw = Vec::new();
    resp.take(4_000_001).read_to_end(&mut raw).map_err(|_| "Ошибка чтения ответа".to_owned())?;
    if raw.len() > 4_000_000 { return Err("Ответ расписания слишком большой".into()); }
    serde_json::from_slice(&raw).map_err(|_| "Неизвестный формат ответа расписания".into())
}
fn search(c: &Client, query: &str, filter: i32) -> Result<Vec<Target>> {
    let kinds: Vec<_> = KIND.iter().enumerate().filter(|(i, _)| filter == 0 || filter == *i as i32 + 1).map(|(_, k)| *k).collect();
    // At most three independent public read requests, in parallel.
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = kinds.iter().map(|kind| scope.spawn(move || {
            fetch::<Vec<Target>>(c, &format!("{API}search"), &[("term", query), ("type", kind)]).map(|mut items|{
                for t in &mut items {t.kind=t.kind.to_lowercase();if !KIND.contains(&t.kind.as_str()){t.kind=(*kind).into();}}
                items
            })
        })).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("Ошибка поиска".into()))).collect::<Vec<_>>()
    });
    let mut all = Vec::new();
    let mut success = false;
    let mut error = String::new();
    for response in results {
        match response { Ok(items) => { success = true; all.extend(items.into_iter().filter(Target::valid)); }, Err(e) => error = e }
    }
    if !success { return Err(error); }
    all.sort_by_key(|t| (t.category(), t.label.to_lowercase(), t.id));
    all.dedup_by_key(|t| t.key());
    all.truncate(100);
    Ok(all)
}
fn load_week(c: &Client, t: &Target, monday: NaiveDate) -> Result<Vec<Class>> {
    let from = monday.format("%Y.%m.%d").to_string();
    let to = (monday + Days::new(6)).format("%Y.%m.%d").to_string();
    fetch(c, &format!("{API}schedule/{}/{}", t.kind, t.id), &[("start", &from), ("finish", &to), ("lng", "1")])
}
fn preferences_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).map(|p| p.join("MPEI Lite").join("schedule.json"))
}
fn read_prefs(path: &Option<PathBuf>) -> Preferences {
    let mut p: Preferences = path.as_ref().and_then(|p| std::fs::read(p).ok())
        .filter(|data| data.len() < 1_000_000).and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
    p.favorites.retain(Target::valid);p.known.retain(Target::valid);p.known.truncate(1000);
    if p.selected.as_ref().is_some_and(|t| !t.valid()) { p.selected = None; }
    p
}
fn save_prefs(path: &Option<PathBuf>, prefs: &Preferences) -> Result<()> {
    let Some(path) = path else { return Ok(()); };
    let data = serde_json::to_vec(prefs).map_err(|_| "Не удалось сохранить избранное")?;
    std::fs::create_dir_all(path.parent().ok_or("Нет папки настроек")?).map_err(|_| "Не удалось сохранить избранное")?;
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, data).and_then(|_| std::fs::rename(temp, path)).map_err(|_| "Не удалось сохранить избранное".into())
}
#[derive(Serialize,Deserialize)]
struct StoredWeek {target:String,date:String,classes:Vec<Class>}
fn weeks_path(path:&Option<PathBuf>)->Option<PathBuf>{path.as_ref().map(|p|p.with_file_name("schedule-weeks.json"))}
fn read_weeks(path:&Option<PathBuf>)->HashMap<(String,NaiveDate),Vec<Class>>{
    let Some(p)=weeks_path(path)else{return HashMap::new();};
    if !std::fs::metadata(&p).is_ok_and(|m|m.len()<16_000_000){return HashMap::new();}
    let rows:Vec<StoredWeek>=std::fs::read(p).ok().and_then(|b|serde_json::from_slice(&b).ok()).unwrap_or_default();
    rows.into_iter().take(64).filter_map(|r|Some(((r.target,NaiveDate::parse_from_str(&r.date,"%Y-%m-%d").ok()?),r.classes))).collect()
}
fn save_weeks(path:&Option<PathBuf>,cache:&HashMap<(String,NaiveDate),Vec<Class>>){
    let Some(p)=weeks_path(path)else{return;};
    let rows:Vec<_>=cache.iter().map(|((target,date),classes)|StoredWeek{target:target.clone(),date:date.to_string(),classes:classes.clone()}).collect();
    if let Ok(data)=serde_json::to_vec(&rows){if data.len()<16_000_000{
        let tmp=p.with_extension("tmp");if let Some(dir)=p.parent(){if std::fs::create_dir_all(dir).is_ok(){let _=std::fs::write(&tmp,data).and_then(|_|std::fs::rename(tmp,p));}}
    }}
}
fn render_targets(ui: &MainWindow, state: &State) {
    ui.global::<ScheduleData>().set_targets(model(state.results.iter().map(|t| crate::Target {
        name: t.label.clone().into(), category:t.category(),
        glyph: ["group","user","pin"][(t.category()-1) as usize].into(),
        key:t.key().into(), favorite:state.prefs.favorites.iter().any(|f| f.key()==t.key())
    }).collect()));
}
fn glyph(kind: &str) -> &'static str {
    let lower = kind.to_lowercase();
    if lower.contains("лаб") { "lab" } else if lower.contains("практ") || lower.contains("семинар") { "practice" } else { "lecture" }
}
fn time(s: &str) -> Option<String> {
    let t = chrono::NaiveTime::parse_from_str(s.trim(), "%H:%M:%S").or_else(|_| chrono::NaiveTime::parse_from_str(s.trim(), "%H:%M")).ok()?;
    Some(t.format("%H:%M").to_string())
}
fn matrix(classes: &[Class], monday: NaiveDate) -> (Vec<ScheduleRow>, i32, usize, usize) {
    let mut by_slot: BTreeMap<(String,String), Vec<Vec<Lesson>>> = BTreeMap::new();
    for (start,end) in SLOTS { by_slot.insert((start.into(),end.into()), vec![vec![]; 7]); }
    let mut days = 6;
    let mut count = 0;
    for class in classes {
        let Ok(date) = NaiveDate::parse_from_str(&class.date, "%Y.%m.%d") else { continue; };
        let day = (date-monday).num_days();
        if !(0..7).contains(&day) { continue; }
        let (Some(start),Some(end)) = (time(&class.begin_lesson),time(&class.end_lesson)) else { continue; };
        if class.discipline.trim().is_empty() || start >= end { continue; }
        let kind = class.kind_of_work.as_deref().unwrap_or("");
        let groups = [&class.stream,&class.group,&class.sub_group].into_iter().filter_map(|s| s.as_deref()).filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(", ");
        let teacher = class.lecturer.as_deref().unwrap_or("");
        let teacher = if groups.is_empty() { teacher.to_owned() } else if teacher.is_empty() { groups } else { format!("{teacher} · {groups}") };
        let lesson = Lesson {
            subject:class.discipline.trim().into(), kind:kind.into(), room:class.auditorium.as_deref().unwrap_or("").into(),
            teacher:teacher.into(), glyph:glyph(kind).into(), accent:slint::Color::default(),
        };
        let day_lessons = &mut by_slot.entry((start,end)).or_insert_with(|| vec![vec![];7])[day as usize];
        if !day_lessons.contains(&lesson) { day_lessons.push(lesson); count += 1; }
        if day==6 { days=7; }
    }
    let mut offset = 0;
    let rows = by_slot.into_iter().map(|((start,end), cells)| {
        let units = 1; // one compact row; every lesson remains in the cell model
        let row = ScheduleRow { slot:Slot { start_time:start.into(),end_time:end.into() }, offset, units,
            cells:model(cells.into_iter().take(days).map(|lessons| ScheduleCell {lessons:model(lessons)}).collect()) };
        offset += units; row
    }).collect();
    (rows, offset, days, count)
}
fn render_week(ui: &MainWindow, monday: NaiveDate, classes: &[Class]) -> usize {
    let (rows, units, days, count) = matrix(classes,monday);
    let today = Local::now().date_naive();
    ui.set_week_days(model((0..days).map(|i| {
        let date = monday + Days::new(i as u64);
        WeekDay { label:format!("{} {}", if i==6 {"Вс"} else {WEEKDAYS[i]},date.format("%d.%m")).into(),today: date == today }
    }).collect()));
    let g = ui.global::<ScheduleData>();
    g.set_rows(model(rows)); g.set_total_units(units);
    count
}
fn monday(ui: &MainWindow) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(ui.get_week_year(), ui.get_week_month() as u32, ui.get_week_day() as u32)
}
fn request_week(ui: &MainWindow, c: &Arc<Controller>) {
    let Some(date) = monday(ui) else { return; };
    let token = c.week_generation.fetch_add(1, Ordering::SeqCst)+1;
    let g = ui.global::<ScheduleData>();
    let (target, cached, updated_ts) = {
        let state = c.state.lock().unwrap();
        let target = state.prefs.selected.clone();
        let key = target.as_ref().map(|t| (t.key(), date));
        let cached = key.as_ref().and_then(|k| state.cache.get(k)).cloned();
        let updated_ts = key.as_ref().and_then(|k| state.updated.get(k)).copied();
        (target, cached, updated_ts)
    };
    let Some(target) = target else {
        g.set_loading(false);
        g.set_updated("".into());
        render_week(ui,date,&[]); g.set_status("Выберите группу, преподавателя или аудиторию".into()); return;
    };
    g.set_selected_name(target.label.clone().into());
    g.set_loading(true);
    let label = updated_ts
        .map(|ts| crate::format_relative_time(ts, chrono::Utc::now().timestamp()))
        .unwrap_or_default();
    crate::set_text_if_changed(g.get_updated(), &label, |v| g.set_updated(v));
    render_week(ui,date,cached.as_deref().unwrap_or(&[]));
    g.set_status(if cached.is_some() { "" } else { "Загрузка расписания…" }.into());
    let weak = ui.as_weak();
    let c = c.clone();
    std::thread::spawn(move || {
        let response = load_week(&c.client,&target,date);
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if c.week_generation.load(Ordering::SeqCst)!=token { return; }
            let g = ui.global::<ScheduleData>();
            g.set_loading(false);
            match response {
                Ok(classes) => {
                    let count = render_week(&ui,date,&classes);
                    let mut state = c.state.lock().unwrap();
                    if state.cache.len()>=64 && !state.cache.contains_key(&(target.key(),date)) {
                        if let Some(key)=state.cache.keys().min_by_key(|(_,date)|*date).cloned(){state.cache.remove(&key);state.updated.remove(&key);}
                    }
                    let key = (target.key(),date);
                    state.cache.insert(key.clone(),classes);
                    state.updated.insert(key,chrono::Utc::now().timestamp());
                    save_weeks(&c.preferences_path,&state.cache);
                    update_schedule_label(&ui,&state,Some(&target.key()),Some(date));
                    g.set_status(if count==0 { "На этой неделе нет занятий".into() } else { "".into() });
                }
                Err(error) => {
                    if cached.is_some() { g.set_status("".into()); ui.global::<crate::DemoSession>().set_notice(format!("{error}. Показано сохранённое расписание.").into()); }
                    else { g.set_status(error.into()); }
                }
            }
        });
    });
}

pub fn init(ui: &MainWindow) -> Result<slint::Timer> {
    let path=preferences_path();
    let c=Arc::new(Controller {
        state:Mutex::new(State{prefs:read_prefs(&path),cache:read_weeks(&path),..State::default()}),
        search_generation:AtomicU64::new(0), week_generation:AtomicU64::new(0),client:client()?,preferences_path:path,
    });
    let g=ui.global::<ScheduleData>(); g.set_live(true);
    let (weak, controller)=(ui.as_weak(),c.clone());
    g.on_load(move || { if let Some(ui)=weak.upgrade() { request_week(&ui,&controller); } });
    let (weak, controller)=(ui.as_weak(),c.clone());
    g.on_search(move |query,filter,mode| {
        let Some(ui)=weak.upgrade() else { return; };
        let query=query.trim().to_owned();
        let token=controller.search_generation.fetch_add(1,Ordering::SeqCst)+1;
        let g=ui.global::<ScheduleData>();
        if query.is_empty() {
            let mut s=controller.state.lock().unwrap();
            s.results=if mode==2 {s.prefs.favorites.clone()} else {vec![]};
            let empty=s.results.is_empty();
            render_targets(&ui,&s);g.set_searching(false);
            g.set_search_status(if empty {if mode==2 {"Нет избранного · введите запрос"} else {"Введите название"}} else {""}.into());
            return;
        }
        g.set_searching(true);g.set_search_status("Поиск…".into());g.set_targets(model(vec![]));
        let (weak,c)=(ui.as_weak(),controller.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            if c.search_generation.load(Ordering::SeqCst)!=token { return; }
            let result=search(&c.client,&query,filter);
            let _=weak.upgrade_in_event_loop(move |ui| {
                if c.search_generation.load(Ordering::SeqCst)!=token { return; }
                let g=ui.global::<ScheduleData>();g.set_searching(false);
                let mut s=c.state.lock().unwrap();
                match result {
                    Ok(items)=>{
                        for t in &items{if !s.prefs.known.iter().any(|k|k.key()==t.key()){s.prefs.known.push(t.clone());}}
                        let excess=s.prefs.known.len().saturating_sub(1000);s.prefs.known.drain(..excess);
                        let _=save_prefs(&c.preferences_path,&s.prefs);
                        s.results=items;g.set_search_status(if s.results.is_empty() {"Нет совпадений"} else {""}.into());
                    }
                    Err(e)=>{let needle=query.to_lowercase();s.results=s.prefs.known.iter().chain(s.prefs.favorites.iter()).filter(|t|(filter==0||filter==t.category())&&t.label.to_lowercase().contains(&needle)).cloned().collect();s.results.sort_by_key(Target::key);s.results.dedup_by_key(|t|t.key());s.results.truncate(100);g.set_search_status(if s.results.is_empty(){e.into()}else{"Кэш поиска".into()});}
                }
                render_targets(&ui,&s);
            });
        });
    });
    let (weak,controller)=(ui.as_weak(),c.clone());
    g.on_select(move |key| {
        let Some(ui)=weak.upgrade() else {return;};
        let mut s=controller.state.lock().unwrap();
        let Some(target)=s.results.iter().find(|t| t.key()==key.as_str()).cloned() else {return;};
        s.prefs.selected=Some(target);
        if let Err(e)=save_prefs(&controller.preferences_path,&s.prefs) {ui.global::<crate::DemoSession>().set_notice(e.into());}
        drop(s);request_week(&ui,&controller);
    });
    let (weak,controller)=(ui.as_weak(),c.clone());
    g.on_favorite(move |key| {
        let Some(ui)=weak.upgrade() else {return;};
        let mut s=controller.state.lock().unwrap();
        let Some(target)=s.results.iter().find(|t|t.key()==key.as_str()).cloned() else{return;};
        if let Some(index)=s.prefs.favorites.iter().position(|t|t.key()==key.as_str()) {s.prefs.favorites.remove(index);}
        else{s.prefs.favorites.push(target);}
        if let Err(e)=save_prefs(&controller.preferences_path,&s.prefs){ui.global::<crate::DemoSession>().set_notice(e.into());}
        render_targets(&ui,&s);
    });
    request_week(ui,&c);
    let timer = slint::Timer::default();
    let (weak, controller) = (ui.as_weak(), c);
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
        let Some(ui) = weak.upgrade() else { return; };
        let date = monday(&ui);
        let state = controller.state.lock().unwrap();
        let key = state.prefs.selected.as_ref().map(Target::key);
        update_schedule_label(&ui, &state, key.as_deref(), date);
    });
    Ok(timer)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn overlapping_lessons_and_sunday_are_not_dropped() {
        let monday=NaiveDate::from_ymd_opt(2026,12,7).unwrap();
        let data:Vec<Class>=serde_json::from_str(r#"[{"date":"2026.12.07","beginLesson":"09:20","endLesson":"10:55","discipline":"A"},{"date":"2026.12.07","beginLesson":"09:20:00","endLesson":"10:55:00","discipline":"B"},{"date":"2026.12.13","beginLesson":"17:20","endLesson":"18:55","discipline":"C"}]"#).unwrap();
        let (rows,units,days,count)=matrix(&data,monday);
        assert_eq!((units,days,count),(6,7,3));assert_eq!(rows[0].units,1);assert_eq!(rows[1].offset,1);
        use slint::Model;
        assert_eq!(rows[0].cells.row_data(0).unwrap().lessons.row_count(),2);
    }
}
