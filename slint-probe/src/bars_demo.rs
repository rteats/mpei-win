use crate::{AttendanceRow, BarsData, ControlActivity, ControlRow, Discipline, MainWindow, WeeklyRow};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy)]
struct Activity {
    name: &'static str,
    week: i32,
    weight: i32,
    mark: i32, // 0 = not graded by the source
}
struct Subject {
    name: &'static str,
    assessment: &'static str,
    teacher: &'static str,
    score: &'static str,
    final_mark: &'static str,
    activities: Vec<Activity>,
}
fn activity(name: &'static str, week: i32, weight: i32, mark: i32) -> Activity {
    Activity { name, week, weight, mark }
}

fn subjects() -> Vec<Subject> {
    vec![
        Subject { name:"Схемотехника", assessment:"Экзамен", teacher:"Иванов И. И.", score:"4,20", final_mark:"—", activities:vec![
            activity("Лабораторная № 1",3,15,5), activity("Лабораторная № 2",5,25,4),
            activity("Рубежный контроль",8,20,4), activity("Лабораторная № 3",12,20,4),
            activity("Лабораторная № 4",16,20,0),
        ]},
        Subject { name:"Базы данных", assessment:"Экзамен", teacher:"Петрова А. С.", score:"4,60", final_mark:"—", activities:vec![
            activity("Запросы SQL",2,20,5), activity("Нормализация",5,20,5),
            activity("Практическая работа",10,25,4), activity("Расчётное задание",13,20,0),
            activity("Защита проекта",16,15,0),
        ]},
        Subject { name:"Электротехника", assessment:"Экзамен", teacher:"Сидоров В. П.", score:"3,40", final_mark:"—", activities:vec![
            activity("Контрольная № 1",2,20,3), activity("Практика",5,25,4),
            activity("Лабораторная",9,25,3), activity("Контрольная № 2",15,30,0),
        ]},
        Subject { name:"Правоведение", assessment:"Зачёт", teacher:"Орлова О. В.", score:"—", final_mark:"Зачёт", activities:vec![
            activity("Семинар",4,50,5), activity("Тестирование",11,50,4),
        ]},
        Subject { name:"Высшая математика", assessment:"Экзамен", teacher:"Петрова А. С.", score:"4,10", final_mark:"—", activities:vec![
            activity("Контрольная № 1",1,25,4), activity("Контрольная № 2",7,20,3),
            activity("Практическая работа",13,25,5), activity("Коллоквиум",16,30,0),
        ]},
        Subject { name:"Физическая культура", assessment:"Зачёт", teacher:"Орлова О. В.", score:"—", final_mark:"—", activities:vec![
            activity("Нормативы",16,0,0),
        ]},
    ]
}
fn eligible(s: &Subject) -> bool {
    s.assessment == "Экзамен"
        && s.activities.iter().all(|a| a.weight > 0)
        && s.activities.iter().map(|a| a.weight).sum::<i32>() == 100
        && s.activities.iter().any(|a| a.mark == 0)
}
fn weighted_sum(s: &Subject, scenario: &[i32]) -> i32 {
    s.activities.iter().zip(scenario)
        .map(|(a, p)| a.weight * if a.mark > 0 { a.mark } else { *p })
        .sum()
}
// A small exhaustive search, only for the fixed demo fixtures.
// Minimize upgrades from 3, then overshoot. On unreachable targets use all 5s.
fn recommendation(s: &Subject) -> Vec<i32> {
    let mut plan = vec![0; s.activities.len()];
    if !eligible(s) { return plan; }
    let pending: Vec<_> = s.activities.iter().enumerate()
        .filter_map(|(i,a)| (a.mark == 0).then_some(i)).collect();
    let mut best: Option<(i32, i32, Vec<i32>)> = None;
    for mut pattern in 0..3_usize.pow(pending.len() as u32) {
        let mut upgrades = 0;
        for &idx in &pending {
            let g = 3 + (pattern % 3) as i32;
            pattern /= 3;
            plan[idx] = g;
            upgrades += g - 3;
        }
        let score = weighted_sum(s, &plan);
        if score >= 420 && best.as_ref().is_none_or(|(u, v, _)| (upgrades, score) < (*u, *v)) {
            best = Some((upgrades, score, plan.clone()));
        }
    }
    if let Some((_, _, plan)) = best { return plan; }
    for i in pending { plan[i] = 5; }
    plan
}
fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}
fn render_detail(ui: &MainWindow, data: &[Subject], plans: &[Vec<i32>], index: i32) {
    let g = ui.global::<BarsData>();
    if index < 0 || index as usize >= data.len() {
        g.set_selected_index(-1);
        g.set_activities(model(Vec::new()));
        g.set_can_plan(false);
        return;
    }
    let s = &data[index as usize];
    let plan = &plans[index as usize];
    g.set_selected_index(index);
    g.set_graded(s.activities.iter().filter(|a| a.mark > 0).count() as i32);
    g.set_can_plan(eligible(s));
    let score = weighted_sum(s, plan);
    g.set_target_met(eligible(s) && score >= 420);
    g.set_forecast(if eligible(s) { format!("{},{:02}", score / 100, score % 100).into() } else { "—".into() });
    g.set_activities(model(s.activities.iter().zip(plan).map(|(a, p)| ControlActivity {
        name: a.name.into(), week: a.week, weight: a.weight, mark: a.mark,
        planned: if a.mark == 0 && eligible(s) { *p } else { 0 },
        actual_text: "".into(), weight_text: if a.weight>0 {format!("{}%",a.weight).into()}else{"—".into()},
    }).collect()));
}
pub fn init(ui: &MainWindow) {
    let data = Rc::new(subjects());
    let plans = Rc::new(RefCell::new(data.iter().map(recommendation).collect::<Vec<_>>()));
    let g = ui.global::<BarsData>();
    g.set_disciplines(model(data.iter().map(|s| Discipline {
        name: s.name.into(), assessment: s.assessment.into(), teacher: s.teacher.into(),
        marks: model(s.activities.iter().filter_map(|a| (a.mark > 0).then_some(a.mark)).collect()),
        score: s.score.into(), final_mark: s.final_mark.into(),
    }).collect()));
    g.set_weekly(model(data.iter().map(|s| {
        let mut marks = vec![0; 16];
        for a in &s.activities { if (1..=16).contains(&a.week) { marks[(a.week-1) as usize] = a.mark; } }
        WeeklyRow { name: s.name.into(), marks:model(marks.into_iter().map(|m|crate::bars_live::weekly_cell(&if m==0 {String::new()}else{m.to_string()})).collect()) }
    }).collect()));
    let attendance = [(28,2),(24,0),(26,4),(12,1),(24,2),(16,0)];
    g.set_attendance(model(data.iter().zip(attendance).map(|(s,(classes,missed))| AttendanceRow {
        name: s.name.into(), classes:classes.to_string().into(), missed:missed.to_string().into(), excused:"—".into(), percent: format!("{:.0}%", missed as f32 * 100.0 / classes as f32).into(),
        planned: (classes+4).to_string().into(), plan_percent: format!("{:.0}%", missed as f32 * 100.0 / (classes+4) as f32).into(),
    }).collect()));
    let mut controls: Vec<ControlRow> = data.iter().enumerate().flat_map(|(i,s)| s.activities.iter().map(move |a| ControlRow {
        subject_index:i as i32, subject:s.name.into(), activity:a.name.into(), week:a.week, weight:a.weight, mark:a.mark, actual_text:"".into(), weight_text:if a.weight>0{format!("{}%",a.weight).into()}else{"—".into()}
    })).collect();
    controls.sort_by_key(|a| a.week);
    g.set_controls(model(controls));

    let (weak, d, p) = (ui.as_weak(), data.clone(), plans.clone());
    g.on_select(move |i| { if let Some(ui) = weak.upgrade() { render_detail(&ui, &d, &p.borrow(), i); } });
    let (weak, d, p) = (ui.as_weak(), data.clone(), plans.clone());
    g.on_choose_grade(move |activity_index, grade| {
        if let Some(ui) = weak.upgrade() {
            let i = ui.global::<BarsData>().get_selected_index();
            if i < 0 || !(3..=5).contains(&grade) { return; }
            let subject = &d[i as usize];
            if let Some(a) = subject.activities.get(activity_index as usize) {
                if a.mark == 0 && eligible(subject) {
                    let mut state = p.borrow_mut();
                    state[i as usize][activity_index as usize] = grade;
                    render_detail(&ui, &d, &state, i);
                }
            }
        }
    });
    let weak = ui.as_weak();
    g.on_recommend(move || {
        if let Some(ui) = weak.upgrade() {
            let i = ui.global::<BarsData>().get_selected_index();
            if i < 0 { return; }
            let mut state = plans.borrow_mut();
            state[i as usize] = recommendation(&data[i as usize]);
            render_detail(&ui, &data, &state, i);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_demo_requires_a_five() {
        let data = subjects();
        let s = &data[0];
        let plan = recommendation(s);
        assert_eq!(plan, vec![0,0,0,0,5]);
        assert_eq!(weighted_sum(s, &plan), 435);
        assert_eq!(weighted_sum(s, &[0,0,0,0,4]), 415);
    }
    #[test]
    fn incomplete_or_pass_fail_has_no_prediction() {
        let data = subjects();
        assert!(!eligible(&data[3]));
        assert!(!eligible(&data[5]));
        assert!(recommendation(&data[5]).iter().all(|g| *g == 0));
    }
}
