use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const GITHUB_RELEASES_LATEST_URL: &str =
    "https://github.com/tranlong-mechatronics/hi75-battery/releases/latest";
const RELEASE_ASSET_NAME: &str = "Leobog-Hi75C-Pro-Battery.exe";
const CREATE_NO_WINDOW: u32 = 0x08000000;
static IS_CHECKING: AtomicBool = AtomicBool::new(false);

pub enum UpdateOutcome {
    Applied,
    UpToDate(String),
    Busy,
    Error { msg: String, url: Option<String> },
}

struct CheckGuard;
impl Drop for CheckGuard {
    fn drop(&mut self) {
        IS_CHECKING.store(false, Ordering::SeqCst);
    }
}

fn parse_semver(v: &str) -> (u32, u32, u32) {
    let clean = v.trim().trim_start_matches('v').trim_start_matches('V');
    let mut parts = clean
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty());
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn is_newer(remote_tag: &str, current_ver: &str) -> bool {
    parse_semver(remote_tag) > parse_semver(current_ver)
}

/// Cleans up `.old` binary left over from a previous self-update.
pub fn cleanup_old_binary() {
    if let Ok(exe) = env::current_exe() {
        let old_exe = exe.with_extension("exe.old");
        if old_exe.exists() {
            let _ = fs::remove_file(old_exe);
        }
        let tmp_exe = exe.with_extension("exe.new");
        if tmp_exe.exists() {
            let _ = fs::remove_file(tmp_exe);
        }
    }
}

pub fn check_and_apply_update(manual: bool) -> bool {
    matches!(check_and_apply_update_outcome(manual), UpdateOutcome::Applied)
}

pub fn check_and_apply_update_outcome(manual: bool) -> UpdateOutcome {
    if IS_CHECKING.swap(true, Ordering::SeqCst) {
        return UpdateOutcome::Busy;
    }
    let _guard = CheckGuard;

    let Ok(current_exe) = env::current_exe() else {
        return UpdateOutcome::Error {
            msg: "Không xác định được đường dẫn file chạy hiện tại.".to_string(),
            url: None,
        };
    };

    let cur_lower = current_exe.to_string_lossy().to_lowercase();
    if !manual && (cur_lower.contains("\\target\\release\\") || cur_lower.contains("\\target\\debug\\")) {
        return UpdateOutcome::UpToDate(APP_VERSION.to_string());
    }

    let Ok(output) = Command::new("curl.exe")
        .args([
            "-sIL",
            "-o",
            "NUL",
            "-w",
            "%{url_effective}",
            "--max-time",
            "20",
            "-H",
            "User-Agent: LeobogHi75BatteryUpdater",
            GITHUB_RELEASES_LATEST_URL,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return UpdateOutcome::Error {
            msg: "Không gọi được curl.exe để kiểm tra cập nhật.".to_string(),
            url: None,
        };
    };

    if !output.status.success() {
        return UpdateOutcome::Error {
            msg: "Không thể kết nối GitHub. Vui lòng kiểm tra mạng rồi thử lại.".to_string(),
            url: None,
        };
    }

    let effective_url = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let Some(remote_tag) = effective_url
        .split("/releases/tag/")
        .nth(1)
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
    else {
        return UpdateOutcome::Error {
            msg: "Không đọc được thông tin phiên bản mới từ GitHub.".to_string(),
            url: None,
        };
    };

    if !is_newer(&remote_tag, APP_VERSION) {
        return UpdateOutcome::UpToDate(APP_VERSION.to_string());
    }

    let download_url = format!(
        "https://github.com/tranlong-mechatronics/hi75-battery/releases/download/{}/{}",
        remote_tag, RELEASE_ASSET_NAME
    );

    let new_exe: PathBuf = current_exe.with_extension("exe.new");
    let old_exe: PathBuf = current_exe.with_extension("exe.old");
    let _ = fs::remove_file(&new_exe);

    let Some(new_exe_str) = new_exe.to_str() else {
        return UpdateOutcome::Error {
            msg: "Đường dẫn tạm không hợp lệ.".to_string(),
            url: Some(download_url),
        };
    };

    let dl = Command::new("curl.exe")
        .args([
            "-sL",
            "--max-time",
            "180",
            "-H",
            "User-Agent: LeobogHi75BatteryUpdater",
            "-o",
            new_exe_str,
            &download_url,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    if !matches!(dl, Ok(s) if s.success()) {
        let _ = fs::remove_file(&new_exe);
        return UpdateOutcome::Error {
            msg: format!("Tải bản {} bị lỗi hoặc quá thời gian.", remote_tag),
            url: Some(download_url),
        };
    }

    let valid_pe = fs::metadata(&new_exe)
        .map(|m| m.len() > 200_000)
        .unwrap_or(false)
        && fs::read(&new_exe)
            .map(|bytes| bytes.starts_with(b"MZ"))
            .unwrap_or(false);

    if !valid_pe {
        let _ = fs::remove_file(&new_exe);
        return UpdateOutcome::Error {
            msg: "File cập nhật tải về không hợp lệ.".to_string(),
            url: Some(download_url),
        };
    }

    let _ = fs::remove_file(&old_exe);
    let mut renamed_old = false;
    for _ in 0..5 {
        if fs::rename(&current_exe, &old_exe).is_ok() {
            renamed_old = true;
            break;
        }
        thread::sleep(Duration::from_millis(500));
    }
    if !renamed_old {
        let _ = fs::remove_file(&new_exe);
        return UpdateOutcome::Error {
            msg: "Không thể thay thế file tự động (thiếu quyền ghi hoặc đang bị khóa).".to_string(),
            url: Some(download_url),
        };
    }

    let mut renamed_new = false;
    for _ in 0..5 {
        if fs::rename(&new_exe, &current_exe).is_ok() {
            renamed_new = true;
            break;
        }
        thread::sleep(Duration::from_millis(500));
    }
    if !renamed_new {
        let _ = fs::rename(&old_exe, &current_exe);
        let _ = fs::remove_file(&new_exe);
        return UpdateOutcome::Error {
            msg: "Không thể hoàn tất ghi đè file mới (antivirus có thể đang giữ file).".to_string(),
            url: Some(download_url),
        };
    }

    let _ = Command::new(&current_exe)
        .arg("--updated")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();

    UpdateOutcome::Applied
}
