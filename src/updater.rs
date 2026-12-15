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

/// Checks GitHub Releases for a newer version.
/// If found, downloads the new `.exe`, swaps the running binary, spawns the new process,
/// and returns `true` so the caller can exit cleanly.
pub fn check_and_apply_update(manual: bool) -> bool {
    if IS_CHECKING.swap(true, Ordering::SeqCst) {
        if manual {
            show_info_box("Đang kiểm tra hoặc tải bản cập nhật, vui lòng đợi...");
        }
        return false;
    }
    let _guard = CheckGuard;

    let Ok(current_exe) = env::current_exe() else {
        if manual {
            show_error_box("Không xác định được đường dẫn file chạy hiện tại.");
        }
        return false;
    };

    // Do not overwrite the developer's cargo target binary unless explicitly testing manual update
    let cur_lower = current_exe.to_string_lossy().to_lowercase();
    if !manual && (cur_lower.contains("\\target\\release\\") || cur_lower.contains("\\target\\debug\\")) {
        return false;
    }

    // Query latest release tag via GitHub web redirect (avoids 60 req/hr unauthenticated API rate limit)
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
        if manual {
            show_error_box("Không gọi được curl.exe để kiểm tra cập nhật.");
        }
        return false;
    };

    if !output.status.success() {
        if manual {
            show_error_box("Không thể kết nối GitHub để kiểm tra cập nhật. Vui lòng kiểm tra mạng rồi thử lại.");
        }
        return false;
    }

    let effective_url = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let Some(remote_tag) = effective_url
        .split("/releases/tag/")
        .nth(1)
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
    else {
        if manual {
            show_error_box("Không đọc được thông tin phiên bản mới từ GitHub.");
        }
        return false;
    };

    if !is_newer(&remote_tag, APP_VERSION) {
        if manual {
            show_info_box(&format!(
                "Bạn đang dùng phiên bản mới nhất (v{})! 💜",
                APP_VERSION
            ));
        }
        return false;
    }

    let download_url = format!(
        "https://github.com/tranlong-mechatronics/hi75-battery/releases/download/{}/{}",
        remote_tag, RELEASE_ASSET_NAME
    );

    let new_exe: PathBuf = current_exe.with_extension("exe.new");
    let old_exe: PathBuf = current_exe.with_extension("exe.old");
    let _ = fs::remove_file(&new_exe);

    let Some(new_exe_str) = new_exe.to_str() else {
        return false;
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
        if manual {
            show_error_box(&format!(
                "Tải bản cập nhật {} bị lỗi hoặc quá thời gian.\nBạn có thể tải trực tiếp tại:\n{}",
                remote_tag, download_url
            ));
        }
        return false;
    }

    // Verify downloaded file is a valid PE executable (> 200 KB and starts with "MZ")
    let valid_pe = fs::metadata(&new_exe)
        .map(|m| m.len() > 200_000)
        .unwrap_or(false)
        && fs::read(&new_exe)
            .map(|bytes| bytes.starts_with(b"MZ"))
            .unwrap_or(false);

    if !valid_pe {
        let _ = fs::remove_file(&new_exe);
        if manual {
            show_error_box("File cập nhật tải về không hợp lệ. Vui lòng thử lại sau.");
        }
        return false;
    }

    // Windows allows renaming a currently running .exe to .exe.old, then moving .exe.new into place!
    // Retry briefly in case Windows Defender is scanning the newly written .exe.new file.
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
        if manual {
            show_error_box(&format!(
                "Không thể thay thế file tự động (thiếu quyền ghi hoặc file đang bị khóa).\nBạn hãy tải bản {} trực tiếp tại:\n{}",
                remote_tag, download_url
            ));
        }
        return false;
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
        if manual {
            show_error_box(&format!(
                "Không thể hoàn tất ghi đè file mới (file có thể đang bị phần mềm diệt virus giữ).\nBạn hãy tải bản {} trực tiếp tại:\n{}",
                remote_tag, download_url
            ));
        }
        return false;
    }

    // Launch the newly updated executable (--updated bypasses single-instance mutex briefly while old process exits)
    let _ = Command::new(&current_exe)
        .arg("--updated")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();

    true
}

fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let pattern = format!("\"{}\"", key);
    let idx = json.find(&pattern)?;
    let after_key = &json[idx + pattern.len()..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    if !after_colon.starts_with('"') {
        return None;
    }
    let content = &after_colon[1..];
    let end_quote = content.find('"')?;
    Some(content[..end_quote].to_string())
}

fn extract_exe_download_url(json: &str) -> Option<String> {
    let key = "\"browser_download_url\"";
    let mut rest = json;
    while let Some(idx) = rest.find(key) {
        let after = &rest[idx + key.len()..];
        if let Some(colon) = after.find(':') {
            let val_part = after[colon + 1..].trim_start();
            if let Some(stripped) = val_part.strip_prefix('"') {
                if let Some(end_q) = stripped.find('"') {
                    let url = &stripped[..end_q];
                    if url.to_lowercase().ends_with(".exe") {
                        return Some(url.to_string());
                    }
                }
            }
        }
        rest = after;
    }
    None
}

fn show_info_box(msg: &str) {
    show_message_box(msg, false);
}

fn show_error_box(msg: &str) {
    show_message_box(msg, true);
}

fn show_message_box(msg: &str, is_error: bool) {
    use std::ptr::null_mut;
    use winapi::um::winuser::{
        MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_TOPMOST,
    };
    let wide_msg: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_title: Vec<u16> = "Leobog Hi75C Pro — Kuromi Edition\0"
        .encode_utf16()
        .collect();
    let icon = if is_error {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    unsafe {
        MessageBoxW(
            null_mut(),
            wide_msg.as_ptr(),
            wide_title.as_ptr(),
            MB_OK | icon | MB_TOPMOST,
        );
    }
}
