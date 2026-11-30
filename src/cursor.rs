//! 拖动光标: every bar, edge and handle dragged sideways (or up and down) shows the split cursor (←‖→, and its
//! up-down twin) that Office and browsers use for resizing columns, not Windows' plain ↔ / ↕.
//!
//! Windows has no such system cursor and GPUI maps all its resize styles to the plain arrows, so on Windows the
//! main window's procedure is wrapped: after GPUI answers WM_SETCURSOR, a plain ↔ / ↕ is swapped for ours, drawn
//! here at the system cursor size for the window's DPI. Moving the window's own edges keeps the system cursors
//! (Windows answers those, not GPUI).

/// The split cursor as straight-alpha BGRA, `size` × `size`, hot spot in the middle: two black bars with an
/// arrow out of each side, outlined in white. `vertical`: the up-down one (bars between rows).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn split_cursor(size: u32, vertical: bool) -> Vec<u8> {
    let s = size as f32 / 32.;
    let c = (size / 2) as f32;
    // shapes as offsets from the middle on a 32-pixel design, snapped to whole pixels the same way on both
    // sides so the two halves stay mirror images at every size
    let snap = |d: f32| c + d.signum() * (d.abs() * s).round();
    let pt = |x: f32, y: f32| if vertical { (snap(y), snap(x)) } else { (snap(x), snap(y)) };
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)];
    // compact like the Office / browser one: about 20 × 18 px of the 32, short arrows
    let shapes = [
        // the bars
        rect(-3., -8., -1., 8.),
        rect(1., -8., 3., 8.),
        // the arrows: a short shaft and a small head on each side
        rect(-6., -1., -3., 1.),
        rect(3., -1., 6., 1.),
        vec![pt(-9., 0.), pt(-6., -3.), pt(-6., 3.)],
        vec![pt(9., 0.), pt(6., -3.), pt(6., 3.)],
    ];
    let outline = (1.25 * s).max(1.);
    const N: u32 = 4; // samples per pixel side
    let mut out = vec![0u8; (size * size * 4) as usize];
    for py in 0..size {
        for px in 0..size {
            let (mut black, mut white) = (0u32, 0u32);
            for sy in 0..N {
                for sx in 0..N {
                    let x = px as f32 + (sx as f32 + 0.5) / N as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / N as f32;
                    let d = shapes.iter().map(|p| distance(p, x, y)).fold(f32::MAX, f32::min);
                    if d <= 0. {
                        black += 1;
                    } else if d <= outline {
                        white += 1;
                    }
                }
            }
            let cover = black + white;
            if cover == 0 {
                continue;
            }
            let v = (white * 255 / cover) as u8;
            let i = ((py * size + px) * 4) as usize;
            out[i..i + 4].copy_from_slice(&[v, v, v, (cover * 255 / (N * N)) as u8]);
        }
    }
    out
}

/// How far (x, y) is outside the convex polygon `p` (0 inside).
#[cfg_attr(not(windows), allow(dead_code))]
fn distance(p: &[(f32, f32)], x: f32, y: f32) -> f32 {
    let n = p.len();
    let cross = |i: usize| {
        let (a, b) = (p[i], p[(i + 1) % n]);
        (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0)
    };
    if (0..n).all(|i| cross(i) >= 0.) || (0..n).all(|i| cross(i) <= 0.) {
        return 0.;
    }
    (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = (dx * dx + dy * dy).max(1e-9);
            let t = (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0., 1.);
            ((x - a.0 - t * dx).powi(2) + (y - a.1 - t * dy).powi(2)).sqrt()
        })
        .fold(f32::MAX, f32::min)
}

/// Use the split cursors in `window` (once; Windows only).
#[cfg(windows)]
pub fn install(window: &gpui::Window) {
    imp::install(window)
}

#[cfg(not(windows))]
pub fn install(_: &gpui::Window) {}

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::Mutex;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, CreateIconIndirect, GetCursor, LoadImageW, SetCursor, SetWindowLongPtrW, GWLP_WNDPROC, HCURSOR, HTCLIENT, ICONINFO,
        IDC_SIZENS, IDC_SIZEWE, IMAGE_CURSOR, LR_DEFAULTSIZE, LR_SHARED, SM_CXCURSOR, WM_SETCURSOR, WNDPROC,
    };

    /// GPUI's window procedure, called first for every message.
    static GPUI_PROC: AtomicIsize = AtomicIsize::new(0);
    /// Whether one has been shown yet (logged once, for the window test).
    static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// Ours by size: (size, left-right, up-down) as raw cursor handles, made on first use.
    static MADE: Mutex<Vec<(u32, isize, isize)>> = Mutex::new(Vec::new());

    pub fn install(window: &gpui::Window) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if GPUI_PROC.load(Ordering::Relaxed) != 0 {
            return;
        }
        let Ok(h) = HasWindowHandle::window_handle(window) else { return };
        let RawWindowHandle::Win32(h) = h.as_raw() else { return };
        let hwnd = HWND(h.hwnd.get() as *mut _);
        let old = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wnd_proc as usize as isize) };
        if old == 0 {
            log::warn!("split cursors: could not wrap the window procedure");
            return;
        }
        GPUI_PROC.store(old, Ordering::Relaxed);
        log::info!("split cursors installed");
    }

    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: GPUI_PROC holds the window procedure SetWindowLongPtrW returned (non-zero before this one is
        // installed); a WNDPROC is that pointer as an Option<fn>.
        let gpui: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(GPUI_PROC.load(Ordering::Relaxed)) };
        let r = unsafe { CallWindowProcW(gpui, hwnd, msg, wp, lp) };
        if msg == WM_SETCURSOR && (lp.0 & 0xffff) as u32 == HTCLIENT && r.0 != 0 {
            swap(hwnd);
        }
        r
    }

    /// The cursor GPUI just set: a plain ↔ / ↕ becomes ours.
    fn swap(hwnd: HWND) {
        let cur = unsafe { GetCursor() };
        if cur.is_invalid() {
            return;
        }
        let vertical = if cur.0 == system(IDC_SIZEWE) {
            false
        } else if cur.0 == system(IDC_SIZENS) {
            true
        } else {
            return;
        };
        let size = unsafe { GetSystemMetricsForDpi(SM_CXCURSOR, GetDpiForWindow(hwnd)) }.clamp(16, 256) as u32;
        if let Some(c) = ours(size, vertical) {
            unsafe { SetCursor(Some(HCURSOR(c as *mut _))) };
            if !SHOWN.swap(true, Ordering::Relaxed) {
                log::info!("split cursor shown ({size} px)");
            }
        }
    }

    /// The shared system cursor GPUI loads for a resize style (the same call, so the same handle).
    fn system(id: PCWSTR) -> *mut core::ffi::c_void {
        unsafe { LoadImageW(None, id, IMAGE_CURSOR, 0, 0, LR_DEFAULTSIZE | LR_SHARED) }.map_or(std::ptr::null_mut(), |h| h.0)
    }

    fn ours(size: u32, vertical: bool) -> Option<isize> {
        let mut made = MADE.lock().ok()?;
        let i = match made.iter().position(|m| m.0 == size) {
            Some(i) => i,
            None => {
                made.push((size, make(size, false)?, make(size, true)?));
                made.len() - 1
            }
        };
        Some(if vertical { made[i].2 } else { made[i].1 })
    }

    fn make(size: u32, vertical: bool) -> Option<isize> {
        let bgra = super::split_cursor(size, vertical);
        // the AND mask is unused with an alpha channel but must exist (rows of whole 16-bit words)
        let mask = vec![0xffu8; (size.div_ceil(16) * 2 * size) as usize];
        unsafe {
            let color = CreateBitmap(size as i32, size as i32, 1, 32, Some(bgra.as_ptr() as *const _));
            let and = CreateBitmap(size as i32, size as i32, 1, 1, Some(mask.as_ptr() as *const _));
            let info = ICONINFO { fIcon: false.into(), xHotspot: size / 2, yHotspot: size / 2, hbmMask: and, hbmColor: color };
            let icon = CreateIconIndirect(&info);
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(and.into());
            match icon {
                Ok(i) => Some(i.0 as isize),
                Err(e) => {
                    log::warn!("split cursor {size}px: {e}");
                    None
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(img: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    }

    #[test]
    fn split_cursor_has_bars_arrows_and_an_outline() {
        let size = 32;
        let img = split_cursor(size, false);
        // the bars (black, solid) and the white gap between them
        assert_eq!(px(&img, size, 14, 10), [0, 0, 0, 255]);
        assert_eq!(px(&img, size, 17, 20), [0, 0, 0, 255]);
        assert_eq!(px(&img, size, 16, 10), [255, 255, 255, 255]);
        // the arrows reach out to both sides; compact: nothing beyond about 10 px from the middle
        assert_eq!(px(&img, size, 8, 16)[3], 255);
        assert_eq!(px(&img, size, 23, 16)[3], 255);
        assert_eq!(px(&img, size, 1, 1)[3], 0);
        assert_eq!(px(&img, size, 16, 4)[3], 0);
        for y in 0..size {
            for x in (0..5).chain(27..size) {
                assert_eq!(px(&img, size, x, y)[3], 0, "({x}, {y})");
            }
        }
        // mirror images left to right
        for y in 0..size {
            for x in 0..size {
                assert_eq!(px(&img, size, x, y), px(&img, size, size - 1 - x, y), "({x}, {y})");
            }
        }
        // the up-down one is the same turned a quarter
        let v = split_cursor(size, true);
        for y in 0..size {
            for x in 0..size {
                assert_eq!(px(&v, size, x, y), px(&img, size, y, x));
            }
        }
        // larger sizes (high DPI) stay symmetric and filled
        let big = split_cursor(48, false);
        assert_eq!(px(&big, 48, 21, 15), [0, 0, 0, 255]);
        for x in 0..48 {
            assert_eq!(px(&big, 48, x, 24), px(&big, 48, 47 - x, 24));
        }
    }
}
