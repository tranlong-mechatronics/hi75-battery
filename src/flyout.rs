use crate::hid::ConnectionKind;
use crate::icon::{get_font_db, get_theme_mode, is_light_theme, set_theme_mode, ThemeMode};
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
    CloseClipboard, CreateWindowExW, DefWindowProcW, EmptyClipboard, GetDC, GetDpiForWindow,
    GetMonitorInfoW, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, KillTimer, LoadCursorW,
    MonitorFromWindow, OpenClipboard, PostThreadMessageW, RegisterClassExW, ReleaseDC,
    SetClipboardData, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TrackMouseEvent, UpdateLayeredWindow, CREATESTRUCTW, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, TME_LEAVE, TRACKMOUSEEVENT, ULW_ALPHA, VK_ESCAPE,
    WA_INACTIVE, WM_ACTIVATE, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSELEAVE, WM_MOUSEMOVE, WM_NCCREATE,
    WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const TIMER_BG_ID: usize = 2;
const TIMER_FX_ID: usize = 3;
const REFRESH_FX_FRAMES: u16 = 26;

const FLYOUT_W: f32 = 316.0;
const FLYOUT_H: f32 = 404.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FlyoutAction {
    ThemeAuto,
    ThemeLight,
    ThemeDark,
    ToggleKuromi,
    ToggleAutostart,
    Refresh,
    CheckUpdate,
    Debug,
    Quit,
    Back,
    CopyLog,
    OpenUrl,
}

#[derive(Clone)]
pub enum FlyoutView {
    Main,
    Diagnostics {
        lines: Vec<String>,
        raw_log: String,
        copied: bool,
    },
    Notice {
        title: String,
        lines: Vec<String>,
        is_error: bool,
        url: Option<String>,
    },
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

const MAIN_HITS: [HitRect; 9] = [
    HitRect { x: 108.0, y: 230.0, w: 64.0, h: 26.0, action: FlyoutAction::ThemeAuto },
    HitRect { x: 172.0, y: 230.0, w: 64.0, h: 26.0, action: FlyoutAction::ThemeLight },
    HitRect { x: 236.0, y: 230.0, w: 64.0, h: 26.0, action: FlyoutAction::ThemeDark },
    HitRect { x: 16.0, y: 270.0, w: 138.0, h: 36.0, action: FlyoutAction::ToggleKuromi },
    HitRect { x: 162.0, y: 270.0, w: 138.0, h: 36.0, action: FlyoutAction::ToggleAutostart },
    HitRect { x: 16.0, y: 314.0, w: 138.0, h: 32.0, action: FlyoutAction::Refresh },
    HitRect { x: 162.0, y: 314.0, w: 138.0, h: 32.0, action: FlyoutAction::CheckUpdate },
    HitRect { x: 16.0, y: 354.0, w: 138.0, h: 32.0, action: FlyoutAction::Debug },
    HitRect { x: 162.0, y: 354.0, w: 138.0, h: 32.0, action: FlyoutAction::Quit },
];

const SUB_HITS_TWO: [HitRect; 2] = [
    HitRect { x: 16.0, y: 354.0, w: 138.0, h: 32.0, action: FlyoutAction::Back },
    HitRect { x: 162.0, y: 354.0, w: 138.0, h: 32.0, action: FlyoutAction::CopyLog },
];

const SUB_HITS_URL: [HitRect; 2] = [
    HitRect { x: 16.0, y: 354.0, w: 138.0, h: 32.0, action: FlyoutAction::Back },
    HitRect { x: 162.0, y: 354.0, w: 138.0, h: 32.0, action: FlyoutAction::OpenUrl },
];

const SUB_HITS_BACK_ONLY: [HitRect; 1] = [
    HitRect { x: 16.0, y: 354.0, w: 284.0, h: 32.0, action: FlyoutAction::Back },
];

struct FlyoutState {
    hwnd: HWND,
    main_thread_id: u32,
    widget_hwnd: HWND,
    snapshot: FlyoutSnapshot,
    view: FlyoutView,
    hovered: Option<FlyoutAction>,
    tracking_leave: bool,
    scale: f32,
    width_px: i32,
    height_px: i32,
    bg_tick: u32,
    refresh_fx_left: u16,
    cached_svg: String,
    cached_bgra: Vec<u8>,
    cached_w: u32,
    cached_h: u32,
    on_toggle_kuromi: Option<Box<dyn FnMut()>>,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn copy_to_clipboard(text: &str) -> bool {
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        let hmem = winapi::um::winbase::GlobalAlloc(0x0002, bytes);
        if hmem.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = winapi::um::winbase::GlobalLock(hmem);
        if !ptr.is_null() {
            copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, bytes);
            winapi::um::winbase::GlobalUnlock(hmem);
            SetClipboardData(13, hmem); // CF_UNICODETEXT = 13
        }
        CloseClipboard();
        true
    }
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
            view: FlyoutView::Main,
            hovered: None,
            tracking_leave: false,
            scale: 1.0,
            width_px: FLYOUT_W as i32,
            height_px: FLYOUT_H as i32,
            bg_tick: 0,
            refresh_fx_left: 0,
            cached_svg: String::new(),
            cached_bgra: Vec::new(),
            cached_w: 0,
            cached_h: 0,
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
        if IsWindowVisible(flyout_hwnd) != 0 && matches!(state.view, FlyoutView::Main) {
            render_flyout(state);
        }
    }
}

pub unsafe fn set_flyout_view(flyout_hwnd: HWND, view: FlyoutView) {
    if flyout_hwnd.is_null() {
        return;
    }
    unsafe {
        let ptr = GetWindowLongPtrW(flyout_hwnd, GWLP_USERDATA) as *mut FlyoutState;
        if ptr.is_null() {
            return;
        }
        let state = &mut *ptr;
        state.view = view;
        state.hovered = None;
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
        state.view = FlyoutView::Main;
        state.hovered = None;

        if IsWindowVisible(flyout_hwnd) != 0 {
            KillTimer(flyout_hwnd, TIMER_BG_ID);
            KillTimer(flyout_hwnd, TIMER_FX_ID);
            ShowWindow(flyout_hwnd, SW_HIDE);
            return;
        }
        SetTimer(flyout_hwnd, TIMER_BG_ID, 16, None);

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

unsafe fn render_flyout(state: &mut FlyoutState) {
    let scale = state.scale.max(1.0);
    let width_px = state.width_px.max(1) as u32;
    let height_px = state.height_px.max(1) as u32;
    let svg = build_flyout_svg(&state.snapshot, &state.view, state.hovered);

    if state.cached_svg != svg || state.cached_w != width_px || state.cached_h != height_px {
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

        let mut base = Vec::with_capacity((width_px * height_px * 4) as usize);
        for px in pixmap.pixels() {
            base.push(px.blue());
            base.push(px.green());
            base.push(px.red());
            base.push(px.alpha());
        }
        state.cached_svg = svg;
        state.cached_bgra = base;
        state.cached_w = width_px;
        state.cached_h = height_px;
    }

    let mut bgra = state.cached_bgra.clone();

    if matches!(state.view, FlyoutView::Main) {
        crate::pixel_fx::blit_kuromi_bg_bgra(
            &mut bgra,
            width_px,
            height_px,
            get_kuromi_hero(),
            FLYOUT_W,
            FLYOUT_H,
            scale,
            state.bg_tick,
            is_light_theme(),
        );
        if state.refresh_fx_left > 0 {
            let progress = 1.0 - (state.refresh_fx_left as f32 / REFRESH_FX_FRAMES as f32);
            let mut decode_out = vec![0u8; bgra.len()];
            crate::pixel_fx::render_zeron_decode_bgra(
                &bgra,
                &mut decode_out,
                width_px,
                height_px,
                scale,
                progress,
                85.0,
                330.0,
                is_light_theme(),
            );
            bgra = decode_out;
        }
    } else if matches!(state.view, FlyoutView::Notice { .. }) {
        blit_kuromi_hero_bgra(&mut bgra, width_px, height_px, scale);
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

fn get_kuromi_hero() -> &'static image::RgbaImage {
    static HERO: std::sync::OnceLock<image::RgbaImage> = std::sync::OnceLock::new();
    HERO.get_or_init(|| {
        image::load_from_memory(include_bytes!("../assets/kuromi_hero.png"))
            .expect("Failed to decode kuromi_hero.png")
            .into_rgba8()
    })
}

fn blit_kuromi_hero_bgra(canvas: &mut [u8], canvas_w: u32, canvas_h: u32, scale: f32) {
    let src = get_kuromi_hero();
    let target_h = (92.0 * scale).round().max(1.0) as u32;
    let target_w = ((src.width() as f32 / src.height().max(1) as f32) * target_h as f32)
        .round()
        .max(1.0) as u32;
    let resized = image::imageops::resize(
        src,
        target_w,
        target_h,
        image::imageops::FilterType::Lanczos3,
    );
    let dst_x = ((FLYOUT_W * scale) as i32 - target_w as i32) / 2;
    let dst_y = (78.0 * scale).round() as i32;

    for sy in 0..target_h as i32 {
        let cy = dst_y + sy;
        if cy < 0 || cy >= canvas_h as i32 {
            continue;
        }
        for sx in 0..target_w as i32 {
            let cx = dst_x + sx;
            if cx < 0 || cx >= canvas_w as i32 {
                continue;
            }
            let p = resized.get_pixel(sx as u32, sy as u32);
            let sa = p[3] as u32;
            if sa == 0 {
                continue;
            }
            let sr = (p[0] as u32 * sa + 127) / 255;
            let sg = (p[1] as u32 * sa + 127) / 255;
            let sb = (p[2] as u32 * sa + 127) / 255;

            let idx = ((cy as u32 * canvas_w + cx as u32) * 4) as usize;
            let db = canvas[idx] as u32;
            let dg = canvas[idx + 1] as u32;
            let dr = canvas[idx + 2] as u32;
            let da = canvas[idx + 3] as u32;

            let inv_sa = 255 - sa;
            canvas[idx] = (sb + (db * inv_sa + 127) / 255).min(255) as u8;
            canvas[idx + 1] = (sg + (dg * inv_sa + 127) / 255).min(255) as u8;
            canvas[idx + 2] = (sr + (dr * inv_sa + 127) / 255).min(255) as u8;
            canvas[idx + 3] = (sa + (da * inv_sa + 127) / 255).min(255) as u8;
        }
    }
}

fn build_flyout_svg(
    s: &FlyoutSnapshot,
    view: &FlyoutView,
    hovered: Option<FlyoutAction>,
) -> String {
    let light = is_light_theme();
    let theme_mode = get_theme_mode();

    // Zeron Design System tokens (from apps/zgx/ui/ds/themes/zeron-dark.json & zeron-light.json)
    let (
        bg_top,
        bg_bot,
        border,
        card_fill,
        card_border,
        text_pri,
        text_sec,
        text_ter,
        btn_bg,
        btn_hover,
        accent,
        sw_track,
        sw_on,
        seg_track,
        seg_thumb,
        seg_ring,
        well_bg,
    ) = if light {
        (
            "rgba(252,252,253,0.96)", // surface.overlay
            "rgba(243,243,245,0.96)", // glass.tint
            "rgba(0,0,0,0.14)",       // border
            "rgba(255,255,255,0.78)", // surface.raised
            "rgba(0,0,0,0.09)",       // border.subtle
            "#1b1b1d",                // text.primary
            "rgba(27,27,29,0.64)",    // text.secondary
            "rgba(27,27,29,0.45)",    // text.tertiary
            "rgba(0,0,0,0.05)",       // zeron.secondary.bg
            "rgba(0,0,0,0.08)",       // zeron.secondary.hover
            "#7a55c4",                // accent
            "rgba(0,0,0,0.09)",       // zeron.switch.track
            "rgba(122,85,196,0.82)",  // zeron.switch.on
            "rgba(0,0,0,0.05)",       // surface.sunken
            "rgba(255,255,255,0.92)", // zeron.selected.bg
            "rgba(0,0,0,0.14)",       // zeron.selected.ring
            "rgba(0,0,0,0.07)",       // well
        )
    } else {
        (
            "rgba(27,27,30,0.94)",    // surface.overlay
            "rgba(13,13,13,0.96)",    // glass.tint
            "rgba(255,255,255,0.10)", // border
            "rgba(255,255,255,0.06)", // surface.raised
            "rgba(255,255,255,0.05)", // border.subtle
            "#ededef",                // text.primary
            "rgba(237,237,239,0.60)", // text.secondary
            "rgba(237,237,239,0.42)", // text.tertiary
            "rgba(255,255,255,0.08)", // zeron.secondary.bg
            "rgba(255,255,255,0.12)", // zeron.secondary.hover
            "#9277b0",                // accent
            "rgba(255,255,255,0.14)", // zeron.switch.track
            "rgba(146,119,176,0.78)", // zeron.switch.on
            "rgba(255,255,255,0.04)", // surface.base
            "rgba(255,255,255,0.12)", // zeron.selected.bg
            "rgba(255,255,255,0.08)", // zeron.selected.ring
            "rgba(255,255,255,0.09)", // well
        )
    };

    // Zeron Badge tones (zeron.tone.{success|info|warning})
    let (mode_label, mode_bg, mode_edge, mode_fg) = match (s.mode, light) {
        (Some(ConnectionKind::Wireless), true) => (
            "2.4G Wireless",
            "rgba(16,185,129,0.10)",
            "rgba(5,150,105,0.26)",
            "#047857",
        ),
        (Some(ConnectionKind::Wireless), false) => (
            "2.4G Wireless",
            "rgba(52,211,153,0.14)",
            "rgba(52,211,153,0.30)",
            "#6ee7b7",
        ),
        (Some(ConnectionKind::Wired), true) => (
            "USB-C Dây",
            "rgba(59,130,246,0.10)",
            "rgba(37,99,235,0.26)",
            "#1d4ed8",
        ),
        (Some(ConnectionKind::Wired), false) => (
            "USB-C Dây",
            "rgba(96,165,250,0.14)",
            "rgba(96,165,250,0.30)",
            "#93c5fd",
        ),
        (None, true) => (
            "Chưa kết nối",
            "rgba(0,0,0,0.05)",
            "rgba(0,0,0,0.12)",
            "rgba(27,27,29,0.64)",
        ),
        (None, false) => (
            "Chưa kết nối",
            "rgba(255,255,255,0.06)",
            "rgba(255,255,255,0.12)",
            "rgba(237,237,239,0.60)",
        ),
    };

    let (accent_a, accent_b) = if s.charging {
        (accent, if light { "#5b43e8" } else { "#c084fc" })
    } else if let Some(p) = s.battery {
        if p <= 20 {
            if light { ("#dc2626", "#ef4444") } else { ("#f87171", "#fb7185") }
        } else if p <= 50 {
            if light { ("#d97706", "#f59e0b") } else { ("#facc15", "#fbbf24") }
        } else {
            if light { ("#15803d", "#22c55e") } else { ("#34d399", "#10b981") }
        }
    } else {
        (text_ter, text_ter)
    };

    let render_btn = |hr: &HitRect, label: &str, danger: bool| -> String {
        let is_hov = hovered == Some(hr.action);
        let (bg, stroke, fg) = if danger {
            let b = if is_hov {
                if light { "rgba(220,38,38,0.16)" } else { "rgba(248,113,113,0.22)" }
            } else {
                if light { "rgba(220,38,38,0.09)" } else { "rgba(248,113,113,0.13)" }
            };
            let s = if light { "rgba(220,38,38,0.24)" } else { "rgba(248,113,113,0.28)" };
            let f = if light { "#dc2626" } else { "#fca5a5" };
            (b, s, f)
        } else {
            let b = if is_hov { btn_hover } else { btn_bg };
            (b, card_border, text_pri)
        };
        format!(
            r##"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="8" fill="{bg}" stroke="{stroke}" stroke-width="1" />
               <text x="{cx:.1}" y="{cy:.1}" text-anchor="middle" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11.5" font-weight="600" fill="{fg}">{label}</text>"##,
            x = hr.x,
            y = hr.y,
            w = hr.w,
            h = hr.h,
            bg = bg,
            stroke = stroke,
            cx = hr.x + hr.w / 2.0,
            cy = hr.y + 20.0,
            fg = fg,
            label = xml_escape(label),
        )
    };

    let body_svg = match view {
        FlyoutView::Main => {
            let pct_str = match s.battery {
                Some(p) => format!("{}%", p),
                None => "--%".to_string(),
            };
            let status_line = match (s.mode, s.battery, s.charging) {
                (Some(ConnectionKind::Wired), Some(_), true) => "Đã cắm USB · Đang sạc",
                (Some(ConnectionKind::Wired), Some(_), false) => "Đã cắm USB · Pin ổn định",
                (Some(ConnectionKind::Wired), None, true) => "Đã cắm USB · Đang sạc",
                (Some(ConnectionKind::Wired), None, false) => "Đã cắm USB · Không đọc được %",
                (Some(ConnectionKind::Wireless), Some(_), true) => "2.4G · Đang sạc nguồn ngoài",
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
                format!(
                    r##"<polyline points="{}" fill="none" stroke="{}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />"##,
                    pts.join(" "),
                    accent
                )
            } else {
                format!(
                    r##"<line x1="28" y1="202" x2="288" y2="202" stroke="{}" stroke-width="1.2" stroke-dasharray="4 4" />"##,
                    card_border
                )
            };
            let hist_caption = if s.history.is_empty() {
                "Đang thu thập mẫu".to_string()
            } else {
                format!("{} mẫu gần nhất", s.history.len())
            };

            // Zeron Segmented Control (ds/segmented.luau: h=26, track radius.md=6, inset=2, thumb radius.sm=4)
            let seg_idx = match theme_mode {
                ThemeMode::Auto => 0,
                ThemeMode::Light => 1,
                ThemeMode::Dark => 2,
            };
            let thumb_x = 108.0 + 2.0 + (seg_idx as f32) * 64.0;
            let seg_label = |idx: usize, action: FlyoutAction, text: &str| -> String {
                let cx = 108.0 + (idx as f32) * 64.0 + 32.0;
                let chosen = seg_idx == idx;
                let is_hov = hovered == Some(action);
                let col = if chosen || is_hov { text_pri } else { text_sec };
                let wt = if chosen { "600" } else { "500" };
                format!(
                    r##"<text x="{cx:.1}" y="247" text-anchor="middle" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11" font-weight="{wt}" fill="{col}">{text}</text>"##,
                    cx = cx,
                    wt = wt,
                    col = col,
                    text = xml_escape(text),
                )
            };
            let theme_row = format!(
                r##"<text x="18" y="247" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11.5" font-weight="500" fill="{text_sec}">Giao diện</text>
                <rect x="108" y="230" width="192" height="26" rx="6" fill="{seg_track}" stroke="{card_border}" stroke-width="1" />
                <rect x="{thumb_x:.1}" y="232" width="60" height="22" rx="4" fill="{seg_thumb}" stroke="{seg_ring}" stroke-width="1" />
                {s0}{s1}{s2}"##,
                text_sec = text_sec,
                seg_track = seg_track,
                card_border = card_border,
                thumb_x = thumb_x,
                seg_thumb = seg_thumb,
                seg_ring = seg_ring,
                s0 = seg_label(0, FlyoutAction::ThemeAuto, "Tự động"),
                s1 = seg_label(1, FlyoutAction::ThemeLight, "Sáng"),
                s2 = seg_label(2, FlyoutAction::ThemeDark, "Tối"),
            );

            // Zeron Switch (ds/switch.luau: 40x24 track scaled compactly to 34x20 with 14px knob, 3px inset)
            let render_toggle = |hr: &HitRect, label: &str, on: bool| -> String {
                let bg = if hovered == Some(hr.action) { btn_hover } else { btn_bg };
                let sw_bg = if on { sw_on } else { sw_track };
                let knob_x = if on { hr.x + hr.w - 19.0 } else { hr.x + hr.w - 33.0 };
                format!(
                    r##"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="8" fill="{bg}" stroke="{cb}" stroke-width="1" />
                       <text x="{tx:.1}" y="{ty:.1}" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11.5" font-weight="500" fill="{tp}">{label}</text>
                       <rect x="{sx:.1}" y="{sy:.1}" width="34" height="20" rx="10" fill="{sw_bg}" />
                       <circle cx="{kx:.1}" cy="{ky:.1}" r="7" fill="#FFFFFF" />"##,
                    x = hr.x,
                    y = hr.y,
                    w = hr.w,
                    h = hr.h,
                    bg = bg,
                    cb = card_border,
                    tx = hr.x + 11.0,
                    ty = hr.y + 22.0,
                    tp = text_pri,
                    label = xml_escape(label),
                    sx = hr.x + hr.w - 43.0,
                    sy = hr.y + 8.0,
                    sw_bg = sw_bg,
                    kx = knob_x,
                    ky = hr.y + 18.0,
                )
            };

            format!(
                r##"<rect x="16" y="60" width="284" height="94" rx="12" fill="{card_fill}" stroke="{card_border}" stroke-width="1" />
                <text x="28" y="102" font-family="Geist, Segoe UI Variable Display, Segoe UI, sans-serif" font-size="30" font-weight="700" fill="{text_pri}">{pct_str}</text>
                <text x="108" y="88" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="12" font-weight="600" fill="{text_pri}">{status_line}</text>
                <text x="108" y="106" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="10.8" fill="{text_sec}">{sub_line}</text>
                <rect x="28" y="126" width="260" height="8" rx="4" fill="{well_bg}" />
                <rect x="28" y="126" width="{bar_fill_w:.1}" height="8" rx="4" fill="url(#barGrad)" />

                <rect x="16" y="162" width="284" height="60" rx="12" fill="{card_fill}" stroke="{card_border}" stroke-width="1" />
                <text x="28" y="180" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11" font-weight="600" fill="{text_pri}">Lịch sử mức pin</text>
                <text x="288" y="180" text-anchor="end" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="10.5" fill="{text_sec}">{hist_caption}</text>
                {spark_svg}
                {theme_row}
                {t0}
                {t1}
                {b0}
                {b1}
                {b2}
                {b3}"##,
                card_fill = card_fill,
                card_border = card_border,
                text_pri = text_pri,
                text_sec = text_sec,
                well_bg = well_bg,
                pct_str = pct_str,
                status_line = xml_escape(status_line),
                sub_line = xml_escape(&sub_line),
                bar_fill_w = bar_fill_w,
                hist_caption = xml_escape(&hist_caption),
                spark_svg = spark_svg,
                theme_row = theme_row,
                t0 = render_toggle(&MAIN_HITS[3], "Hiện Kuromi", s.show_kuromi),
                t1 = render_toggle(&MAIN_HITS[4], "Khởi động", s.autostart),
                b0 = render_btn(&MAIN_HITS[5], "Làm mới", false),
                b1 = render_btn(&MAIN_HITS[6], &format!("Cập nhật (v{})", crate::updater::APP_VERSION), false),
                b2 = render_btn(&MAIN_HITS[7], "Chẩn đoán & Log", false),
                b3 = render_btn(&MAIN_HITS[8], "Thoát", true),
            )
        }
        FlyoutView::Diagnostics { lines, copied, .. } => {
            let mut rows = String::new();
            for (idx, line) in lines.iter().take(15).enumerate() {
                let y = 96.0 + idx as f32 * 16.0;
                let trimmed: String = line.chars().take(46).collect();
                rows.push_str(&format!(
                    r##"<text x="26" y="{y:.1}" font-family="Geist Mono, Consolas, monospace" font-size="10" fill="{text_sec}">{txt}</text>"##,
                    y = y,
                    text_sec = text_sec,
                    txt = xml_escape(&trimmed),
                ));
            }
            let copy_lbl = if *copied { "Đã copy!" } else { "Copy Log" };
            format!(
                r##"<rect x="16" y="60" width="284" height="284" rx="12" fill="{card_fill}" stroke="{card_border}" stroke-width="1" />
                <text x="26" y="79" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="12" font-weight="700" fill="{text_pri}">Chẩn đoán kết nối &amp; Log</text>
                {rows}
                {b_back}
                {b_copy}"##,
                card_fill = card_fill,
                card_border = card_border,
                text_pri = text_pri,
                rows = rows,
                b_back = render_btn(&SUB_HITS_TWO[0], "Quay lại", false),
                b_copy = render_btn(&SUB_HITS_TWO[1], copy_lbl, false),
            )
        }
        FlyoutView::Notice { title, lines, is_error, url } => {
            let (title_col, halo_fill, halo_edge) = if *is_error {
                if light {
                    ("#dc2626", "rgba(220,38,38,0.08)", "rgba(220,38,38,0.22)")
                } else {
                    ("#f87171", "rgba(248,113,113,0.12)", "rgba(248,113,113,0.26)")
                }
            } else if light {
                (accent, "rgba(122,85,196,0.09)", "rgba(122,85,196,0.22)")
            } else {
                (accent, "rgba(146,119,176,0.14)", "rgba(146,119,176,0.28)")
            };
            let mut rows = String::new();
            for (idx, line) in lines.iter().take(4).enumerate() {
                let y = 218.0 + idx as f32 * 18.0;
                let trimmed: String = line.chars().take(42).collect();
                rows.push_str(&format!(
                    r##"<text x="158" y="{y:.1}" text-anchor="middle" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="11.8" fill="{text_sec}">{txt}</text>"##,
                    y = y,
                    text_sec = text_sec,
                    txt = xml_escape(&trimmed),
                ));
            }
            let footer = if url.is_some() {
                format!(
                    "{}\n{}",
                    render_btn(&SUB_HITS_URL[0], "Quay lại", false),
                    render_btn(&SUB_HITS_URL[1], "Mở link tải", false),
                )
            } else {
                render_btn(&SUB_HITS_BACK_ONLY[0], "Quay lại", false)
            };
            format!(
                r##"<rect x="16" y="60" width="284" height="284" rx="12" fill="{card_fill}" stroke="{card_border}" stroke-width="1" />
                <circle cx="158" cy="124" r="50" fill="{halo_fill}" stroke="{halo_edge}" stroke-width="1" />
                <text x="158" y="196" text-anchor="middle" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="14.5" font-weight="700" fill="{title_col}">{title}</text>
                {rows}
                <rect x="28" y="294" width="260" height="38" rx="8" fill="{well_bg}" stroke="{card_border}" stroke-width="1" />
                <text x="40" y="317" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="10.8" fill="{text_sec}">Phiên bản: v{ver}</text>
                <text x="276" y="317" text-anchor="end" font-family="Geist Mono, Consolas, monospace" font-size="10.5" fill="{text_ter}">GitHub Releases</text>
                {footer}"##,
                card_fill = card_fill,
                card_border = card_border,
                halo_fill = halo_fill,
                halo_edge = halo_edge,
                title_col = title_col,
                title = xml_escape(title),
                rows = rows,
                well_bg = well_bg,
                text_sec = text_sec,
                text_ter = text_ter,
                ver = crate::updater::APP_VERSION,
                footer = footer,
            )
        }
    };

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
            <rect x="1" y="1" width="{cw}" height="{ch}" rx="12" fill="url(#glassBg)" stroke="{border}" stroke-width="1.1" />
            <circle cx="22" cy="26" r="3.5" fill="{accent}" />
            <text x="31" y="30" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="13.5" font-weight="700" fill="{text_pri}">Leobog Hi75C Pro</text>
            <text x="18" y="46" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="10.8" fill="{text_sec}">Zeron Glass · v{ver}</text>
            <rect x="206" y="19" width="94" height="22" rx="6" fill="{mode_bg}" stroke="{mode_edge}" stroke-width="1" />
            <text x="253" y="33.5" text-anchor="middle" font-family="Geist, Segoe UI Variable Text, Segoe UI, sans-serif" font-size="10.5" font-weight="600" fill="{mode_fg}">{mode_label}</text>
            {body_svg}
        </svg>"##,
        w = FLYOUT_W,
        h = FLYOUT_H,
        cw = FLYOUT_W - 2.0,
        ch = FLYOUT_H - 2.0,
        bg_top = bg_top,
        bg_bot = bg_bot,
        border = border,
        accent = accent,
        text_pri = text_pri,
        text_sec = text_sec,
        ver = crate::updater::APP_VERSION,
        mode_bg = mode_bg,
        mode_edge = mode_edge,
        mode_fg = mode_fg,
        mode_label = mode_label,
        accent_a = accent_a,
        accent_b = accent_b,
        body_svg = body_svg,
    )
}

fn hit_test(state: &FlyoutState, lparam: LPARAM) -> Option<FlyoutAction> {
    let px = (lparam & 0xFFFF) as i16 as f32 / state.scale.max(1.0);
    let py = ((lparam >> 16) & 0xFFFF) as i16 as f32 / state.scale.max(1.0);
    let zones: &[HitRect] = match &state.view {
        FlyoutView::Main => &MAIN_HITS,
        FlyoutView::Diagnostics { .. } => &SUB_HITS_TWO,
        FlyoutView::Notice { url, .. } => {
            if url.is_some() {
                &SUB_HITS_URL
            } else {
                &SUB_HITS_BACK_ONLY
            }
        }
    };
    zones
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
                    KillTimer(hwnd, TIMER_BG_ID);
                    KillTimer(hwnd, TIMER_FX_ID);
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
                    KillTimer(hwnd, TIMER_BG_ID);
                    KillTimer(hwnd, TIMER_FX_ID);
                    ShowWindow(hwnd, SW_HIDE);
                }
                0
            }
            WM_TIMER => {
                if IsWindowVisible(hwnd) != 0 {
                    if wparam == TIMER_BG_ID && matches!(state.view, FlyoutView::Main) {
                        state.bg_tick = state.bg_tick.wrapping_add(1);
                        render_flyout(state);
                    } else if wparam == TIMER_FX_ID {
                        if state.refresh_fx_left > 0 {
                            state.refresh_fx_left -= 1;
                            render_flyout(state);
                        }
                        if state.refresh_fx_left == 0 {
                            KillTimer(hwnd, TIMER_FX_ID);
                        }
                    }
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
                        FlyoutAction::ThemeAuto => {
                            set_theme_mode(ThemeMode::Auto);
                            render_flyout(state);
                        }
                        FlyoutAction::ThemeLight => {
                            set_theme_mode(ThemeMode::Light);
                            render_flyout(state);
                        }
                        FlyoutAction::ThemeDark => {
                            set_theme_mode(ThemeMode::Dark);
                            render_flyout(state);
                        }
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
                            state.refresh_fx_left = REFRESH_FX_FRAMES;
                            SetTimer(hwnd, TIMER_FX_ID, 16, None);
                            render_flyout(state);
                            PostThreadMessageW(
                                state.main_thread_id,
                                crate::widget::WM_WIDGET_REFRESH,
                                0,
                                0,
                            );
                        }
                        FlyoutAction::CheckUpdate => {
                            state.view = FlyoutView::Notice {
                                title: "Kiểm tra cập nhật".to_string(),
                                lines: vec!["Đang kết nối GitHub...".to_string()],
                                is_error: false,
                                url: None,
                            };
                            state.hovered = None;
                            render_flyout(state);
                            PostThreadMessageW(
                                state.main_thread_id,
                                crate::widget::WM_WIDGET_CHECK_UPDATE,
                                0,
                                0,
                            );
                        }
                        FlyoutAction::Debug => {
                            state.view = FlyoutView::Notice {
                                title: "Chẩn đoán kết nối".to_string(),
                                lines: vec!["Đang quét thiết bị HID...".to_string()],
                                is_error: false,
                                url: None,
                            };
                            state.hovered = None;
                            render_flyout(state);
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
                        FlyoutAction::Back => {
                            state.view = FlyoutView::Main;
                            state.hovered = None;
                            render_flyout(state);
                        }
                        FlyoutAction::CopyLog => {
                            if let FlyoutView::Diagnostics { raw_log, copied, .. } = &mut state.view {
                                *copied = copy_to_clipboard(raw_log);
                                render_flyout(state);
                            }
                        }
                        FlyoutAction::OpenUrl => {
                            if let FlyoutView::Notice { url: Some(u), .. } = &state.view {
                                let wide_u = to_wide(u);
                                winapi::um::shellapi::ShellExecuteW(
                                    null_mut(),
                                    to_wide("open").as_ptr(),
                                    wide_u.as_ptr(),
                                    null_mut(),
                                    null_mut(),
                                    SW_SHOW,
                                );
                            }
                        }
                    }
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
