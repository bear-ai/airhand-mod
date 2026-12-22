//! One-shot handoff from the installer to the new Mac application's main window.
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

static PENDING: AtomicBool = AtomicBool::new(false);

pub(super) fn log_dir() -> PathBuf {
    dirs::home_dir()
        .map(|d| d.join("Library/Logs/Airhand"))
        .unwrap_or_else(|| std::env::temp_dir().join("Airhand-logs"))
}

pub(super) fn receipt_dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("airhand-restart-{tag}"))
}

pub(super) fn log(event: &str) {
    let dir = log_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let file = dir.join("update.log");
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(file)
    {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(
            f,
            "{ts} pid={} version={} {event}",
            std::process::id(),
            env!("CARGO_PKG_VERSION")
        );
    }
}

pub(crate) fn started() {
    if std::env::args_os()
        .skip(1)
        .any(|v| v == crate::login_item::POST_UPDATE)
    {
        PENDING.store(true, Ordering::Release);
        log("app_started");
    }
}

fn valid_tag(tag: &str) -> bool {
    tag.len() == 16 && tag.bytes().all(|c| c.is_ascii_hexdigit())
}

pub(crate) fn window_result(visible: bool) {
    if !PENDING.load(Ordering::Acquire) {
        return;
    }
    if !visible {
        log("window_not_visible");
        return;
    }
    if !PENDING.swap(false, Ordering::AcqRel) {
        return;
    }
    log("window_visible");
    // 2.5.4 passes the post-update switch without a receipt tag.
    let Some(tag) = std::env::args_os().skip(1).find_map(|v| {
        v.to_str()?
            .strip_prefix("--airhand-restart=")
            .filter(|s| valid_tag(s))
            .map(str::to_owned)
    }) else {
        return;
    };
    let dir = receipt_dir(&tag);
    let pid = std::process::id();
    let tmp = dir.join(format!("pending-{pid}"));
    let write = || -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        writeln!(f, "{pid}")?;
        fs::rename(&tmp, dir.join("ready"))
    };
    if write().is_err() {
        log("receipt_failed");
    }
}

#[test]
fn receipt_only_accepts_generated_tags() {
    assert!(valid_tag("0123456789abcdef"));
    assert!(!valid_tag("../0123456789abc"));
    assert!(!valid_tag(""));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    // Run the embedded production helper with a stub launcher and shortened delays.
    fn simulate(mode: &str, success: bool) -> String {
        let root = tempfile::tempdir().unwrap();
        let mock = root.path().join("open");
        fs::write(&mock, r#"#!/bin/sh
test "$1" = "Airhand test.app" && test "$2" = "--args" && test "$3" = "--airhand-after-update" && test "$4" = "--airhand-restart=0123456789abcdef" || exit 41
case "$MODE" in
  fail) exit 17 ;;
  silent) exit 0 ;;
  dead) echo 99999999 > "$ROOT/receipt/ready" ;;
  late) [ "$(grep -c ' open attempt=' "$ROOT/update.log")" = 4 ] || exit 17
        echo "$PARENT" > "$ROOT/receipt/ready" ;;
  immediate) echo "$PARENT" > "$ROOT/receipt/ready" ;;
esac
"#).unwrap();
        let script = include_str!("restart.sh")
            .replace("/usr/bin/open ", "/bin/sh \"$ROOT/open\" ")
            .replace("sleep 0.25", "sleep 0.02")
            .replace("sleep 0.5", "sleep 0.01")
            .replace("sleep 1", ":")
            .replace("sleep 2", ":")
            .replace("sleep $((1 << (attempt-1)))", ":");
        let status = Command::new("/bin/sh")
            .args([
                "-c",
                &script,
                "sh",
                "99999998",
                "Airhand test.app",
                "",
                crate::login_item::POST_UPDATE,
                "0123456789abcdef",
            ])
            .arg(root.path())
            .arg(root.path().join("receipt"))
            .env("MODE", mode)
            .env("ROOT", root.path())
            .env("PARENT", std::process::id().to_string())
            .status()
            .unwrap();
        let log = fs::read_to_string(root.path().join("update.log")).unwrap();
        assert_eq!(status.success(), success, "{log}");
        assert!(!root.path().join("receipt").exists());
        log
    }

    #[test]
    fn retries_only_until_confirmed() {
        for (mode, count) in [("immediate", 1), ("late", 4)] {
            let log = simulate(mode, true);
            assert_eq!(log.matches(" open attempt=").count(), count);
            assert!(log.contains("window_confirmed"));
        }
    }

    #[test]
    fn stops_after_three_retries() {
        for mode in ["fail", "silent", "dead"] {
            let log = simulate(mode, false);
            assert_eq!(log.matches(" open attempt=").count(), 4);
            assert!(log.contains("restart_failed attempts=4"));
            assert!(!log.contains("window_confirmed"));
            if mode == "fail" {
                assert_eq!(log.matches("status=17").count(), 4);
            }
        }
    }
}
