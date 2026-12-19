mod bars;
mod mail;
mod session;
pub mod authenticated;
pub mod protected_store;

use cookie_store::CookieStore;
use reqwest::{Method, Url, blocking::Client, header};
use serde_json::Value;
use std::{collections::VecDeque, io::{self, Read, Write}, sync::Mutex, time::{Duration, Instant}};

const MAX_LOGS: usize = 300;
static LOGS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
fn push_log(buf: &mut VecDeque<String>, line: String) {
    if buf.len() >= MAX_LOGS { buf.pop_front(); }
    buf.push_back(line);
}
pub fn log(line: impl Into<String>) {
    let line = line.into();
    eprintln!("{line}");
    if let Ok(mut buf) = LOGS.lock() { push_log(&mut buf, line); }
}
pub fn logs() -> String {
    LOGS.lock().map(|buf| buf.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap_or_default()
}

pub type Result<T> = std::result::Result<T, String>;
const BARS: &str = "https://bars.mpei.ru";
const MAIL: &str = "https://mail.mpei.ru";
const ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Service { Bars, Mail }
impl Service {
    fn name(self) -> &'static str { match self { Self::Bars => "bars", Self::Mail => "mail" } }
    fn origin(self) -> &'static str { match self { Self::Bars => BARS, Self::Mail => MAIL } }
    fn url(self, path: &str) -> Url { Url::parse(&format!("{}{path}", self.origin())).expect("fixed URL") }
    fn trusted(self, url: &Url) -> bool {
        if url.scheme() != "https" || url.host_str() != Some(match self { Self::Bars => "bars.mpei.ru", Self::Mail => "mail.mpei.ru" })
            || url.port_or_known_default() != Some(443) || !url.username().is_empty() || url.password().is_some()
            || url.fragment().is_some() || url.path().contains('%') || url.path().contains('\\') { return false; }
        let path = url.path();
        match self {
            Self::Bars => path == "/bars_web/" || path.starts_with("/bars_web/Auth/") || matches!(path,
                bars::MAIN | bars::SUMMARY | bars::STUDENT | bars::LIST | bars::LANDING),
            Self::Mail => { let p = path.to_ascii_lowercase(); p == "/cookieauth.dll" || p == "/owa" || p.starts_with("/owa/") }
        }
    }
}

pub trait AuthPrompt {
    fn credentials(&mut self, service: Service) -> Result<(String,String)>;
    fn confirm_max(&mut self) -> Result<bool>;
    fn max_code(&mut self) -> Result<String>;
}
struct TerminalPrompt;
impl AuthPrompt for TerminalPrompt {
    fn credentials(&mut self, service: Service) -> Result<(String,String)> {
        let prompt=if service==Service::Bars {"MPEI account (hidden): "} else {"MPEI mail account (hidden): "};
        Ok((hidden(prompt)?.trim().to_owned(),hidden("Password: ")?))
    }
    fn confirm_max(&mut self) -> Result<bool> { Ok(input("Request one MAX code? [y/N]: ")?.eq_ignore_ascii_case("y")) }
    fn max_code(&mut self) -> Result<String> { Ok(hidden("MAX code: ")?.trim().to_owned()) }
}
fn hidden(prompt: &str) -> Result<String> {
    rpassword::prompt_password(prompt).map_err(|_| "Unable to read terminal input.".into())
}
fn input(prompt: &str) -> Result<String> {
    print!("{prompt}"); io::stdout().flush().map_err(|_| "Terminal error.")?;
    let mut line = String::new(); io::stdin().read_line(&mut line).map_err(|_| "Terminal error.")?;
    Ok(line.trim().to_owned())
}
fn form_body(fields: &[(String, String)]) -> Vec<u8> {
    let mut encoded = Url::parse("https://example.invalid/").unwrap();
    encoded.query_pairs_mut().extend_pairs(fields.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    encoded.query().unwrap_or_default().as_bytes().to_vec()
}
fn json_body(value: &Value) -> Result<Vec<u8>> { serde_json::to_vec(value).map_err(|_| "JSON serialization failed.".into()) }

struct Page { url: Url, status: u16, body: String }
impl Page {
    fn json(&self) -> Result<Value> { serde_json::from_str(&self.body).map_err(|_| "Unexpected JSON response.".into()) }
}
#[derive(Default)]
struct Options {
    headers: Vec<(String, String)>,
    follow_redirects: bool,
    allow_redirect: bool,
    allow_basic: bool,
    skip_body: bool,
    student: Option<String>,
}
impl Options {
    fn header(mut self, key: &str, value: &str) -> Self { self.headers.push((key.into(), value.into())); self }
    fn follow(mut self) -> Self { self.follow_redirects = true; self }
    fn referer(self, url: &Url) -> Self { self.header("Referer", url.as_str()) }
}
struct Probe {
    service: Service,
    client: Client,
    cookies: CookieStore,
    auth: Option<(String, String)>,
}
impl Probe {
    fn new(service: Service) -> Result<Self> {
        let client = Client::builder().https_only(true).http1_only()
            .redirect(reqwest::redirect::Policy::none()).retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(25))
            .user_agent("MPEI-Win-Rust-Probe/0.1").build().map_err(|_| "HTTP client initialization failed.")?;
        Ok(Self { service, client, cookies: CookieStore::default(), auth: None })
    }
    fn send(&mut self, stage: &str, mut url: Url, mut method: Method, mut body: Vec<u8>, mut opt: Options) -> Result<Page> {
        for _ in 0..8 {
            if !self.service.trusted(&url) { return Err("Untrusted route; stopped.".into()); }
            if let Some(expected) = &opt.student {
                if bars::student_id(&url)?.is_some_and(|s| s != *expected) { return Err("Student identity changed; stopped.".into()); }
            }
            let mut req = self.client.request(method.clone(), url.clone());
            if matches!(stage,"CreateItem"|"CreateAttachment"|"UpdateItem"){req=req.timeout(Duration::from_secs(90));}
            // A stalled reader must not monopolize the serialized mailbox queue.
            if matches!(stage,"GetConversationItems"|"GetItem"){req=req.timeout(Duration::from_secs(12));}
            for (name, value) in &opt.headers { req = req.header(name.as_str(), value.as_str()); }
            let cookie = self.cookies.get_request_values(&url).map(|(n,v)| format!("{n}={v}")).collect::<Vec<_>>().join("; ");
            if !cookie.is_empty() {
                let mut value = header::HeaderValue::from_str(&cookie).map_err(|_| "Invalid cookie header.")?;
                value.set_sensitive(true); req = req.header(header::COOKIE, value);
            }
            if let Some((user, password)) = &self.auth { req = req.basic_auth(user, Some(password)); }
            if method == Method::POST { req = req.body(body.clone()); }
            let start = Instant::now();
            // Never log a URL, query, request/response body, account or headers.
            log(format!("[{}:{stage}] {method} started",self.service.name()));
            let mut reply = req.send().map_err(|e| {
                let reason=if e.is_timeout() {"Transport timeout; no retry."}
                    else if e.is_connect() {"Connection/TLS failure; no retry."}
                    else {"HTTP transport failure; no retry."};
                log(format!("[{}:{stage}] {method} FAILED: {reason} ({:.2}s)",self.service.name(),start.elapsed().as_secs_f64()));
                format!("{stage}: {reason}")
            })?;
            let status = reply.status().as_u16();
            log(format!("[{}:{stage}] {method} {:?} {status} headers ({:.2}s)",self.service.name(),reply.version(),start.elapsed().as_secs_f64()));
            for value in reply.headers().get_all(header::SET_COOKIE).iter() {
                if let Ok(cookie) = value.to_str() { let _ = self.cookies.parse(cookie, &url); }
            }
            if status == 401 && opt.allow_basic && self.auth.is_none() && method == Method::GET
                && reply.headers().get_all(header::WWW_AUTHENTICATE).iter().filter_map(|v| v.to_str().ok()).any(basic_challenge) {
                return Ok(Page { url, status, body: String::new() });
            }
            if matches!(status, 401 | 403 | 429 | 440) { return Err(format!("HTTP {status}: access refused, expired or rate limited; no automatic retry.")); }
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let location = reply.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()).ok_or("Redirect missing Location.")?;
                let target = url.join(location).map_err(|_| "Invalid redirect.")?;
                if !self.service.trusted(&target) { return Err("Untrusted redirect; stopped.".into()); }
                if method == Method::POST && matches!(status, 307 | 308) { return Err("Refused to replay POST.".into()); }
                if opt.follow_redirects {
                    url = target; method = Method::GET; body.clear();
                    opt.headers.retain(|(n, _)| !n.eq_ignore_ascii_case("Origin") && !n.eq_ignore_ascii_case("Content-Type"));
                    continue;
                }
                if opt.allow_redirect { return Ok(Page { url, status, body: String::new() }); }
                return Err("Unexpected redirect; stopped.".into());
            }
            if !(200..300).contains(&status) { return Err(format!("HTTP {status}; stopped.")); }
            let mut bytes = Vec::new();
            if !opt.skip_body {
                let limit = if self.service == Service::Bars { 2_000_000 } else if stage == "GetAttachment" { 30_000_000 } else { 5_000_000 };
                Read::by_ref(&mut reply).take(limit + 1).read_to_end(&mut bytes).map_err(|_| {
                    log(format!("[{}:{stage}] response body FAILED ({:.2}s)",self.service.name(),start.elapsed().as_secs_f64()));
                    format!("{stage}: Response read failed.")
                })?;
                if bytes.len() as u64 > limit {
                    log(format!("[{}:{stage}] response exceeds configured limit",self.service.name()));
                    return Err(format!("{stage}: Response too large."));
                }
            }
            log(format!("[{}:{stage}] completed: {} bytes ({:.2}s)",self.service.name(),bytes.len(),start.elapsed().as_secs_f64()));
            return Ok(Page { url, status, body: String::from_utf8_lossy(&bytes).into_owned() });
        }
        Err("Too many redirects.".into())
    }
    fn get(&mut self, stage: &str, url: Url, opt: Options) -> Result<Page> { self.send(stage, url, Method::GET, vec![], opt) }
    fn post(&mut self, stage: &str, url: Url, body: Vec<u8>, opt: Options) -> Result<Page> { self.send(stage, url, Method::POST, body, opt) }
}
fn basic_challenge(value: &str) -> bool {
    value.split(',').any(|part| part.split_whitespace().next().is_some_and(|s| s.eq_ignore_ascii_case("Basic")))
}

pub fn run_cli() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let service = match args.first().map(String::as_str) { Some("bars") => Service::Bars, Some("mail") => Service::Mail, _ => return Err("Usage: mpei-rust-probe <bars|mail> <login|refresh|clear> [--show]".into()) };
    let mode = args.get(1).map(String::as_str).ok_or("Specify login, refresh or clear.")?;
    let show = args.iter().any(|a| a == "--show");
    let path = session::path(service)?;
    if mode == "clear" { if path.exists() { std::fs::remove_file(path).map_err(|_| "Cannot remove local session.")?; } println!("Local session removed (not a server logout)."); return Ok(()); }
    if !matches!(mode, "login" | "refresh") { return Err("Specify login, refresh or clear.".into()); }
    if mode == "login" && path.exists() { return Err("Saved Rust session exists. Run refresh, or clear first.".into()); }
    let mut probe = Probe::new(service)?;
    let expected = if mode == "refresh" { let (identity, cookies) = session::load(&path)?; probe.cookies = cookies; Some(identity) } else { None };
    println!("Rust probe: reqwest 0.13.5 native TLS, HTTP/1.1; service={}", service.name());
    match service {
        Service::Bars => bars::run(&mut probe, expected.as_deref(), &path, show),
        Service::Mail => mail::run(&mut probe, expected.as_deref(), &path, show),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn trust_and_auth() {
        assert!(Service::Bars.trusted(&Service::Bars.url("/bars_web/Auth/Menu")));
        assert!(!Service::Mail.trusted(&Service::Bars.url("/bars_web/Auth/Menu")));
        assert!(basic_challenge("Basic realm=\"fixture\""));
        assert!(!basic_challenge("Negotiate"));
    }
    #[test] fn form_encoding() { assert_eq!(form_body(&[("a".into(), "x y&z".into())]).as_slice(), b"a=x+y%26z"); }
    #[test] fn log_buffer_is_bounded() {
        let mut buf = VecDeque::new();
        for i in 0..(MAX_LOGS + 5) { push_log(&mut buf, format!("line-{i}")); }
        assert_eq!(buf.len(), MAX_LOGS);
        assert_eq!(buf.front().map(String::as_str), Some("line-5"));
        assert_eq!(buf.back().map(String::as_str), Some("line-304"));
    }
}

