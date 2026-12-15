use crate::hid::ConnectionKind;
use crate::icon::{get_font_db, is_light_theme};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};
use std::mem::{size_of, zeroed};
use std::ptr::{copy_nonoverlapping, null_mut};
use winapi::shared::minwindef::{LPARAM, LRESULT, UINT, WPARAM};
use winapi::shared::windef::{HWND, POINT, RECT, SIZE};
use winapi::um::libloaderapi::GetModuleHandleW;
use winapi::um::wingdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
use winapi::um::winuser::{
    CreateWindowExW, DefWindowProcW, GetDC, GetDpiForWindow, GetMonitorInfoW, GetWindowLongPtrW,
    GetWindowRect, IsWindowVisible, LoadCursorW, MonitorFromWindow, PostThreadMessageW,
    RegisterClassExW, ReleaseDC, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TrackMouseEvent, UpdateLayeredWindow, CREATESTRUCTW, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, TME_LEAVE, TRACKMOUSEEVENT, ULW_ALPHA, VK_ESCAPE,
    WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSELEAVE, WM_MOUSEMOVE, WM_NCCREATE,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const FLYOUT_W: f32 = 316.0;
const FLYOUT_H: f32 = 360.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FlyoutAction {
    ToggleKuromi,
    ToggleAutostart,
    Refresh,
    CheckUpdate,
    Debug,
    Quit,
}

#[derive(Clone)]
pub struct FlyoutSnapshot {
    pub battery: Option<u8>,
    pub charging: bool,
    pub mode: Option<ConnectionKind>,
    pub last_known_pct: Option<u8>,
    pub last_known_time: Option<String>,
    pub history: Vec<u8>,
    pub show_kuromi: bool,
    pub autostart: bool,
}

struct HitRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    action: FlyoutAction,
}

const HIT_ZONES: [HitRect; 6] = [
    HitRect { x: 16.0, y: 236.0, w: 138.0, h: 34.0, action: FlyoutAction::ToggleKuromi },
    HitRect { x: 162.0, y: 236.0, w: 138.0, h: 34.0, action: FlyoutAction::ToggleAutostart },
    HitRect { x: 16.0, y: 278.0, w: 138.0, h: 32.0, action: FlyoutAction::Refresh },
    HitRect { x: 162.0, y: 278.0, w: 138.0, h: 32.0, action: FlyoutAction::CheckUpdate },
    HitRect { x: 16.0, y: 316.0, w: 138.0, h: 32.0, action: FlyoutAction::Debug },
    HitRect { x: 162.0, y: 316.0, w: 138.0, h: 32.0, action: FlyoutAction::Quit },
];

struct FlyoutState {
    hwnd: HWND,
    main_thread_id: u32,
    widget_hwnd: HWND,
    snapshot: FlyoutSnapshot,
    hovered: Option<FlyoutAction>,
    tracking_leave: bool,
    scale: f32,
    width_px: i32,
    height_px: i32,
    on_toggle_kuromi: Option<Box<dyn FnMut()>>,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn create_flyout(
    main_thread_id: u32,
    widget_hwnd: HWND,
    snapshot: FlyoutSnapshot,
    on_toggle_kuromi: Box<dyn FnMut()>,
) -> HWND {
    unsafe {
        let h_inst = GetModuleHandleW(null_mut());
        let cls_name = to_wide("Hi75LiquidGlassFlyoutClass");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as UINT,
            style: 0,
            lpfnWndProc: Some(flyout_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: h_inst,
            hIcon: null_mut(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null_mut(),
            lpszClassName: cls_name.as_ptr(),
            hIconSm: null_mut(),
        };
        RegisterClassExW(&wc);

        let state = Box::new(FlyoutState {
            hwnd: null_mut(),
            main_thread_id,
            widget_hwnd,
            snapshot,
            hovered: None,
            tracking_leave: false,
            scale: 1.0,
            width_px: FLYOUT_W as i32,
            height_px: FLYOUT_H as i32,
            on_toggle_kuromi: Some(on_toggle_kuromi),
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            cls_name.as_ptr(),
            to_wide("Leobog Hi75C Pro").as_ptr(),
            WS_POPUP,
            0,
            0,
            FLYOUT_W as i32,
            FLYOUT_H as i32,
            null_mut(),
            null_mut(),
            h_inst,
            state_ptr as *mut _,
        );
        if !hwnd.is_null() {
            (*state_ptr).hwnd = hwnd;
        } else {
            drop(Box::from_raw(state_ptr));
        }
        hwnd
    }
}

pub unsafe fn update_flyout_snapshot(flyout_hwnd: HWND, snapshot: FlyoutSnapshot) {
    if flyout_hwnd.is_null() {
        return;
    }
    unsafe {
        let ptr = GetWindowLongPtrW(flyout_hwnd, GWLP_USERDATA) as *mut FlyoutState;
        if ptr.is_null() {
            return;
        }
        let state = &mut *ptr;
        state.snapshot = snapshot;
        if IsWindowVisible(flyout_hwnd) != 0 {
            render_flyout(state);
        }
    }
}

pub unsafe fn toggle_flyout(flyout_hwnd: HWND, widget_hwnd: HWND, snapshot: FlyoutSnapshot) {
    if flyout_hwnd.is_null() {
        return;
    }
    unsafe {
        let ptr = GetWindowLongPtrW(flyout_hwnd, GWLP_USERDATA) as *mut FlyoutState;
        if ptr.is_null() {
            return;
        }
        let state = &mut *ptr;
        state.snapshot = snapshot;

        if IsWindowVisible(flyout_hwnd) != 0 {
            ShowWindow(flyout_hwnd, SW_HIDE);
            return;
        }

        let dpi = GetDpiForWindow(widget_hwnd);
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        state.scale = scale;
        state.width_px = (FLYOUT_W * scale).round() as i32;
        state.height_px = (FLYOUT_H * scale).round() as i32;

        let mut w_rc: RECT = zeroed();
        GetWindowRect(widget_hwnd, &mut w_rc);
        let mon = MonitorFromWindow(widget_hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);

        let margin = (8.0 * scale).round() as i32;
        let center_x = (w_rc.left + w_rc.right) / 2;
        let mut x = center_x - state.width_px / 2;
        if x + state.width_px > mi.rcWork.right - margin {
            x = mi.rcWork.right - margin - state.width_px;
        }
        if x < mi.rcWork.left + margin {
            x = mi.rcWork.left + margin;
        }
        let mut y = w_rc.top - state.height_px - margin;
        if y < mi.rcWork.top + margin {
            y = w_rc.bottom + margin;
        }

        render_flyout(state);
        SetWindowPos(
            flyout_hwnd,
            HWND_TOPMOST,
            x,
            y,
            state.width_px,
            state.height_px,
            SWP_SHOWWINDOW,
        );
        ShowWindow(flyout_hwnd, SW_SHOW);
        SetForegroundWindow(flyout_hwnd);
    }
}

unsafe fn render_flyout(state: &FlyoutState) {
    let scale = state.scale.max(1.0);
    let width_px = state.width_px.max(1) as u32;
    let height_px = state.height_px.max(1) as u32;
    let svg = build_flyout_svg(&state.snapshot, state.hovered);

    let mut opt = Options::default();
    opt.fontdb = get_font_db();
    opt.font_family = "Segoe UI Variable Text".to_string();

    let tree = match Tree::from_str(&svg, &opt) {
        Ok(t) => t,
        Err(e) => {
            crate::log(&format!("Flyout: SVG parse error: {:?}", e));
            return;
        }
    };
    let Some(mut pixmap) = Pixmap::new(width_px, height_px) else {
        return;
    };
    resvg::render(&tree, Transform::from_scale(scale, scale), &mut pixmap.as_mut());

    let mut bgra = Vec::with_capacity((width_px * height_px * 4) as usize);
    for px in pixmap.pixels() {
        bgra.push(px.blue());
        bgra.push(px.green());
        bgra.push(px.red());
        bgra.push(px.alpha());
    }

    unsafe {
        let screen_dc = GetDC(null_mut());
        let mem_dc = CreateCompatibleDC(screen_dc);
        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width_px as i32;
        bmi.bmiHeader.biHeight = -(height_px as i32);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut winapi::ctypes::c_void = null_mut();
        let hbitmap = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !hbitmap.is_null() && !bits.is_null() {
            copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
            let old = SelectObject(mem_dc, hbitmap as *mut _);
            let mut pt_src = POINT { x: 0, y: 0 };
            let mut sz = SIZE {
                cx: width_px as i32,
                cy: height_px as i32,
            };
            let mut blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA,
            };
            UpdateLayeredWindow(
                state.hwnd,
                screen_dc,
                null_mut(),
                &mut sz,
                mem_dc,
                &mut pt_src,
                0,
                &mut blend,
                ULW_ALPHA,
            );
            SelectObject(mem_dc, old);
            DeleteObject(hbitmap as *mut _);
        }
        DeleteDC(mem_dc);
        ReleaseDC(null_mut(), screen_dc);
    }
}

fn build_flyout_svg(s: &FlyoutSnapshot, hovered: Option<FlyoutAction>) -> String {
    let light = is_light_theme();
    let (bg_top, bg_bot, border, card_fill, card_border, text_pri, text_sec, btn_bg, btn_hover) =
        if light {
            (
                "rgba(248,249,252,0.94)",
                "rgba(238,241,247,0.94)",
                "rgba(15,23,42,0.12)",
                "rgba(255,255,255,0.84)",
                "rgba(15,23,42,0.08)",
                "#0F172A",
                "#64748B",
                "rgba(15,23,42,0.05)",
                "rgba(15,23,42,0.10)",
            )
        } else {
            (
                "rgba(24,24,30,0.93)",
                "rgba(16,16,21,0.95)",
                "rgba(255,255,255,0.14)",
                "rgba(255,255,255,0.055)",
                "rgba(255,255,255,0.09)",
                "#F8FAFC",
                "#94A3B8",
                "rgba(255,255,255,0.06)",
                "rgba(255,255,255,0.13)",
            )
        };

    let (mode_label, mode_bg, mode_fg) = match s.mode {
        Some(ConnectionKind::Wireless) => ("2.4G Wireless", "rgba(34,197,94,0.18)", "#4ADE80"),
        Some(ConnectionKind::Wired) => ("USB-C Dây", "rgba(56,189,248,0.18)", "#38BDF8"),
        None => ("Chưa kết nối", "rgba(148,163,184,0.18)", "#94A3B8"),
    };

    let pct_str = match s.battery {
        Some(p) => format!("{}%", p),
        None => "--%".to_string(),
    };

    let (accent_a, accent_b) = if s.charging {
        ("#C084FC", "#EC4899")
    } else if let Some(p) = s.battery {
        if p <= 20 {
            ("#FB7185", "#EF4444")
        } else if p <= 50 {
            ("#FBBF24", "#F59E0B")
        } else {
            ("#34D399", "#10B981")
        }
    } else {
        ("#64748B", "#475569")
    };

    let status_line = match (s.mode, s.battery, s.charging) {
        (Some(ConnectionKind::Wired), Some(_), true) => "Đã cắm USB · Đang sạc",
        (Some(ConnectionKind::Wired), Some(_), false) => "Đã cắm USB · Pin đầy / ổn định",
        (Some(ConnectionKind::Wired), None, true) => "Đã cắm USB · Đang sạc (chưa đọc %)",
        (Some(ConnectionKind::Wired), None, false) => "Đã cắm USB · Không đọc được %",
        (Some(ConnectionKind::Wireless), Some(_), true) => "2.4G · Đang sạc qua nguồn ngoài",
        (Some(ConnectionKind::Wireless), Some(_), false) => "Đang hoạt động bình thường",
        (Some(ConnectionKind::Wireless), None, _) => "2.4G · Chưa có phản hồi pin",
        (None, _, _) => "Bàn phím đang ngủ hoặc đã tắt",
    };

    let sub_line = if s.battery.is_none() {
        match (s.last_known_pct, &s.last_known_time) {
            (Some(p), Some(t)) => format!("Lần đọc cuối: {}% lúc {}", p, t),
            (Some(p), None) => format!("Lần đọc cuối: {}%", p),
            _ => "Chưa có dữ liệu pin trong phiên này".to_string(),
        }
    } else {
        match &s.last_known_time {
            Some(t) => format!("Cập nhật gần nhất: {}", t),
            None => "Đọc trực tiếp qua HID".to_string(),
        }
    };

    let bar_fill_w = match s.battery {
        Some(p) => (260.0 * (p.min(100) as f32 / 100.0)).max(8.0),
        None => 0.0,
    };

    // Sparkline (x=28..288, y=188..214)
    let spark_svg = if s.history.len() >= 2 {
        let count = s.history.len();
        let dx = 260.0 / (count - 1) as f32;
        let pts: Vec<String> = s
            .history
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let x = 28.0 + i as f32 * dx;
                let y = 212.0 - (v.min(100) as f32 / 100.0) * 24.0;
                format!("{:.1},{:.1}", x, y)
            })
            .collect();
        let poly = pts.join(" ");
        format!(
            r##"<polyline points="{}" fill="none" stroke="{}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />"##,
            poly, accent_a
        )
    } else {
        r##"<line x1="28" y1="202" x2="288" y2="202" stroke="rgba(148,163,184,0.28)" stroke-width="1.2" stroke-dasharray="4 4" />"##.to_string()
    };

    let hist_caption = if s.history.is_empty() {
        "Đang thu thập mẫu".to_string()
    } else {
        format!("{} mẫu gần nhất", s.history.len())
    };

    let render_toggle = |hr: &HitRect, label: &str, on: bool| -> String {
        let bg = if hovered == Some(hr.action) { btn_hover } else { btn_bg };
        let sw_bg = if on { accent_a } else { "rgba(148,163,184,0.35)" };
        let knob_x = if on { hr.x + hr.w - 20.0 } else { hr.x + hr.w - 32.0 };
        format!(
            r##"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="10" fill="{bg}" stroke="{cb}" stroke-width="1" />
               <text x="{tx:.1}" y="{ty:.1}" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11.5" font-weight="500" fill="{tp}">{label}</text>
               <rect x="{sx:.1}" y="{sy:.1}" width="26" height="14" rx="7" fill="{sw_bg}" />
               <circle cx="{kx:.1}" cy="{ky:.1}" r="5" fill="#FFFFFF" />"##,
            x = hr.x,
            y = hr.y,
            w = hr.w,
            h = hr.h,
            bg = bg,
            cb = card_border,
            tx = hr.x + 11.0,
            ty = hr.y + 21.0,
            tp = text_pri,
            label = label,
            sx = hr.x + hr.w - 38.0,
            sy = hr.y + 10.0,
            sw_bg = sw_bg,
            kx = knob_x,
            ky = hr.y + 17.0,
        )
    };

    let render_btn = |hr: &HitRect, label: &str, danger: bool| -> String {
        let is_hov = hovered == Some(hr.action);
        let bg = if is_hov && danger {
            "rgba(239,68,68,0.22)"
        } else if is_hov {
            btn_hover
        } else {
            btn_bg
        };
        let fg = if danger && is_hov { "#FCA5A5" } else if danger { "#F87171" } else { text_pri };
        format!(
            r##"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="10" fill="{bg}" stroke="{cb}" stroke-width="1" />
               <text x="{cx:.1}" y="{cy:.1}" text-anchor="middle" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11.8" font-weight="600" fill="{fg}">{label}</text>"##,
            x = hr.x,
            y = hr.y,
            w = hr.w,
            h = hr.h,
            bg = bg,
            cb = card_border,
            cx = hr.x + hr.w / 2.0,
            cy = hr.y + 20.0,
            fg = fg,
            label = label,
        )
    };

    let toggles = format!(
        "{}\n{}",
        render_toggle(&HIT_ZONES[0], "Hiện Kuromi", s.show_kuromi),
        render_toggle(&HIT_ZONES[1], "Khởi động Win", s.autostart),
    );
    let buttons = format!(
        "{}\n{}\n{}\n{}",
        render_btn(&HIT_ZONES[2], "Làm mới", false),
        render_btn(&HIT_ZONES[3], &format!("Cập nhật (v{})", crate::updater::APP_VERSION), false),
        render_btn(&HIT_ZONES[4], "Chẩn đoán &amp; Log", false),
        render_btn(&HIT_ZONES[5], "Thoát", true),
    );

    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">
            <defs>
                <linearGradient id="glassBg" x1="0%" y1="0%" x2="0%" y2="100%">
                    <stop offset="0%" stop-color="{bg_top}" />
                    <stop offset="100%" stop-color="{bg_bot}" />
                </linearGradient>
                <linearGradient id="barGrad" x1="0%" y1="0%" x2="100%" y2="0%">
                    <stop offset="0%" stop-color="{accent_a}" />
                    <stop offset="100%" stop-color="{accent_b}" />
                </linearGradient>
            </defs>
            <!-- Outer Liquid Glass card -->
            <rect x="1" y="1" width="{cw}" height="{ch}" rx="18" fill="url(#glassBg)" stroke="{border}" stroke-width="1.2" />

            <!-- Header -->
            <text x="18" y="31" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="14" font-weight="700" fill="{text_pri}">Leobog Hi75C Pro</text>
            <text x="18" y="47" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11" fill="{text_sec}">Kuromi Edition · v{ver}</text>
            <rect x="206" y="19" width="94" height="22" rx="11" fill="{mode_bg}" />
            <text x="253" y="33.5" text-anchor="middle" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="10.8" font-weight="600" fill="{mode_fg}">{mode_label}</text>

            <!-- Hero Battery Card -->
            <rect x="16" y="60" width="284" height="94" rx="12" fill="{card_fill}" stroke="{card_border}" stroke-width="1" />
            <text x="28" y="102" font-family="Segoe UI Variable Display, Segoe UI, sans-serif" font-size="30" font-weight="700" fill="{text_pri}">{pct_str}</text>
            <text x="108" y="88" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="12" font-weight="600" fill="{text_pri}">{status_line}</text>
            <text x="108" y="106" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="10.8" fill="{text_sec}">{sub_line}</text>

            <!-- Progress bar -->
            <rect x="28" y="126" width="260" height="10" rx="5" fill="rgba(148,163,184,0.22)" />
            <rect x="28" y="126" width="{bar_fill_w:.1}" height="10" rx="5" fill="url(#barGrad)" />

            <!-- History Sparkline Card -->
            <rect x="16" y="162" width="284" height="64" rx="12" fill="{card_fill}" stroke="{card_border}" stroke-width="1" />
            <text x="28" y="180" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11" font-weight="600" fill="{text_pri}">Lịch sử mức pin</text>
            <text x="288" y="180" text-anchor="end" font-family="Segoe UI Variable Text, Segoe UI, sans-serif" font-size="10.5" fill="{text_sec}">{hist_caption}</text>
            {spark_svg}

            {toggles}
            {buttons}
        </svg>"##,
        w = FLYOUT_W,
        h = FLYOUT_H,
        cw = FLYOUT_W - 2.0,
        ch = FLYOUT_H - 2.0,
        bg_top = bg_top,
        bg_bot = bg_bot,
        border = border,
        card_fill = card_fill,
        card_border = card_border,
        text_pri = text_pri,
        text_sec = text_sec,
        ver = crate::updater::APP_VERSION,
        mode_bg = mode_bg,
        mode_fg = mode_fg,
        mode_label = mode_label,
        pct_str = pct_str,
        status_line = status_line,
        sub_line = sub_line,
        bar_fill_w = bar_fill_w,
        accent_a = accent_a,
        accent_b = accent_b,
        hist_caption = hist_caption,
        spark_svg = spark_svg,
        toggles = toggles,
        buttons = buttons,
    )
}

fn hit_test(state: &FlyoutState, lparam: LPARAM) -> Option<FlyoutAction> {
    let px = (lparam & 0xFFFF) as i16 as f32 / state.scale.max(1.0);
    let py = ((lparam >> 16) & 0xFFFF) as i16 as f32 / state.scale.max(1.0);
    HIT_ZONES
        .iter()
        .find(|r| px >= r.x && px <= r.x + r.w && py >= r.y && py <= r.y + r.h)
        .map(|r| r.action)
}

unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FlyoutState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = &mut *ptr;

        match msg {
            WM_ACTIVATE => {
                if (wparam & 0xFFFF) as u32 == WA_INACTIVE as u32 {
                    ShowWindow(hwnd, SW_HIDE);
                    SetWindowPos(
                        state.widget_hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
                0
            }
            WM_KEYDOWN => {
                if wparam as i32 == VK_ESCAPE {
                    ShowWindow(hwnd, SW_HIDE);
                }
                0
            }
            WM_MOUSEMOVE => {
                if !state.tracking_leave {
                    state.tracking_leave = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                }
                let next_hover = hit_test(state, lparam);
                if next_hover != state.hovered {
                    state.hovered = next_hover;
                    render_flyout(state);
                }
                0
            }
            WM_MOUSELEAVE => {
                state.tracking_leave = false;
                if state.hovered.is_some() {
                    state.hovered = None;
                    render_flyout(state);
                }
                0
            }
            WM_LBUTTONUP => {
                if let Some(action) = hit_test(state, lparam) {
                    match action {
                        FlyoutAction::ToggleKuromi => {
                            state.snapshot.show_kuromi = !state.snapshot.show_kuromi;
                            if let Some(ref mut cb) = state.on_toggle_kuromi {
                                cb();
                            }
                            render_flyout(state);
                        }
                        FlyoutAction::ToggleAutostart => {
                            state.snapshot.autostart = !state.snapshot.autostart;
                            PostThreadMessageW(
                                state.main_thread_id,
                                crate::widget::WM_WIDGET_TOGGLE_AUTOSTART,
                                0,
                                0,
                            );
                            render_flyout(state);
                        }
                        FlyoutAction::Refresh => {
                            PostThreadMessageW(
                                state.main_thread_id,
                                crate::widget::WM_WIDGET_REFRESH,
                                0,
                                0,
                            );
                        }
                        FlyoutAction::CheckUpdate => {
                            ShowWindow(hwnd, SW_HIDE);
                            PostThreadMessageW(
                                state.main_thread_id,
                                crate::widget::WM_WIDGET_CHECK_UPDATE,
                                0,
                                0,
                            );
                        }
                        FlyoutAction::Debug => {
                            ShowWindow(hwnd, SW_HIDE);
                            PostThreadMessageW(
                                state.main_thread_id,
                                crate::widget::WM_WIDGET_DEBUG,
                                0,
                                0,
                            );
                        }
                        FlyoutAction::Quit => {
                            ShowWindow(hwnd, SW_HIDE);
                            PostThreadMessageW(
                                state.main_thread_id,
                                crate::widget::WM_WIDGET_QUIT,
                                0,
                                0,
                            );
                        }
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
