#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use chrono::{Datelike, Days, Local, NaiveDate};
use slint::{ComponentHandle, ModelRc, VecModel};

slint::include_modules!();
mod bars_demo;
mod calendar_demo;
mod schedule_live;
mod bars_live;
mod accounts_live;
mod preferences;
mod desktop;

const WEEKDAYS: [&str; 6] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб"];

pub fn format_relative_time(updated_ts: i64, now_ts: i64) -> String {
    let elapsed = (now_ts - updated_ts).max(0);
    if elapsed < 60 {
        "только что".into()
    } else if elapsed < 3600 {
        format!("{} мин назад", elapsed / 60)
    } else if elapsed < 86_400 {
        format!("{} ч назад", elapsed / 3600)
    } else if elapsed < 172_800 {
        "вчера".into()
    } else if elapsed < 604_800 {
        format!("{} дн назад", elapsed / 86_400)
    } else if let Some(dt) = chrono::DateTime::from_timestamp(updated_ts, 0) {
        dt.with_timezone(&Local).format("%d.%m").to_string()
    } else {
        format!("{} дн назад", elapsed / 86_400)
    }
}

pub fn set_text_if_changed(
    current: slint::SharedString,
    next: &str,
    apply: impl FnOnce(slint::SharedString),
) {
    if current.as_str() != next {
        apply(next.into());
    }
}

fn set_week(ui: &MainWindow, date: NaiveDate) {
    let monday = date
        .checked_sub_days(Days::new(u64::from(date.weekday().num_days_from_monday())))
        .unwrap_or(date);
    let today = Local::now().date_naive();
    let saturday = monday.checked_add_days(Days::new(5)).unwrap_or(monday);
    let days = WEEKDAYS
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let day = monday.checked_add_days(Days::new(index as u64)).unwrap_or(monday);
            WeekDay {
                label: format!("{} {}", name, day.format("%d.%m")).into(),
                today: day == today,
            }
        })
        .collect::<Vec<_>>();

    ui.set_week_days(ModelRc::new(VecModel::from(days)));
    let months = ["янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"];
    let week_label = if monday.month() == saturday.month() {
        format!("{}–{} {}", monday.day(), saturday.day(), months[monday.month0() as usize])
    } else {
        format!("{} {} – {} {}", monday.day(), months[monday.month0() as usize], saturday.day(), months[saturday.month0() as usize])
    };
    ui.set_week_label(week_label.into());
    ui.set_today_number(today.day() as i32);
    ui.set_week_year(monday.year());
    ui.set_week_month(monday.month() as i32);
    ui.set_week_day(monday.day() as i32);
    ui.set_alternate_week(monday.iso_week().week() % 2 == 0);
    if ui.global::<ScheduleData>().get_live() { ui.global::<ScheduleData>().invoke_load(); }
}

#[cfg(windows)]
fn system_dark()->bool{
    use windows_sys::Win32::System::Registry::{RegGetValueW,HKEY_CURRENT_USER,RRF_RT_REG_DWORD};
    let key="Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0".encode_utf16().collect::<Vec<_>>();
    let name="AppsUseLightTheme\0".encode_utf16().collect::<Vec<_>>();
    let mut light=1u32;let mut len=4u32;
    let status=unsafe{RegGetValueW(HKEY_CURRENT_USER,key.as_ptr(),name.as_ptr(),RRF_RT_REG_DWORD,std::ptr::null_mut(),(&mut light as *mut u32).cast(),&mut len)};
    status==0&&light==0
}
#[cfg(not(windows))]
fn system_dark()->bool{false}
fn main() -> Result<(), slint::PlatformError> {
    let ui = MainWindow::new()?;
    let logs_weak = ui.as_weak();
    ui.global::<AccountData>().on_refresh_logs(move || {
        if let Some(ui) = logs_weak.upgrade() {
            let g = ui.global::<AccountData>();
            let text = mpei_rust_probe::logs();
            set_text_if_changed(g.get_logs(), &text, |v| g.set_logs(v));
        }
    });
    ui.global::<Theme>().set_system_dark(system_dark());
    let _theme_timer=slint::Timer::default();
    let theme_weak=ui.as_weak();
    _theme_timer.start(slint::TimerMode::Repeated,std::time::Duration::from_secs(1),move||{
        if let Some(ui)=theme_weak.upgrade(){let theme=ui.global::<Theme>();let dark=system_dark();if theme.get_system_dark()!=dark{theme.set_system_dark(dark);}}
    });
    let demo = std::env::args().any(|a| a == "--demo") || cfg!(feature="live-preview");
    let _desktop=if demo{None}else{desktop::init(&ui)};
    let _preferences=if demo{None}else{Some(preferences::init(&ui))};
    if demo { bars_demo::init(&ui); }
    calendar_demo::init(&ui);
    set_week(&ui, Local::now().date_naive());
    let _account_timer = if demo { None } else { Some(accounts_live::init(&ui)) };
    let _schedule_timer = if !demo {
        match schedule_live::init(&ui) {
            Ok(timer) => Some(timer),
            Err(e) => {
                ui.global::<ScheduleData>().set_live(true);
                ui.global::<ScheduleData>().set_status(e.into());
                None
            }
        }
    } else {
        None
    };

    let weak = ui.as_weak();
    ui.on_shift_week(move |direction| {
        if let Some(ui) = weak.upgrade() {
            if let Some(monday) = NaiveDate::from_ymd_opt(
                ui.get_week_year(), ui.get_week_month() as u32, ui.get_week_day() as u32,
            ) {
                let next = if direction < 0 {
                    monday.checked_sub_days(Days::new(7))
                } else {
                    monday.checked_add_days(Days::new(7))
                };
                if let Some(next) = next {
                    set_week(&ui, next);
                }
            }
        }
    });
    let weak = ui.as_weak();
    ui.on_jump_today(move || {
        if let Some(ui) = weak.upgrade() {
            set_week(&ui, Local::now().date_naive());
        }
    });
    let weak = ui.as_weak();
    ui.on_choose_date(move |year, month, day| {
        if let (Some(ui), Some(date)) = (
            weak.upgrade(),
            NaiveDate::from_ymd_opt(year, month as u32, day as u32),
        ) {
            set_week(&ui, date);
        }
    });

    let result=if _desktop.is_some(){ui.show()?;slint::run_event_loop_until_quit()}else{ui.run()};
    if !demo {ui.global::<MailData>().invoke_persist_draft();preferences::save_now(&ui);}
    result
}

#[cfg(test)]
mod tests {
    use super::format_relative_time;

    #[test]
    fn relative_time_formats_expected_ranges() {
        let now = 1_800_000_000i64;
        assert_eq!(format_relative_time(now + 10, now), "только что");
        assert_eq!(format_relative_time(now, now), "только что");
        assert_eq!(format_relative_time(now - 59, now), "только что");
        assert_eq!(format_relative_time(now - 60, now), "1 мин назад");
        assert_eq!(format_relative_time(now - 4 * 60, now), "4 мин назад");
        assert_eq!(format_relative_time(now - 3599, now), "59 мин назад");
        assert_eq!(format_relative_time(now - 3600, now), "1 ч назад");
        assert_eq!(format_relative_time(now - 23 * 3600, now), "23 ч назад");
        assert_eq!(format_relative_time(now - 24 * 3600, now), "вчера");
        assert_eq!(format_relative_time(now - 47 * 3600, now), "вчера");
        assert_eq!(format_relative_time(now - 3 * 86_400, now), "3 дн назад");
        let older = format_relative_time(now - 10 * 86_400, now);
        assert_eq!(older.len(), 5);
        assert_eq!(older.as_bytes()[2], b'.');
    }
}
