use crate::{AttendanceRow,BarsData,ControlActivity,ControlRow,Discipline,MainWindow,WeeklyRow,WeeklyCell,GradeToken};
use mpei_rust_probe::authenticated::BarsSnapshot;
use slint::{ComponentHandle,ModelRc,VecModel};
use std::{cell::RefCell,rc::Rc};

#[derive(Clone)]
struct Activity { name:String, week:i32, weight:i32, weight_text:String, actual:String, mark:i32 }
#[derive(Clone)]
struct Subject {name:String, assessment:String, teacher:String, score:String, final_mark:String, activities:Vec<Activity>}
fn model<T:Clone+'static>(v:Vec<T>)->ModelRc<T>{ModelRc::new(VecModel::from(v))}
fn value(s:&str)->String{if s.trim().is_empty(){"—".into()}else{s.trim().into()}}
fn grade(s:&str)->i32{
    // BARS displays marks followed by a date; don't interpret dates, decimals or pass/fail text as grades.
    let first=s.split_whitespace().next().unwrap_or("").trim_matches(|c|c=='('||c==')');
    first.parse::<i32>().ok().filter(|v|(2..=5).contains(v)).unwrap_or(0)
}
fn weight(s:&str)->i32 {
    let v=s.trim().trim_end_matches('%').trim().replace(',',".").parse::<f64>().ok();
    // Android allows fractions of 1 or percentages. Require whole percents for this local planner.
    let Some(mut v)=v else{return 0;};
    if !s.contains('%') && v<=1.0 {v*=100.0;}
    if v>0.0&&v<=100.0&&(v-v.round()).abs()<1e-6{v.round() as i32}else{0}
}
fn week_number(s:&str)->i32 {
    let v=s.trim().to_lowercase();
    let v=v.strip_prefix("неделя ").unwrap_or(&v).trim_end_matches(" нед.").trim_end_matches(" неделя").trim();
    let v=if let Some((number,range))=v.split_once(" ("){
        let Some((start,end))=range.strip_suffix(')').and_then(|r|r.split_once('-')) else{return 0;};
        if chrono::NaiveDate::parse_from_str(start,"%d.%m.%y").is_err()||chrono::NaiveDate::parse_from_str(end,"%d.%m.%y").is_err(){return 0;}
        number
    }else{v};
    v.parse::<i32>().ok().filter(|n|(1..=53).contains(n)).unwrap_or(0)
}
pub(crate) fn weekly_cell(s:&str)->WeeklyCell {
    let tokens=s.split_whitespace().filter(|v|!matches!(*v,"∅"|"—"|"-")).map(|v|{
        let level=match v.replace(',',".").parse::<f64>() {
            Ok(n) if (0.0..=5.0).contains(&n) => if n>=4.0{3}else if n>=3.0{2}else{1},
            _=>0,
        };
        GradeToken{text:v.into(),level,units:(v.chars().count() as i32 * 7 + 7).clamp(18,76)}
    }).collect();
    WeeklyCell{tokens:model(tokens)}
}
fn assessment(name:&str)->bool{
    let l=name.to_lowercase();["экзамен","зачет","зачёт","аттестаци","дифференц"].iter().any(|w|l.contains(w))
}
fn subject(title:&str,rows:&[Vec<String>])->Subject{
    let p:Vec<_>=title.split(',').map(str::trim).filter(|s|!s.is_empty()).collect();
    let (name,teacher,assessment)=if let Some(i)=p.iter().rposition(|v|assessment(v)).filter(|&i|i>=2){
        (p[..i-1].join(", "),p[i-1].to_owned(),p[i].to_owned())
    }else if p.len()>=4{(p[..p.len()-3].join(", "),p[p.len()-3].to_owned(),p[p.len()-2].to_owned())}
    else{(p.first().unwrap_or(&title).to_string(),p.get(1).unwrap_or(&"").to_string(),p.get(2).unwrap_or(&"").to_string())};
    let mut s=Subject{name,teacher,assessment,score:"—".into(),final_mark:"—".into(),activities:vec![]};
    for r in rows{
        if r.is_empty(){continue;}
        let lower=r[0].to_lowercase();
        if lower.starts_with("балл текущего"){s.score=value(r.get(1).map(String::as_str).unwrap_or(""));continue;}
        if lower.starts_with("итоговая"){s.final_mark=value(r.get(1).map(String::as_str).unwrap_or(""));continue;}
        if lower.starts_with("контрольная неделя")||lower.starts_with("промежуточная")||r.len()!=4||lower=="название"||lower.contains("наименование контрольн")||r[1].to_lowercase().contains("вес"){continue;}
        let actual=r[3].trim().to_owned();
        let actual=if matches!(actual.as_str(),"—"|"-"|"∅"){String::new()}else{actual};
        s.activities.push(Activity{name:r[0].trim_end_matches("(критерии)").trim().into(),week:week_number(&r[2]),weight:weight(&r[1]),weight_text:value(&r[1]),mark:grade(&actual),actual});
    }
    s
}
// Compare authoritative marks only, never weekly KM placeholders or planner values.
// Ambiguous duplicate labels and newly discovered rows establish a baseline.
#[derive(Default)]
pub struct GradeArrival{
    scope:Option<(String,String)>,
    marks:std::collections::BTreeMap<(String,String),i32>,
}
impl GradeArrival{
    pub fn observe(&mut self,snapshot:&BarsSnapshot)->usize{
        if snapshot.identity.trim().is_empty()||snapshot.semester.trim().is_empty()||snapshot.disciplines.is_empty(){return 0;}
        let scope=(snapshot.identity.clone(),snapshot.semester.trim().to_owned());
        let same=self.scope.as_ref()==Some(&scope);
        if !same{self.marks.clear();self.scope=Some(scope);}
        let mut next=std::collections::BTreeMap::new();
        let mut duplicates=std::collections::BTreeSet::new();
        for (title,rows) in &snapshot.disciplines{
            let s=subject(title,rows);
            for (name,mark) in s.activities.iter().map(|a|(format!("km:{}",a.name),a.mark)).chain(std::iter::once(("final".to_owned(),grade(&s.final_mark)))){
                let key=(title.clone(),name);
                if next.insert(key.clone(),mark).is_some(){duplicates.insert(key);}
            }
        }
        let mut count=0;
        for key in duplicates{next.remove(&key);self.marks.remove(&key);}
        for (key,mark) in next{
            // A missing/ambiguous row is not a grade removal. Only compare rows
            // seen in both snapshots; a removed mark can later be entered again.
            if same&&mark>0&&self.marks.get(&key).is_some_and(|old|*old!=mark){count+=1;}
            self.marks.insert(key,mark);
        }
        count
    }
}
pub fn observe_grades(ui:&MainWindow,tracker:&mut GradeArrival,snapshot:&BarsSnapshot){
    let n=tracker.observe(snapshot);
    if n>0&&ui.global::<crate::DemoSession>().get_bars_notifications()&&ui.global::<crate::Preferences>().get_desktop_available(){
        ui.global::<crate::Preferences>().invoke_notify_bars(n.min(i32::MAX as usize) as i32);
    }
}
fn eligible(s:&Subject)->bool{
    s.assessment.to_lowercase().contains("экзамен")&&s.activities.iter().all(|a|a.weight>0&&(a.actual.is_empty()||a.mark>0))&&
        s.activities.iter().map(|a|a.weight).sum::<i32>()==100&&s.activities.iter().any(|a|a.actual.is_empty())
}
fn weighted_sum(s:&Subject,plan:&[i32])->i32{s.activities.iter().zip(plan).map(|(a,p)|a.weight*if a.actual.is_empty(){*p}else{a.mark}).sum()}
fn recommend(s:&Subject)->Vec<i32>{
    let mut p=vec![0;s.activities.len()];if !eligible(s){return p;}
    let mut pending:Vec<_>=s.activities.iter().enumerate().filter_map(|(i,a)|a.actual.is_empty().then_some(i)).collect();
    pending.sort_by_key(|i|std::cmp::Reverse(s.activities[*i].weight));
    for &i in &pending{p[i]=3;}
    for i in pending{while p[i]<5&&weighted_sum(s,&p)<420{p[i]+=1;}}
    p
}
fn detail(ui:&MainWindow,subjects:&[Subject],plans:&[Vec<i32>],idx:i32){
    let g=ui.global::<BarsData>();if idx<0||idx as usize>=subjects.len(){g.set_selected_index(-1);g.set_activities(model(vec![]));g.set_can_plan(false);return;}
    let s=&subjects[idx as usize];let p=&plans[idx as usize];let ok=eligible(s);
    g.set_selected_index(idx);g.set_detail_has_weeks(s.activities.iter().any(|a|a.week>0));g.set_graded(s.activities.iter().filter(|a|!a.actual.is_empty()).count() as i32);g.set_can_plan(ok);
    let sum=weighted_sum(s,p);g.set_forecast(if ok{format!("{},{:02}",sum/100,sum%100).into()}else{"—".into()});g.set_target_met(ok&&sum>=420);
    g.set_activities(model(s.activities.iter().zip(p).map(|(a,p)|ControlActivity{name:a.name.clone().into(),week:a.week,weight:a.weight,mark:a.mark,planned:if ok&&a.actual.is_empty(){*p}else{0},actual_text:a.actual.clone().into(),weight_text:a.weight_text.clone().into()}).collect()));
}
fn weekly(data:&[Vec<String>],subjects:&[Subject])->(Vec<String>,Vec<WeeklyRow>){
    let Some(header)=data.first() else{return(vec![],vec![]);};
    let mut columns=vec![];
    let mut skip=1;
    // The real two-line table uses a first heading with colspan and
    // a second row of week numbers; summary columns follow the weeks.
    if let Some(row)=data.get(1).filter(|r|!r.is_empty()&&r.iter().all(|v|v.trim().parse::<u32>().is_ok())){
        columns.extend(row.iter().cloned());
        let Some(i)=header.iter().position(|v|v.to_lowercase().contains("недел")) else{return(vec![],vec![]);};
        columns.extend(header.iter().skip(i+1).cloned());skip=2;
    }else if header.len()>1 {columns.extend(header.iter().skip(1).cloned());}
    let rows=data.iter().skip(skip).filter(|r|r.len()==columns.len()+1&&!r[0].is_empty()).map(|r|WeeklyRow{
        name:r[0].clone().into(),marks:model(r.iter().skip(1).zip(&columns).map(|(v,col)|{
            if let Ok(week)=col.trim().parse::<i32>(){
                let matches=subjects.iter().filter(|s|r[0]==s.name||r[0].strip_prefix(s.name.as_str()).is_some_and(|tail|tail.starts_with(" ("))).collect::<Vec<_>>();
                return weekly_activity_cell(v,week,if matches.len()==1{Some(matches[0])}else{None});
            }
            weekly_cell(v)
        }).collect())
    }).collect();
    (columns,rows)
}
// Verify weekly values against the detailed activity table instead of guessing
// from the numeric range (pending activity numbers can also be 2, 3, 4 or 5).
fn weekly_activity_cell(raw:&str,week:i32,subject:Option<&Subject>)->WeeklyCell{
    use slint::Model;
    let fallback=weekly_cell(raw);
    let neutral=||WeeklyCell{tokens:model(fallback.tokens.iter().map(|mut t|{t.level=0;t}).collect())};
    let Some(s)=subject else{return neutral();};
    let expected=s.activities.iter().enumerate().filter(|(_,a)|a.week==week).map(|(i,a)|{
        if a.actual.is_empty(){(format!("{}",i+1),true)}else{(a.actual.split_whitespace().next().unwrap_or("").to_owned(),false)}
    }).collect::<Vec<_>>();
    let mut actual=fallback.tokens.iter().map(|t|t.text.to_string()).collect::<Vec<_>>();
    let mut check=expected.iter().map(|(v,_)|v.clone()).collect::<Vec<_>>();
    actual.sort();check.sort();
    if actual!=check{return neutral();}
    let mut tokens=Vec::new();
    for (v,pending) in expected{
        for mut token in weekly_cell(&v).tokens.iter(){if pending{token.level=0;}tokens.push(token);}
    }
    WeeklyCell{tokens:model(tokens)}
}
fn attendance(rows:&[Vec<String>])->Vec<AttendanceRow>{
    rows.iter().skip(2).filter(|r|r.len()==7&&!r[0].trim().is_empty()).map(|r|AttendanceRow{name:r[0].clone().into(),classes:value(&r[1]).into(),missed:value(&r[2]).into(),excused:value(&r[3]).into(),percent:value(&r[4]).into(),planned:value(&r[5]).into(),plan_percent:value(&r[6]).into()}).collect()
}
pub fn clear(ui:&MainWindow){
    let g=ui.global::<BarsData>();g.set_selected_index(-1);g.set_disciplines(model(vec![]));g.set_weekly(model(vec![]));g.set_attendance(model(vec![]));g.set_controls(model(vec![]));g.set_activities(model(vec![]));g.set_profile("".into());g.set_semester("".into());g.set_can_plan(false);g.on_select(|_|{});g.on_choose_grade(|_,_|{});g.on_recommend(||{});
}
pub fn apply(ui:&MainWindow,snapshot:BarsSnapshot){
    clear(ui);
    let subjects=Rc::new(snapshot.disciplines.iter().map(|(title,rows)|subject(title,rows)).collect::<Vec<_>>());
    let plans=Rc::new(RefCell::new(subjects.iter().map(recommend).collect::<Vec<_>>()));
    let g=ui.global::<BarsData>();g.set_profile(snapshot.profile.into());g.set_semester(snapshot.semester.into());
    g.set_max_grade_chips(subjects.iter().map(|s|s.activities.len()).max().unwrap_or(0) as i32);
    g.set_disciplines(model(subjects.iter().map(|s|Discipline{name:s.name.clone().into(),assessment:s.assessment.clone().into(),teacher:s.teacher.clone().into(),marks:model(s.activities.iter().map(|a|a.mark).collect()),score:s.score.clone().into(),final_mark:s.final_mark.clone().into()}).collect()));
    let (columns,rows)=weekly(&snapshot.weekly,&subjects);
    use slint::Model;
    let mut width=34; for r in &rows { for c in r.marks.iter() { width=width.max(c.tokens.iter().map(|t|t.units+2).sum::<i32>()+4); } }
    g.set_week_cell_width(width);
    g.set_week_columns(model(columns.into_iter().map(Into::into).collect()));g.set_current_week_column(-1);g.set_weekly(model(rows));
    g.set_attendance(model(attendance(&snapshot.attendance)));
    let mut controls=subjects.iter().enumerate().flat_map(|(i,s)|s.activities.iter().map(move|a|ControlRow{subject_index:i as i32,subject:s.name.clone().into(),activity:a.name.clone().into(),week:a.week,weight:a.weight,mark:a.mark,actual_text:a.actual.clone().into(),weight_text:a.weight_text.clone().into()})).collect::<Vec<_>>();
    g.set_controls_have_weeks(controls.iter().any(|r|r.week>0));controls.sort_by_key(|r|if r.week==0{i32::MAX}else{r.week});g.set_controls(model(controls));g.set_status("".into());
    let (weak,s,p)=(ui.as_weak(),subjects.clone(),plans.clone());
    g.on_select(move |i|{if let Some(ui)=weak.upgrade(){detail(&ui,&s,&p.borrow(),i);}});
    let (weak,s,p)=(ui.as_weak(),subjects.clone(),plans.clone());
    g.on_choose_grade(move |j,m|{
        let Some(ui)=weak.upgrade() else{return;};let i=ui.global::<BarsData>().get_selected_index();
        if i<0||!(3..=5).contains(&m){return;}let Some(subject)=s.get(i as usize)else{return;};
        if eligible(subject)&&subject.activities.get(j as usize).is_some_and(|a|a.actual.is_empty()){
            p.borrow_mut()[i as usize][j as usize]=m;detail(&ui,&s,&p.borrow(),i);
        }
    });
    let weak=ui.as_weak();g.on_recommend(move||{let Some(ui)=weak.upgrade()else{return;};let i=ui.global::<BarsData>().get_selected_index();if i<0{return;}if let Some(s)=subjects.get(i as usize){plans.borrow_mut()[i as usize]=recommend(s);detail(&ui,&subjects,&plans.borrow(),i);}});
}
#[cfg(test)]
mod tests{
    use super::*;
    fn snapshot(identity:&str,semester:&str,mark:&str,final_mark:&str)->BarsSnapshot{
        BarsSnapshot{identity:identity.into(),semester:semester.into(),profile:String::new(),weekly:vec![],attendance:vec![],
            disciplines:vec![("Тест, Иванов, Экзамен, 2026".into(),vec![
                vec!["1. Работа".into(),"100%".into(),"4".into(),mark.into()],
                vec!["Итоговая оценка".into(),final_mark.into()]
            ])]}
    }
    #[test]fn grade_notifications_track_real_changes_and_scope(){
        let mut t=GradeArrival::default();
        assert_eq!(t.observe(&snapshot("a","fall","","")),0);
        assert_eq!(t.observe(&snapshot("a","fall","5 (10.12.26)","")),1);
        assert_eq!(t.observe(&snapshot("a","fall","5 (11.12.26)","")),0);
        assert_eq!(t.observe(&snapshot("a","fall","4","5")),2);
        assert_eq!(t.observe(&snapshot("a","fall","4","5")),0);
        assert_eq!(t.observe(&snapshot("a","spring","5","5")),0);
        assert_eq!(t.observe(&snapshot("b","spring","2","2")),0);
        assert_eq!(t.observe(&snapshot("b","spring","","2")),0);
        assert_eq!(t.observe(&snapshot("b","spring","3","2")),1);
    }
    #[test]fn weekly_grades_are_individual_and_non_grades_are_neutral(){
        use slint::Model;
        let c=weekly_cell("5 2 3 6");
        assert_eq!(c.tokens.iter().map(|t|t.level).collect::<Vec<_>>(),vec![3,1,2,0]);
        assert_eq!(weekly_cell("—").tokens.row_count(),0);
    }
    #[test]fn pending_numbers_are_not_grades(){
        use slint::Model;
        let s=subject("Тест, Иванов, Экзамен, 2026",&[
            vec!["1. First".into(),"20".into(),"12 (16.11.26-22.11.26)".into(),"5 (18.11.26)".into()],
            vec!["2. Second".into(),"80".into(),"12 (16.11.26-22.11.26)".into(),"".into()]
        ]);
        let c=weekly_activity_cell("5 2",12,Some(&s));
        assert_eq!(c.tokens.iter().map(|t|t.level).collect::<Vec<_>>(),vec![3,0]);
        assert_eq!(weekly_activity_cell("2",12,None).tokens.row_data(0).unwrap().level,0);
    }
    #[test]fn real_report_does_not_invent_marks(){
        let rows=vec![vec!["Лабораторная".into(),"20%".into(),"2".into(),"5 (07.12.2026)".into()],vec!["Работа".into(),"80%".into(),"3".into(),"".into()]];
        let s=subject("Математика, Иванов, Экзамен, 2026",&rows);
        assert!(eligible(&s));assert_eq!(s.activities[0].mark,5);assert_eq!(recommend(&s),vec![0,4]);assert_eq!(grade("4,5"),0);assert_eq!(week_number("12 нед."),12);assert_eq!(week_number("5 (28.09.26-04.10.26)"),5);assert_eq!(week_number("08.12.2026"),0);
    }
}
