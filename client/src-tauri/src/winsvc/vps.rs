//! Single-user Win11 VPS. Never attach to a disconnected RDP desktop.
//! On disconnect the existing supervisor restarts the agent at the console.
//! The user still needs their Windows credentials to unlock it.
use windows::Win32::System::RemoteDesktop::*;
use windows::core::PWSTR;

fn field(id: u32, class: WTS_INFO_CLASS) -> Option<Vec<u16>> {
    unsafe {
        let mut ptr = PWSTR::null();
        let mut bytes = 0;
        WTSQuerySessionInformationW(None, id, class, &mut ptr, &mut bytes).ok()?;
        if ptr.0.is_null() {
            return None;
        }
        let result = std::slice::from_raw_parts(ptr.0, bytes as usize / 2).to_vec();
        WTSFreeMemory(ptr.0.cast());
        Some(result)
    }
}

fn admin_rdp(id: u32) -> bool {
    if field(id, WTSClientProtocolType).and_then(|v| v.first().copied()) != Some(2) {
        return false;
    }
    let Some(name) = field(id, WTSUserName) else {
        return false;
    };
    let Some(domain) = field(id, WTSDomainName) else {
        return false;
    };
    let Ok(machine) = std::env::var("COMPUTERNAME") else {
        return false;
    };
    String::from_utf16_lossy(&name)
        .trim_end_matches('\0')
        .eq_ignore_ascii_case("Administrator")
        && String::from_utf16_lossy(&domain)
            .trim_end_matches('\0')
            .eq_ignore_ascii_case(&machine)
}

pub(super) fn target() -> u32 {
    unsafe {
        let console = WTSGetActiveConsoleSessionId();
        let mut ptr = std::ptr::null_mut();
        let mut count = 0;
        if WTSEnumerateSessionsW(None, 0, 1, &mut ptr, &mut count).is_err() || ptr.is_null() {
            return console;
        }
        let active = std::slice::from_raw_parts(ptr, count as usize)
            .iter()
            .filter(|s| s.State == WTSActive && s.SessionId != 0 && s.SessionId != u32::MAX)
            .map(|s| s.SessionId);
        let target = super::policy::choose(console, active, admin_rdp);
        WTSFreeMemory(ptr.cast());
        target
    }
}
