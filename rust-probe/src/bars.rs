use super::{ACCEPT, BARS, Options, Page, Probe, Result, Service, form_body, AuthPrompt, TerminalPrompt, session};
use reqwest::Url;
use scraper::{ElementRef, Html, Selector};
use std::{collections::BTreeSet, path::Path, time::{SystemTime, UNIX_EPOCH}};

pub const MENU: &str = "/bars_web/Auth/Menu";
pub const LIST: &str = "/bars_web/ST/Student/ListStudent";
pub const STUDENT: &str = "/bars_web/ST/Student/Main";
pub const MAIN: &str = "/bars_web/ST_Study/Main/Main";
pub const SUMMARY: &str = "/bars_web/ST_Study/Main/Summary";
pub const LANDING: &str = "/bars_web/Account/Landing";
fn url(path: &str) -> Url { Service::Bars.url(path) }
fn opts() -> Options { Options::default().header("Accept", ACCEPT).follow() }
fn select(s: &str) -> Selector { Selector::parse(s).expect("fixed selector") }
fn id_valid(s: &str) -> bool { !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') }
pub fn student_id(url: &Url) -> Result<Option<String>> {
    let mut ids = url.query_pairs().filter(|(k,_)| k.eq_ignore_ascii_case("studentID"));
    let Some((key,id)) = ids.next() else { return Ok(None); };
    if key != "studentID" || !id_valid(&id) || ids.next().is_some() { return Err("Invalid or ambiguous student identity.".into()); }
    Ok(Some(id.into_owned()))
}
fn scoped(path: &str, id: &str) -> Url { let mut u = url(path); u.query_pairs_mut().append_pair("studentID", id); u }
fn links(page: &Page, paths: &[&str]) -> Vec<Url> {
    Html::parse_document(&page.body).select(&select("a[href]")).filter_map(|a| page.url.join(a.value().attr("href")?).ok())
        .filter(|u| Service::Bars.trusted(u) && paths.contains(&u.path())).collect()
}
fn ids(page: &Page, paths: &[&str]) -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    for link in links(page, paths) { if let Some(id) = student_id(&link)? { found.insert(id); } }
    Ok(found)
}
struct Form { action: Url, hidden: Vec<(String,String)> }
fn form(page: &Page, field: &str) -> Result<Option<Form>> {
    let doc = Html::parse_document(&page.body);
    let input = select("input[name]");
    let forms = select("form");
    let mut matching = doc.select(&forms).filter(|f| f.select(&input).any(|i| i.value().attr("name") == Some(field)));
    let Some(f) = matching.next() else { return Ok(None); };
    if matching.next().is_some() { return Err("Ambiguous sign-in form.".into()); }
    if !f.value().attr("method").unwrap_or("").eq_ignore_ascii_case("post") { return Err("Expected POST sign-in form.".into()); }
    let action = page.url.join(f.value().attr("action").unwrap_or("")).map_err(|_| "Invalid form action.")?;
    if !Service::Bars.trusted(&action) { return Err("Untrusted form action.".into()); }
    let fields = f.select(&input).filter(|i| i.value().attr("type").unwrap_or("").eq_ignore_ascii_case("hidden"))
        .map(|i| (i.value().attr("name").unwrap_or("").into(), i.value().attr("value").unwrap_or("").into())).collect();
    Ok(Some(Form { action, hidden: fields }))
}
fn fields(form: &Form, additions: Vec<(String,String)>) -> Vec<(String,String)> {
    let mut values: Vec<_> = form.hidden.iter().filter(|(key,_)| !additions.iter().any(|(k,_)| k == key)).cloned().collect();
    let remember = additions.iter().any(|(k,_)| k == "RememberMe");
    values.extend(additions);
    if remember { values.extend(form.hidden.iter().filter(|(k,_)| k == "RememberMe").cloned()); }
    values
}
fn post(probe: &mut Probe, stage: &str, page: &Page, form: &Form, additions: Vec<(String,String)>) -> Result<Page> {
    probe.post(stage, form.action.clone(), form_body(&fields(form, additions)), opts().referer(&page.url).header("Origin", BARS).header("Content-Type", "application/x-www-form-urlencoded"))
}
fn own_page(probe: &mut Probe, mut page: Page, after_code: bool) -> Result<(Page,String)> {
    if form(&page, "Password")?.is_some() || form(&page, "AF2_Code")?.is_some() { return Err("Sign-in not accepted; no automatic retry.".into()); }
    let mut expected = None;
    if page.url.path() == MENU {
        if links(&page, &[LIST]).is_empty() { return Err("Own-student list unavailable.".into()); }
        let listing = probe.get("student list", url(LIST), opts().referer(&page.url))?;
        if listing.url.path() != LIST { return Err("Unexpected student-list route.".into()); }
        let found = ids(&listing, &[STUDENT])?;
        if found.len() != 1 { return Err("Own-student identity ambiguous.".into()); }
        let id = found.into_iter().next().unwrap();
        let mut options = opts().referer(&listing.url); options.student = Some(id.clone());
        page = probe.get("own student", scoped(STUDENT, &id), options)?;
        expected = Some(id);
    } else if after_code && (page.url.path() == LANDING || page.url.path().starts_with("/bars_web/Auth/")) {
        page = probe.get("own study page", url(MAIN), opts().referer(&page.url))?;
    }
    if page.url.path() != MAIN { return Err("Unexpected authenticated route.".into()); }
    let mut found = ids(&page, &[MAIN,SUMMARY])?;
    if let Some(id) = student_id(&page.url)? { found.insert(id); }
    if found.len() != 1 { return Err("Own-student identity ambiguous.".into()); }
    let student = found.into_iter().next().unwrap();
    if expected.is_some_and(|id| id != student) { return Err("Student identity mismatch.".into()); }
    if student_id(&page.url)?.is_none() {
        let mut options = opts().referer(&page.url); options.student = Some(student.clone());
        page = probe.get("verified study page", scoped(MAIN, &student), options)?;
    }
    Ok((page,student))
}
fn login(probe: &mut Probe, prompt: &mut dyn AuthPrompt) -> Result<(Page,String)> {
    let page = probe.get("login page", url(MENU), opts())?;
    let login = form(&page, "Password")?.ok_or("No recognized login form; no credentials requested.")?;
    let (account,password) = prompt.credentials(Service::Bars)?;
    if account.is_empty() || password.is_empty() { return Err("Empty credentials.".into()); }
    let page = post(probe, "credentials", &page, &login, vec![("Account".into(), account),("Password".into(),password),("RememberMe".into(),"true".into())])?;
    if let Some(challenge) = form(&page, "AF2_Code")? {
        println!("MAX verification required.");
        if !prompt.confirm_max()? { return Err("Cancelled; no code requested.".into()); }
        let mut delivery = url("/bars_web/Auth/JSON_SendAF2_Code");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| "Invalid system time.")?.as_millis().to_string();
        delivery.query_pairs_mut().append_pair("tid","3").append_pair("_", &now);
        let reply = probe.get("MAX delivery", delivery, Options::default().follow().referer(&page.url).header("Accept", "application/json, */*;q=0.8").header("X-Requested-With","XMLHttpRequest"))?;
        if reply.json()?["success"].as_bool() != Some(true) { return Err("MAX delivery not confirmed.".into()); }
        let code = prompt.max_code()?.trim().to_owned();
        if code.is_empty() { return Err("Empty code; no code submitted.".into()); }
        let page = post(probe, "code confirmation", &page, &challenge, vec![("AF2_Code".into(),code)])?;
        own_page(probe,page,true)
    } else { own_page(probe,page,false) }
}
fn require_study(page: &Page, path: &str, id: &str) -> Result<()> {
    if form(page,"Password")?.is_some() || form(page,"AF2_Code")?.is_some() { return Err("Session expired or verification required.".into()); }
    if page.url.path() != path || student_id(&page.url)?.as_deref() != Some(id)
        || ids(page,&[MAIN,SUMMARY])?.iter().any(|s| s != id) { return Err("Study route or student identity mismatch.".into()); }
    Ok(())
}
fn clean(el: ElementRef<'_>) -> String { el.text().collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ") }
fn rows(el: ElementRef<'_>) -> Vec<Vec<String>> {
    el.select(&select("tr:not(.collapse)")).map(|r| r.select(&select("th,td")).map(clean).collect::<Vec<_>>())
        .filter(|r| r.iter().any(|t| !t.is_empty())).collect()
}
fn marks(page: &Page) -> Result<Vec<(String,Vec<Vec<String>>)>> {
    let doc = Html::parse_document(&page.body);
    let container = select("#div-Student_SemesterSheet__Mark");
    let mut containers = doc.select(&container);
    let c = containers.next().ok_or("Marks container missing.")?;
    if containers.next().is_some() { return Err("Marks container ambiguous.".into()); }
    let mut data = Vec::new();
    for block in c.select(&select("div.collapse[id^=s_ss_]")) {
        let mut previous = block.prev_sibling();
        let title = loop {
            let node = previous.ok_or("Discipline heading missing.")?;
            if let Some(element) = ElementRef::wrap(node) { break clean(element); }
            previous = node.prev_sibling();
        };
        if title.is_empty() { return Err("Discipline heading empty.".into()); }
        data.push((title,rows(block)));
    }
    if data.is_empty() { return Err("No recognized discipline blocks.".into()); }
    Ok(data)
}
fn weekly(page: &Page) -> Result<Vec<Vec<String>>> {
    let doc = Html::parse_document(&page.body);
    let table = select("#tableMarkSummary");
    let mut tables = doc.select(&table);
    let data = rows(tables.next().ok_or("Weekly grade table missing.")?);
    if tables.next().is_some() || data.len() < 2 { return Err("Weekly grade table incomplete.".into()); }
    Ok(data)
}
pub(super) fn snapshot(probe: &mut Probe, expected: Option<&str>, path: &Path, prompt: &mut dyn AuthPrompt) -> Result<super::authenticated::BarsSnapshot> {
    let (page,student) = match expected {
        Some(id) => {
            if !id_valid(id) { return Err("Invalid saved student identity.".into()); }
            let mut options = opts(); options.student = Some(id.to_owned());
            (probe.get("saved session",scoped(MAIN,id),options)?,id.to_owned())
        },
        None => login(probe,prompt)?,
    };
    require_study(&page,MAIN,&student)?;
    let grades = marks(&page)?;
    println!("[main] recognized {} discipline(s).",grades.len());
    let mut options = opts().referer(&page.url); options.student = Some(student.clone());
    let report = probe.get("weekly grades",scoped(SUMMARY,&student),options)?;
    require_study(&report,SUMMARY,&student)?;
    let summary = weekly(&report)?;
    if !probe.cookies.get_request_values(&scoped(MAIN,&student)).any(|(k,v)| k == "ses_bars" && !v.is_empty()) { return Err("Valid ses_bars cookie missing.".into()); }
    println!("SUCCESS: verified HTTP academic pages; {} disciplines, {} summary rows.",grades.len(),summary.len());
    session::save(path,&student,&probe.cookies)?;
    let doc=Html::parse_document(&page.body);
    let profile=doc.select(&select("#div-FormHeader .row .col-sm, #div-FormHeader .form-row .col-sm")).next().map(clean).unwrap_or_default();
    let profile=format_profile(&profile);
    let semester=doc.select(&select("#ddl_StudyFilterSemester option[selected], .filter-option-inner-inner")).next().map(clean).unwrap_or_default();
    let summary_doc=Html::parse_document(&report.body);
    let grade_table=summary_doc.select(&select("#tableMarkSummary")).next().ok_or("Weekly table missing.")?;
    let attendance=summary_doc.select(&select("#tableSkipSummary")).next().map(report_rows).unwrap_or_default();
    Ok(super::authenticated::BarsSnapshot{identity:student,disciplines:grades,weekly:report_rows(grade_table),attendance,profile,semester})
}
fn format_profile(raw:&str)->String{
    let mut profile=raw.replace("Расписание Графики приёма","").replace("Подробнее ЖЦ Студента","");
    for label in ["Почта:","Курс:","Уровень образования:","Направление:","Форма обучения:","Статус обучения:","Средний балл ПА:","Средний балл ЗК:","Окончание теоретического обучения:"] {
        profile=profile.replace(label,&format!("\n{label}"));
    }
    profile.lines().map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>().join("\n")
}
fn report_rows(el: ElementRef<'_>) -> Vec<Vec<String>> {
    // Drop responsive duplicate rows; preserve empty cells and header positions.
    el.select(&select("tr:not(.summary-header-min)")).map(|r| r.select(&select("th,td")).map(|c| {
        let mut parts=Vec::new();
        for n in c.descendants().filter_map(|n| n.value().as_text().map(|t|(n,t))) {
            let hidden=n.0.ancestors().filter_map(ElementRef::wrap).any(|e|e.value().classes().any(|k|k=="d-inline")&&e.value().classes().any(|k|k=="d-sm-none"));
            if !hidden { parts.push(n.1.to_string()); }
        }
        parts.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
    }).collect::<Vec<_>>()).filter(|r|r.iter().any(|s|!s.is_empty())).collect()
}
pub fn run(probe: &mut Probe, expected: Option<&str>, path: &Path, show: bool) -> Result<()> {
    let data=snapshot(probe,expected,path,&mut TerminalPrompt)?;
    if show {
        for (title,rows) in data.disciplines { println!("\n{title}"); for row in rows { println!("  {}",row.join(" | ")); } }
        println!("\nWeekly grade summary:"); for row in data.weekly { println!("{}",row.join(" | ")); }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn grade_parser() {
        let page = Page { url: scoped(MAIN,"fixture"),status: 200,body:"<div id='div-Student_SemesterSheet__Mark'><h3>Алгебра</h3><div class='collapse' id='s_ss_1'><table><tr><td>Экзамен</td><td>5</td></tr></table></div></div>".into() };
        assert_eq!(marks(&page).unwrap()[0].0,"Алгебра");
        assert!(student_id(&url("/bars_web/ST_Study/Main/Main?studentID=a&studentID=b")).is_err());
    }
}

