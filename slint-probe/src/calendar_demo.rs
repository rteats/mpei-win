use crate::{CalendarData, CalendarDay, MainWindow, set_week};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use slint::{ComponentHandle, ModelRc, VecModel};

const MONTHS: [&str; 12] = [
    "Январь", "Февраль", "Март", "Апрель", "Май", "Июнь",
    "Июль", "Август", "Сентябрь", "Октябрь", "Ноябрь", "Декабрь",
];

fn month_start(year: i32, month: u32) -> Option<NaiveDate> {
    if !(1900..=2100).contains(&year) {
        return None;
    }
    NaiveDate::from_ymd_opt(year, month, 1)
}

fn month_grid(first: NaiveDate, selected: NaiveDate, today: NaiveDate) -> Vec<CalendarDay> {
    let start = first - Days::new(u64::from(first.weekday().num_days_from_monday()));
    (0..42).map(|i| {
        let d = start + Days::new(i);
        CalendarDay {
            year: d.year(),
            month: d.month() as i32,
            day: d.day() as i32,
            in_month: d.month() == first.month(),
            today: d == today,
            selected: d == selected,
        }
    }).collect()
}

fn refresh(ui: &MainWindow, first: NaiveDate) {
    let selected = NaiveDate::from_ymd_opt(
        ui.get_week_year(), ui.get_week_month() as u32, ui.get_week_day() as u32,
    ).unwrap_or(first);
    let g = ui.global::<CalendarData>();
    g.set_year(first.year());
    g.set_month(first.month() as i32);
    g.set_month_label(format!("{} {}", MONTHS[first.month0() as usize], first.year()).into());
    g.set_days(ModelRc::new(VecModel::from(month_grid(first, selected, Local::now().date_naive()))));
}

pub fn init(ui: &MainWindow) {
    let g = ui.global::<CalendarData>();
    let weak = ui.as_weak();
    g.on_open(move |year, month, _day| {
        if let (Some(ui), Some(first)) = (weak.upgrade(), month_start(year, month as u32)) {
            refresh(&ui, first);
        }
    });
    let weak = ui.as_weak();
    g.on_shift(move |direction| {
        if let Some(ui) = weak.upgrade() {
            let g = ui.global::<CalendarData>();
            if let Some(first) = month_start(g.get_year(), g.get_month() as u32) {
                let next = if direction < 0 {
                    first.checked_sub_months(Months::new(1))
                } else {
                    first.checked_add_months(Months::new(1))
                };
                if let Some(next) = next.filter(|d| (1900..=2100).contains(&d.year())) {
                    refresh(&ui, next);
                }
            }
        }
    });
    let weak = ui.as_weak();
    g.on_choose_text(move |value| {
        let Ok(date) = NaiveDate::parse_from_str(value.trim(), "%d.%m.%Y") else { return false; };
        if !(1900..=2100).contains(&date.year()) { return false; }
        if let Some(ui) = weak.upgrade() {
            set_week(&ui, date);
            true
        } else {
            false
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leap_year_and_monday_first() {
        let first = month_start(2024, 2).unwrap();
        let today = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        let grid = month_grid(first, first, today);
        assert_eq!(grid.len(), 42);
        assert_eq!((grid[0].month, grid[0].day), (1,29));
        assert_eq!(grid.iter().filter(|d| d.in_month).count(), 29);
        assert!(grid.iter().any(|d| d.day == 29 && d.today && d.in_month));
        assert_eq!(grid.iter().filter(|d| d.selected).count(), 1);
    }
    #[test]
    fn crosses_year_boundary() {
        let first = month_start(2027, 1).unwrap();
        let grid = month_grid(first, first, first);
        assert_eq!((grid[0].year,grid[0].month,grid[0].day),(2026,12,28));
        assert_eq!(grid.iter().filter(|d| d.in_month).count(),31);
        assert!(month_start(2027, 13).is_none());
    }
}
