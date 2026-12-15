#![windows_subsystem = "windows"]

mod flyout;
mod hid;
mod icon;
mod kuromi;
mod updater;
mod widget;

use auto_launch::AutoLaunch;
use hid::{ConnectionKind, KeyboardReader};
use icon::create_battery_icon;
use std::collections::VecDeque;
use std::env;
use std::mem::zeroed;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, TrayIconBuilder,
};
use widget::{
    TaskbarWidget, WM_WIDGET_CHECK_UPDATE, WM_WIDGET_DEBUG, WM_WIDGET_QUIT, WM_WIDGET_REFRESH,
    WM_WIDGET_TOGGLE_AUTOSTART,
};
use winapi::um::winuser::{
    DispatchMessageW, GetMessageW, GetSystemMetrics, OpenDesktopW, PostQuitMessage,
    PostThreadMessageW, SetProcessDpiAwarenessContext, SetThreadDesktop, TranslateMessage, MSG,
    SM_CXSMICON, WM_APP,
};

const WM_UPDATE_BATTERY: u32 = WM_APP + 10;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *mut winapi::ctypes::c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut winapi::ctypes::c_void;
}

static LOG_BUF: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();

pub fn log(msg: &str) {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let line = format!("[{}] {}", ts, msg);

    let buf = LOG_BUF.get_or_init(|| Mutex::new(VecDeque::with_capacity(64)));
    if let Ok(mut guard) = buf.lock() {
        if guard.len() >= 60 {
            guard.pop_front();
        }
        guard.push_back(line.clone());
    }

    if env::var_os("HI75_DEBUG").is_none() {
        return;
    }
    use std::io::Write;
    let Ok(exe) = env::current_exe() else { return };
    let log_path = exe.with_file_name("debug.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
    {
        let _ = writeln!(f, "{}", line);
    }
}

fn recent_logs(max_lines: usize) -> String {
    let Some(buf) = LOG_BUF.get() else {
        return "(Chưa có log)".to_string();
    };
    let Ok(guard) = buf.lock() else {
        return "(Lỗi đọc log)".to_string();
    };
    let start = guard.len().saturating_sub(max_lines);
    guard.iter().skip(start).cloned().collect::<Vec<_>>().join("\n")
}

fn wrap_lines(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.lines() {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            if cur.is_empty() {
                cur.push_str(word);
            } else if cur.chars().count() + 1 + word.chars().count() <= max_chars {
                cur.push(' ');
                cur.push_str(word);
            } else {
                lines.push(cur);
                cur = word.to_string();
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    lines
}

fn build_debug_view() -> flyout::FlyoutView {
    let hid_summary = hid::diagnose_hid_summary();
    let logs_tail = recent_logs(6);
    let logs_full = recent_logs(60);

    if let Ok(exe) = env::current_exe() {
        let log_path = exe.with_file_name("debug.log");
        let content = format!(
            "=== Leobog Hi75C Pro v{} Diagnostics ===\n{}\n--- Recent Logs ---\n{}\n",
            updater::APP_VERSION,
            hid_summary,
            logs_full
        );
        let _ = std::fs::write(&log_path, &content);
    }

    let raw_log = format!(
        "Phiên bản: v{}\n\n{}\n--- Log gần nhất ---\n{}",
        updater::APP_VERSION,
        hid_summary,
        logs_full
    );
    let mut lines: Vec<String> = hid_summary.lines().map(|s| s.to_string()).collect();
    lines.push("--- Log gần nhất ---".to_string());
    lines.extend(logs_tail.lines().map(|s| s.to_string()));

    flyout::FlyoutView::Diagnostics {
        lines,
        raw_log,
        copied: false,
    }
}

fn format_tooltip(
    battery_opt: Option<u8>,
    is_charging: bool,
    mode: Option<ConnectionKind>,
) -> String {
    match (mode, battery_opt, is_charging) {
        (_, Some(pct), true) => format!("Leobog Hi75C Pro: {}% (Đang sạc ⚡ — Kuromi vui vẻ!)", pct),
        (_, Some(pct), false) if pct <= 20 => {
            format!("Leobog Hi75C Pro: {}% (Pin yếu rùi, cắm sạc cho Kuromi nhé! 🥺)", pct)
        }
        (_, Some(pct), false) => format!("Leobog Hi75C Pro: {}% (Đang dùng pin — Kuromi đang canh pin 💜)", pct),
        (Some(ConnectionKind::Wired), None, true) => {
            "Leobog Hi75C Pro: Đã cắm USB · Đang sạc ⚡".to_string()
        }
        (Some(ConnectionKind::Wired), None, false) => {
            "Leobog Hi75C Pro: Đã cắm USB · Không đọc được mức pin".to_string()
        }
        (_, None, true) => "Leobog Hi75C Pro: Đang sạc qua dây USB ⚡".to_string(),
        (_, None, false) => "Leobog Hi75C Pro: Đang ngủ Zzz / Chưa kết nối".to_string(),
    }
}

fn local_hhmm() -> String {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTime);
    }
    let mut st = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe {
        GetLocalTime(&mut st);
    }
    format!("{:02}:{:02}", st.hour, st.minute)
}

fn push_wireless_sample(buf: &mut VecDeque<u8>, pct: Option<u8>) -> Option<u8> {
    let val = pct?;
    if buf.len() >= 3 {
        buf.pop_front();
    }
    buf.push_back(val);
    let mut sorted: Vec<u8> = buf.iter().copied().collect();
    sorted.sort_unstable();
    Some(sorted[sorted.len() / 2])
}

fn ensure_installed_and_autostart() -> bool {
    let args: Vec<String> = env::args().collect();
    let explicit_install = args.iter().any(|a| a == "--install");
    let explicit_uninstall = args.iter().any(|a| a == "--uninstall");

    let Ok(current_exe) = env::current_exe() else {
        return false;
    };

    let Some(local_app_data) = env::var_os("LOCALAPPDATA") else {
        return false;
    };
    let install_dir = std::path::PathBuf::from(local_app_data).join("LeobogHi75Battery");
    let installed_exe = install_dir.join("Leobog-Hi75C-Pro-Battery.exe");

    if explicit_uninstall {
        if let Some(path_str) = installed_exe.to_str() {
            let auto = AutoLaunch::new(
                "Hi75BatteryMonitor",
                path_str,
                auto_launch::WindowsEnableMode::CurrentUser,
                &["--autostart"],
            );
            let _ = auto.disable();
        }
        return true;
    }

    // Never relocate the developer's own cargo target binary unless --install is explicitly passed
    let cur_str_lower = current_exe.to_string_lossy().to_lowercase();
    let is_dev_target = cur_str_lower.contains("\\target\\release\\")
        || cur_str_lower.contains("\\target\\debug\\");
    let already_in_install_dir = current_exe
        .parent()
        .map(|p| p.to_string_lossy().eq_ignore_ascii_case(&install_dir.to_string_lossy()))
        .unwrap_or(false);

    if explicit_install || (!is_dev_target && !already_in_install_dir) {
        let _ = std::fs::create_dir_all(&install_dir);

        // Tự động tắt bản cũ đang chạy (loại trừ chính PID hiện tại để không tự kill mình khi file tải về trùng tên)
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let pid_filter = format!("PID ne {}", std::process::id());
        let _ = std::process::Command::new("taskkill.exe")
            .args([
                "/F",
                "/IM",
                "Leobog-Hi75C-Pro-Battery.exe",
                "/FI",
                &pid_filter,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        std::thread::sleep(Duration::from_millis(250));

        let old_backup = installed_exe.with_extension("exe.old");
        let _ = std::fs::remove_file(&old_backup);
        if installed_exe.exists() {
            let _ = std::fs::rename(&installed_exe, &old_backup);
        }

        if std::fs::copy(&current_exe, &installed_exe).is_ok() {
            let _ = std::fs::remove_file(&old_backup);
            if let Some(path_str) = installed_exe.to_str() {
                let auto = AutoLaunch::new(
                    "Hi75BatteryMonitor",
                    path_str,
                    auto_launch::WindowsEnableMode::CurrentUser,
                    &["--autostart"],
                );
                let _ = auto.enable();
            }
            let _ = std::process::Command::new(&installed_exe)
                .arg("--updated")
                .spawn();
            return true;
        }
    }

    false
}

fn main() {
    if ensure_installed_and_autostart() {
        return;
    }

    let is_updated_restart = env::args().any(|a| a == "--updated");
    if is_updated_restart {
        thread::sleep(Duration::from_millis(800));
    }

    // Đảm bảo chỉ chạy duy nhất 1 tiến trình (tránh mở trùng khi click nhiều lần)
    unsafe {
        let mutex_name: Vec<u16> = "Local\\LeobogHi75CBatteryMonitorMutex\0"
            .encode_utf16()
            .collect();
        let mut acquired = false;
        let attempts = if is_updated_restart { 10 } else { 1 };
        for _ in 0..attempts {
            let h_mutex = CreateMutexW(null_mut(), 1, mutex_name.as_ptr());
            if !h_mutex.is_null() && winapi::um::errhandlingapi::GetLastError() != 183 {
                acquired = true;
                break;
            }
            thread::sleep(Duration::from_millis(300));
        }
        if !acquired {
            return;
        }
    }

    updater::cleanup_old_binary();

    log("hi75-battery starting...");

    std::panic::set_hook(Box::new(|info| {
        log(&format!("PANIC: {:?}", info));
    }));

    // 0. Đảm bảo thread kết nối tới interactive desktop "default" và bật PerMonitorV2 DPI awareness
    unsafe {
        // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4isize
        SetProcessDpiAwarenessContext(-4isize as _);
        let default_name: Vec<u16> = "default\0".encode_utf16().collect();
        let target_desk = OpenDesktopW(default_name.as_ptr(), 0, 0, 0x10000000);
        log(&format!("OpenDesktopW: {:?}", target_desk));
        if !target_desk.is_null() {
            let res = SetThreadDesktop(target_desk);
            log(&format!("SetThreadDesktop: {}", res));
        }
    }

    log("Step 1: getting main_thread_id");
    let main_thread_id = unsafe { winapi::um::processthreadsapi::GetCurrentThreadId() };

    log("Step 2: auto_launch");
    let current_exe = env::current_exe().expect("Lấy đường dẫn exe thất bại");
    let auto_launcher = AutoLaunch::new(
        "Hi75BatteryMonitor",
        current_exe.to_str().unwrap(),
        auto_launch::WindowsEnableMode::CurrentUser,
        &["--autostart"],
    );

    let is_auto_enabled = auto_launcher.is_enabled().unwrap_or(false);
    let autostart_enabled = Arc::new(AtomicBool::new(is_auto_enabled));

    log("Step 3: Creating TaskbarWidget...");
    let mut taskbar_widget = TaskbarWidget::new(main_thread_id, Arc::clone(&autostart_enabled));
    log(&format!("TaskbarWidget created: {}", taskbar_widget.is_some()));

    let mut tray_icon: Option<tray_icon::TrayIcon> = None;
    let mut refresh_id = None;
    let mut auto_launch_id = None;
    let mut quit_id = None;
    let mut auto_launch_item_opt: Option<CheckMenuItem> = None;

    if taskbar_widget.is_none() {
        log("Step 4: TaskbarWidget unavailable, falling back to TrayIcon...");
        let tray_menu = Menu::new();
        let refresh_item = MenuItem::new("Làm mới (Refresh)", true, None);
        let auto_launch_item =
            CheckMenuItem::new("Khởi động cùng Windows", true, is_auto_enabled, None);
        let quit_item = MenuItem::new("Thoát (Exit)", true, None);

        refresh_id = Some(refresh_item.id().clone());
        auto_launch_id = Some(auto_launch_item.id().clone());
        quit_id = Some(quit_item.id().clone());

        let _ = tray_menu.append(&refresh_item);
        let _ = tray_menu.append(&auto_launch_item);
        let _ = tray_menu.append(&PredefinedMenuItem::separator());
        let _ = tray_menu.append(&quit_item);
        auto_launch_item_opt = Some(auto_launch_item);

        let tray_icon_size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
        let raw_initial = create_battery_icon(None, false, tray_icon_size);
        let initial_icon = Icon::from_rgba(raw_initial, tray_icon_size, tray_icon_size)
            .expect("Khởi tạo Icon thất bại");

        tray_icon = TrayIconBuilder::new()
            .with_menu(Box::new(tray_menu))
            .with_tooltip("Leobog Hi75C Pro: Đang kết nối...")
            .with_icon(initial_icon)
            .build()
            .ok();
        log(&format!("Fallback TrayIcon built: {}", tray_icon.is_some()));
    }

    let (tx_refresh, rx_refresh) = channel::<()>();
    let (tx_battery, rx_battery) = channel::<(Option<u8>, bool, Option<ConnectionKind>)>();

    let is_running = Arc::new(AtomicBool::new(true));
    let is_running_worker = Arc::clone(&is_running);

    // 4. Background Worker định kỳ lấy % pin từ phím (tự chuyển đổi giữa USB-C dây & 2.4G)
    thread::spawn(move || {
        let mut reader: Option<KeyboardReader> = None;
        let mut misses = 0;
        let mut wireless_samples: VecDeque<u8> = VecDeque::with_capacity(3);

        while is_running_worker.load(Ordering::SeqCst) {
            if reader.is_none() {
                reader = KeyboardReader::open();
                log(&format!(
                    "Worker: KeyboardReader::open() = {:?}",
                    reader.as_ref().map(|r| r.kind())
                ));
            } else if let Some(r) = &reader {
                if r.kind() == ConnectionKind::Wireless && KeyboardReader::is_wired_present() {
                    log("Worker: Wired USB detected, switching from Wireless to Wired...");
                    reader = KeyboardReader::open();
                    wireless_samples.clear();
                    misses = 0;
                }
            }

            if let Some(r) = &reader {
                match r.query_battery() {
                    Some(reading) => {
                        log(&format!(
                            "Worker: query_battery OK ({:?}): {:?}%, charging={}",
                            reading.mode, reading.percentage, reading.charging
                        ));
                        misses = 0;
                        let pct = match reading.mode {
                            ConnectionKind::Wireless => {
                                push_wireless_sample(&mut wireless_samples, reading.percentage)
                            }
                            ConnectionKind::Wired => {
                                wireless_samples.clear();
                                reading.percentage
                            }
                        };
                        let _ = tx_battery.send((pct, reading.charging, Some(reading.mode)));
                        unsafe {
                            PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
                        }
                    }
                    None => {
                        let was_wired = r.kind() == ConnectionKind::Wired;
                        misses += 1;
                        log(&format!("Worker: query_battery None (misses: {})", misses));
                        if was_wired {
                            // Cable unplugged: drop wired handle and immediately check 2.4G dongle
                            reader = KeyboardReader::open();
                            if let Some(new_r) = &reader {
                                if let Some(reading) = new_r.query_battery() {
                                    misses = 0;
                                    let pct = match reading.mode {
                                        ConnectionKind::Wireless => push_wireless_sample(
                                            &mut wireless_samples,
                                            reading.percentage,
                                        ),
                                        ConnectionKind::Wired => reading.percentage,
                                    };
                                    let _ = tx_battery.send((
                                        pct,
                                        reading.charging,
                                        Some(reading.mode),
                                    ));
                                    unsafe {
                                        PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
                                    }
                                    let _ = rx_refresh.recv_timeout(Duration::from_secs(crate::icon::get_poll_interval_sec() as u64));
                                    continue;
                                }
                            }
                        }
                        if misses >= 4 || reader.is_none() {
                            reader = None;
                            wireless_samples.clear();
                            let _ = tx_battery.send((None, false, None));
                            unsafe {
                                PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
                            }
                        }
                    }
                }
            } else {
                log("Worker: reader is None");
                wireless_samples.clear();
                let _ = tx_battery.send((None, false, None));
                unsafe {
                    PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
                }
            }

            // Polling chu kỳ 30 giây hoặc thức dậy ngay nếu người dùng ấn Làm mới
            let _ = rx_refresh.recv_timeout(Duration::from_secs(crate::icon::get_poll_interval_sec() as u64));
        }
    });

    let (tx_menu, rx_menu) = channel::<MenuEvent>();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = tx_menu.send(event);
        unsafe {
            PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
        }
    }));

    let toggle_autostart = || {
        let current = auto_launcher.is_enabled().unwrap_or(false);
        let new_state = !current;
        if new_state {
            let _ = auto_launcher.enable();
        } else {
            let _ = auto_launcher.disable();
        }
        autostart_enabled.store(new_state, Ordering::SeqCst);
        if let Some(ref item) = auto_launch_item_opt {
            item.set_checked(new_state);
        }
    };

    // 5. Background Auto-Updater: kiểm tra bản mới trên GitHub khi khởi động (sau 5s) và định kỳ mỗi 4 tiếng
    let is_running_updater = Arc::clone(&is_running);
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(5));
        while is_running_updater.load(Ordering::SeqCst) {
            if updater::check_and_apply_update(false) {
                unsafe {
                    PostThreadMessageW(main_thread_id, WM_WIDGET_QUIT, 0, 0);
                }
                return;
            }
            thread::sleep(Duration::from_secs(4 * 3600));
        }
    });

    log("Entering GetMessageW loop...");
    unsafe {
        let mut msg: MSG = zeroed();
        let mut last_known_pct: Option<u8> = None;
        let mut last_known_time: Option<String> = None;
        let mut history: Vec<u8> = Vec::new();
        let (tx_flyout_view, rx_flyout_view) = channel::<flyout::FlyoutView>();

        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.hwnd.is_null() {
                match msg.message {
                    WM_WIDGET_REFRESH => {
                        let _ = tx_refresh.send(());
                    }
                    WM_WIDGET_TOGGLE_AUTOSTART => {
                        toggle_autostart();
                    }
                    WM_WIDGET_CHECK_UPDATE => {
                        let tx_v = tx_flyout_view.clone();
                        thread::spawn(move || {
                            match updater::check_and_apply_update_outcome(true) {
                                updater::UpdateOutcome::Applied => {
                                    PostThreadMessageW(main_thread_id, WM_WIDGET_QUIT, 0, 0);
                                }
                                updater::UpdateOutcome::UpToDate(v) => {
                                    let _ = tx_v.send(flyout::FlyoutView::Notice {
                                        title: "Đã là bản mới nhất".to_string(),
                                        lines: vec![format!("Bạn đang dùng phiên bản v{}!", v)],
                                        is_error: false,
                                        url: None,
                                    });
                                    PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
                                }
                                updater::UpdateOutcome::Busy => {
                                    let _ = tx_v.send(flyout::FlyoutView::Notice {
                                        title: "Đang kiểm tra...".to_string(),
                                        lines: vec!["Đang tải bản cập nhật, vui lòng đợi.".to_string()],
                                        is_error: false,
                                        url: None,
                                    });
                                    PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
                                }
                                updater::UpdateOutcome::Error { msg, url } => {
                                    let _ = tx_v.send(flyout::FlyoutView::Notice {
                                        title: "Lỗi cập nhật".to_string(),
                                        lines: wrap_lines(&msg, 42),
                                        is_error: true,
                                        url,
                                    });
                                    PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
                                }
                            }
                        });
                    }
                    WM_WIDGET_DEBUG => {
                        let tx_v = tx_flyout_view.clone();
                        thread::spawn(move || {
                            let _ = tx_v.send(build_debug_view());
                            PostThreadMessageW(main_thread_id, WM_UPDATE_BATTERY, 0, 0);
                        });
                    }
                    WM_WIDGET_QUIT => {
                        log("User clicked Quit from widget, posting WM_QUIT");
                        PostQuitMessage(0);
                    }
                    _ => {}
                }
            }

            while let Ok(view) = rx_flyout_view.try_recv() {
                if let Some(ref w) = taskbar_widget {
                    w.set_flyout_view(view);
                }
            }

            // Xử lý sự kiện click menu chuột phải trên fallback tray icon (nếu có)
            while let Ok(event) = rx_menu.try_recv() {
                if auto_launch_id.as_ref() == Some(&event.id) {
                    toggle_autostart();
                } else if refresh_id.as_ref() == Some(&event.id) {
                    let _ = tx_refresh.send(());
                } else if quit_id.as_ref() == Some(&event.id) {
                    log("User clicked Quit, posting WM_QUIT");
                    PostQuitMessage(0);
                    break;
                }
            }

            // Xử lý cập nhật pin từ background worker
            while let Ok((battery_opt, is_charging, mode)) = rx_battery.try_recv() {
                log(&format!(
                    "Main: Updating indicator, mode={:?}, battery={:?}, charging={}",
                    mode, battery_opt, is_charging
                ));
                if let Some(pct) = battery_opt {
                    last_known_pct = Some(pct);
                    last_known_time = Some(local_hhmm());
                    if history.last().copied() != Some(pct) || history.is_empty() {
                        if history.len() >= 16 {
                            history.remove(0);
                        }
                        history.push(pct);
                    }
                }
                let tooltip = format_tooltip(battery_opt, is_charging, mode);

                if let Some(ref tray) = tray_icon {
                    let icon_sz = GetSystemMetrics(SM_CXSMICON).max(16) as u32;
                    let raw_icon = create_battery_icon(battery_opt, is_charging, icon_sz);
                    if let Ok(icon) = Icon::from_rgba(raw_icon, icon_sz, icon_sz) {
                        let set_res = tray.set_icon(Some(icon));
                        let tip_res = tray.set_tooltip(Some(tooltip.clone()));
                        log(&format!("Main: set_icon={:?}, set_tooltip={:?}", set_res, tip_res));
                    }
                }

                if let Some(ref mut w) = taskbar_widget {
                    w.update(
                        battery_opt,
                        is_charging,
                        mode,
                        last_known_pct,
                        last_known_time.clone(),
                        history.clone(),
                        &tooltip,
                    );
                }
            }

            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        log("Exited GetMessageW loop!");
    }

    drop(taskbar_widget);
    is_running.store(false, Ordering::SeqCst);
    log("hi75-battery finished cleanly.");
}
