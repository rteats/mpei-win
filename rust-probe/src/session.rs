use super::{Result, Service};
use cookie_store::CookieStore;
use std::{io::Cursor, path::{Path, PathBuf}};

pub fn path(service: Service) -> Result<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA").ok_or("Windows LOCALAPPDATA unavailable.")?;
    Ok(PathBuf::from(root).join("MPEI-Win-Probe").join(format!("rust-{}-session.dpapi", service.name())))
}
fn serialize(identity: &str, cookies: &CookieStore) -> Result<Vec<u8>> {
    let mut encoded = Vec::new();
    cookie_store::serde::json::save_incl_expired_and_nonpersistent(cookies, &mut encoded).map_err(|_| "Cookie serialization failed.")?;
    let values: serde_json::Value = serde_json::from_slice(&encoded).map_err(|_| "Cookie serialization invalid.")?;
    serde_json::to_vec(&serde_json::json!({"identity": identity, "cookies":values})).map_err(|_| "Session serialization failed.".into())
}
fn deserialize(bytes: &[u8]) -> Result<(String, CookieStore)> {
    let data: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| "Invalid saved session.")?;
    let identity = data["identity"].as_str().filter(|s| !s.is_empty()).ok_or("Missing saved identity.")?.to_owned();
    let encoded = serde_json::to_vec(&data["cookies"]).map_err(|_| "Invalid saved cookies.")?;
    let cookies = cookie_store::serde::json::load(Cursor::new(encoded)).map_err(|_| "Saved cookie load failed.")?;
    if cookies.iter_unexpired().next().is_none() { return Err("Saved cookies expired.".into()); }
    Ok((identity, cookies))
}
pub fn save(path: &Path, identity: &str, cookies: &CookieStore) -> Result<()> {
    if cookies.iter_unexpired().next().is_none() { return Err("No usable cookies to save.".into()); }
    let mut clear = serialize(identity, cookies)?;
    let encrypted = dpapi(&mut clear, true);
    clear.fill(0);
    let encrypted = encrypted?;
    std::fs::create_dir_all(path.parent().ok_or("No session directory.")?).map_err(|_| "Could not create session directory.")?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, encrypted).map_err(|_| "Could not write encrypted session.")?;
    std::fs::rename(tmp, path).map_err(|_| "Could not replace encrypted session.")?;
    println!("SUCCESS: Rust session cookies saved with Windows DPAPI (no password saved).");
    Ok(())
}
// Recover the verified identity even if all saved cookies have expired.
pub(crate) fn saved_identity(path:&Path)->Result<String>{
    let mut encrypted=std::fs::read(path).map_err(|_|"No saved Rust session; run login first.")?;
    let mut clear=dpapi(&mut encrypted,false)?;
    let result=serde_json::from_slice::<serde_json::Value>(&clear).ok().and_then(|v|v["identity"].as_str().filter(|s|!s.is_empty()).map(str::to_owned)).ok_or_else(||"Missing saved identity.".to_owned());
    clear.fill(0);result
}
pub fn load(path: &Path) -> Result<(String, CookieStore)> {
    let mut encrypted = std::fs::read(path).map_err(|_| "No saved Rust session; run login first.")?;
    let mut clear = dpapi(&mut encrypted, false)?;
    let result = deserialize(&clear); clear.fill(0); result
}
#[cfg(windows)]
pub(crate) fn dpapi(input: &mut [u8], protect: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
    let blob = CRYPT_INTEGER_BLOB { cbData: input.len().try_into().map_err(|_| "Session too large.")?, pbData: input.as_mut_ptr() };
    let mut out = CRYPT_INTEGER_BLOB::default();
    let success = unsafe { if protect {
        CryptProtectData(&blob, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
    } else { CryptUnprotectData(&blob, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) } };
    if success == 0 || out.pbData.is_null() || out.cbData == 0 { return Err("Windows DPAPI failed.".into()); }
    unsafe { let raw = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize); let result = raw.to_vec(); raw.fill(0); LocalFree(out.pbData.cast()); Ok(result) }
}
#[cfg(not(windows))]
pub(crate) fn dpapi(_: &mut [u8], _: bool) -> Result<Vec<u8>> { Err("DPAPI is available only on Windows.".into()) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn session_only_cookie_roundtrip() {
        let url = Service::Bars.url("/bars_web/Auth/Menu");
        let mut jar = CookieStore::default();
        jar.parse("ses_bars=fixture; Path=/bars_web/; Secure; HttpOnly", &url).unwrap();
        let (id, restored) = deserialize(&serialize("fixture", &jar).unwrap()).unwrap();
        assert_eq!(id, "fixture");
        assert!(restored.get_request_values(&url).any(|(n,v)| n == "ses_bars" && v == "fixture"));
    }
}

