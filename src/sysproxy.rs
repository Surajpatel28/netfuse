//! Points Windows' per-user proxy setting at DownDelta, and puts it back.
//!
//! The previous values are saved in the registry first, so they can still be
//! restored on the next start if the app was killed.
use std::io;
use windows_sys::Win32::Networking::WinInet::InternetSetOptionW;
use windows_sys::Win32::System::Registry::*;

const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
const BACKUP: &str = r"Software\DownDelta";
/// From when the app was called NetFuse.
const OLD_BACKUP: &str = r"Software\NetFuse";

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn check(rc: u32) -> io::Result<()> {
    if rc == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(rc as i32)) }
}

fn get_num(key: &str, name: &str) -> Option<u32> {
    let (mut v, mut size) = (0u32, 4u32);
    let rc = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut v as *mut u32).cast(), &mut size)
    };
    (rc == 0).then_some(v)
}

fn get_text(key: &str, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 4096];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
    };
    (rc == 0).then(|| String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]))
}

fn set_num(key: &str, name: &str, v: u32) -> io::Result<()> {
    check(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr(), REG_DWORD, (&v as *const u32).cast(), 4) })
}

fn set_text(key: &str, name: &str, v: Option<&str>) -> io::Result<()> {
    let Some(v) = v else {
        let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr()) };
        return if rc == 2 { Ok(()) } else { check(rc) }; // 2: already absent
    };
    let d = w(v);
    check(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(name).as_ptr(), REG_SZ, d.as_ptr().cast(), (d.len() * 2) as u32) })
}

fn enable_at(settings: &str, backup: &str, port: u16) -> io::Result<()> {
    restore_at(settings, backup)?;
    set_num(backup, "ProxyEnable", get_num(settings, "ProxyEnable").unwrap_or(0))?;
    set_text(backup, "ProxyServer", get_text(settings, "ProxyServer").as_deref())?;
    set_text(backup, "ProxyOverride", get_text(settings, "ProxyOverride").as_deref())?;
    set_text(backup, "Ours", Some(&format!("127.0.0.1:{port}")))?;
    set_num(backup, "Active", 1)?;
    set_text(settings, "ProxyServer", Some(&format!("127.0.0.1:{port}")))?;
    set_text(settings, "ProxyOverride", Some("localhost;127.*;10.*;172.16.*;172.20.*;192.168.*;<local>"))?;
    set_num(settings, "ProxyEnable", 1)
}

fn restore_at(settings: &str, backup: &str) -> io::Result<()> {
    if get_num(backup, "Active") != Some(1) {
        return Ok(());
    }
    // Leave the setting alone if something else has changed it since.
    if get_text(settings, "ProxyServer") == get_text(backup, "Ours") {
        set_num(settings, "ProxyEnable", get_num(backup, "ProxyEnable").unwrap_or(0))?;
        set_text(settings, "ProxyServer", get_text(backup, "ProxyServer").as_deref())?;
        set_text(settings, "ProxyOverride", get_text(backup, "ProxyOverride").as_deref())?;
    }
    set_num(backup, "Active", 0)
}

/// Tells running programs to reread the setting.
fn notify() {
    unsafe {
        InternetSetOptionW(std::ptr::null(), 39, std::ptr::null(), 0); // SETTINGS_CHANGED
        InternetSetOptionW(std::ptr::null(), 37, std::ptr::null(), 0); // REFRESH
    }
}

pub fn enable(port: u16) -> io::Result<()> {
    let r = enable_at(SETTINGS, BACKUP, port);
    if r.is_err() {
        let _ = restore_at(SETTINGS, BACKUP);
    }
    notify();
    r
}

/// Undoes a setting left by a killed run, unless another copy is using it.
pub fn repair() -> io::Result<()> {
    for backup in [OLD_BACKUP, BACKUP] {
        let ours = get_text(backup, "Ours").and_then(|a| a.parse().ok());
        let in_use = get_num(backup, "Active") == Some(1)
            && ours.is_some_and(|a| std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_millis(300)).is_ok());
        if !in_use {
            restore_at(SETTINGS, backup)?;
        }
    }
    notify();
    Ok(())
}

pub fn restore() -> io::Result<()> {
    let r = restore_at(SETTINGS, BACKUP);
    notify();
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses scratch keys, never the real proxy setting.
    #[test]
    fn saves_and_restores() {
        let root = format!(r"Software\DownDeltaTest{}", std::process::id());
        let (s, b) = (format!(r"{root}\s"), format!(r"{root}\b"));
        set_num(&s, "ProxyEnable", 1).unwrap();
        set_text(&s, "ProxyServer", Some("corp:3128")).unwrap();
        enable_at(&s, &b, 8088).unwrap();
        assert_eq!(get_text(&s, "ProxyServer").as_deref(), Some("127.0.0.1:8088"));
        enable_at(&s, &b, 8089).unwrap(); // enabling twice must keep the original
        restore_at(&s, &b).unwrap();
        assert_eq!(get_num(&s, "ProxyEnable"), Some(1));
        assert_eq!(get_text(&s, "ProxyServer").as_deref(), Some("corp:3128"));
        assert_eq!(get_text(&s, "ProxyOverride"), None);
        enable_at(&s, &b, 8088).unwrap();
        set_text(&s, "ProxyServer", Some("other:1")).unwrap();
        restore_at(&s, &b).unwrap();
        assert_eq!(get_text(&s, "ProxyServer").as_deref(), Some("other:1"));
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w(&root).as_ptr()) };
    }
}
