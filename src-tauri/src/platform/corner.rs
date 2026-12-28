//! Rounded top-left corner of the page: a small click-through window above the WebViews.
//!
//! - Rule: the bitmap paints the chrome outside the curve, a hairline along it and nothing inside.
//! - It starts one hairline up and left of the page, so its stroke continues the border lines that the
//!   sidebar and titlebar pages draw. Keep the colors equal to `--rail` and `--border`.
//! - Side effects: owns one child window of the main window. Use it on the UI thread only.
//! - Linux has no overlay: the page keeps a square corner where the two border lines meet.

/// Logical size of the rounded corner. `sidebar_clip` in `lib.rs` leaves the same square open.
pub const CONTENT_CORNER: f64 = 16.0;
#[cfg(any(windows, test))]
/// Exponent of the superellipse `x^n + y^n = 1`. 2 draws a circle; more is squarer.
const SQUIRCLE: f64 = 2.5;
#[cfg(any(windows, test))]
/// Samples per pixel and axis.
const SAMPLES: u32 = 8;

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CornerColors {
    pub chrome: [u8; 3],
    pub border: [u8; 3],
}

/// Physical width of a 1px CSS border: browsers round it down, but never to zero.
pub fn hairline(scale: f64) -> i32 {
    (scale.floor() as i32).max(1)
}

/// Physical side of the square overlay: past it, the curve is the straight border line. One pixel more would
/// cover the start of the first tab's underline.
pub fn corner_side(scale: f64) -> i32 {
    (CONTENT_CORNER * scale).ceil() as i32 + 1
}

#[cfg(any(windows, test))]
/// Distance from a point to the outer edge of the hairline, positive inside the page.
fn depth(x: f64, y: f64, radius: f64) -> f64 {
    let (u, v) = ((1.0 - x / radius).max(0.0), (1.0 - y / radius).max(0.0));
    let norm = (u.powf(SQUIRCLE) + v.powf(SQUIRCLE)).powf(1.0 / SQUIRCLE);
    if norm == 0.0 {
        return radius;
    }
    // First-order distance: exact on the edge, and close enough one hairline away.
    let slope = |t: f64| (t / norm).powf(SQUIRCLE - 1.0);
    radius * (1.0 - norm) / slope(u).hypot(slope(v))
}

#[cfg(any(windows, test))]
/// Top-down BGRA pixels with premultiplied alpha, `corner_side(scale)` on each side.
pub fn corner_bitmap(scale: f64, colors: CornerColors) -> Vec<u8> {
    let side = corner_side(scale) as u32;
    let radius = CONTENT_CORNER * scale;
    let stroke = f64::from(hairline(scale));
    let total = SAMPLES * SAMPLES;
    let at = |pixel: u32, sample: u32| {
        f64::from(pixel) + (f64::from(sample) + 0.5) / f64::from(SAMPLES)
    };
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (mut chrome, mut border) = (0, 0);
            for sample in 0..total {
                let d = depth(at(x, sample % SAMPLES), at(y, sample / SAMPLES), radius);
                if d < 0.0 {
                    chrome += 1;
                } else if d < stroke {
                    border += 1;
                }
            }
            let mix = |a: u8, b: u8| {
                ((u32::from(a) * chrome + u32::from(b) * border + total / 2) / total) as u8
            };
            for channel in [2, 1, 0] {
                pixels.push(mix(colors.chrome[channel], colors.border[channel]));
            }
            pixels.push(mix(255, 255));
        }
    }
    pixels
}

#[cfg(windows)]
pub use overlay::{destroy_content_corner, sync_content_corner};

#[cfg(windows)]
mod overlay {
    use super::{corner_bitmap, corner_side, hairline, CornerColors};
    use crate::logging::log_warn;
    use std::{cell::Cell, ffi::c_void, ptr::null_mut};
    use tauri::{Webview, Window};

    type Handle = *mut c_void;

    const WS_CHILD: u32 = 0x4000_0000;
    const WS_EX_LAYERED: u32 = 0x0008_0000;
    const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
    const WS_EX_NOPARENTNOTIFY: u32 = 0x0000_0004;
    const SWP_NOACTIVATE_SHOWWINDOW: u32 = 0x0010 | 0x0040;
    const HWND_TOP: Handle = null_mut();
    const ULW_ALPHA: u32 = 2;
    /// AC_SRC_OVER, no flags, full opacity, AC_SRC_ALPHA.
    const BLEND: [u8; 4] = [0, 0, 255, 1];

    /// BITMAPINFOHEADER.
    #[repr(C)]
    #[derive(Default)]
    struct BitmapInfo {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_pels: i32,
        y_pels: i32,
        colors_used: u32,
        colors_important: u32,
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateCompatibleDC(dc: Handle) -> Handle;
        fn DeleteDC(dc: Handle) -> i32;
        fn CreateDIBSection(
            dc: Handle,
            info: *const BitmapInfo,
            usage: u32,
            bits: *mut *mut c_void,
            section: Handle,
            offset: u32,
        ) -> Handle;
        fn SelectObject(dc: Handle, object: Handle) -> Handle;
        fn DeleteObject(object: Handle) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: *mut c_void,
        ) -> Handle;
        fn DestroyWindow(hwnd: Handle) -> i32;
        fn GetParent(hwnd: Handle) -> Handle;
        fn GetWindowRgnBox(hwnd: Handle, bounds: *mut [i32; 4]) -> i32;
        fn SetWindowPos(
            hwnd: Handle,
            insert_after: Handle,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            flags: u32,
        ) -> i32;
        fn UpdateLayeredWindow(
            hwnd: Handle,
            screen: Handle,
            position: *const [i32; 2],
            size: *const [i32; 2],
            source: Handle,
            source_position: *const [i32; 2],
            color_key: u32,
            blend: *const [u8; 4],
            flags: u32,
        ) -> i32;
    }

    #[derive(Clone, Copy)]
    struct Overlay {
        hwnd: Handle,
        /// Scale and colors of the bitmap it shows.
        drawn: Option<(f64, CornerColors)>,
    }

    thread_local! {
        static OVERLAY: Cell<Option<Overlay>> = const { Cell::new(None) };
    }

    /// Puts the corner over the page at `origin` (physical pixels), above every WebView. While the app menu
    /// is open, `clip_webview` limits the sidebar and the corner stays right below it, so it never covers the
    /// menu. Cheap to call on every layout: it only draws when the scale or colors change.
    pub fn sync_content_corner(
        window: &Window,
        origin: (i32, i32),
        scale: f64,
        colors: CornerColors,
        sidebar: Option<&Webview>,
    ) {
        let Ok(parent) = window.hwnd().map(|hwnd| hwnd.0) else {
            return;
        };
        let current = OVERLAY.get().filter(|o| unsafe { GetParent(o.hwnd) } == parent);
        let Some(mut overlay) = current.or_else(|| create(parent)) else {
            return;
        };
        let side = corner_side(scale);
        if overlay.drawn != Some((scale, colors)) {
            let drawn = unsafe { draw(overlay.hwnd, side, &corner_bitmap(scale, colors)) };
            overlay.drawn = drawn.then_some((scale, colors));
        }
        OVERLAY.set(Some(overlay));
        let offset = hairline(scale);
        unsafe {
            SetWindowPos(
                overlay.hwnd,
                sidebar.and_then(clipped_window).unwrap_or(HWND_TOP),
                origin.0 - offset,
                origin.1 - offset,
                side,
                side,
                SWP_NOACTIVATE_SHOWWINDOW,
            );
        }
    }

    /// The WebView's own window, when `clip_webview` limits it.
    fn clipped_window(wv: &Webview) -> Option<Handle> {
        let (sender, found) = std::sync::mpsc::channel();
        // On the UI thread the callback runs before this returns.
        let _ = wv.with_webview(move |pw| unsafe {
            let mut parent = Default::default();
            let mut bounds = [0; 4];
            if pw.controller().ParentWindow(&mut parent).is_ok()
                && GetWindowRgnBox(parent.0, &mut bounds) != 0
            {
                let _ = sender.send(parent.0 as isize);
            }
        });
        found.try_recv().ok().map(|hwnd| hwnd as Handle)
    }

    /// Call when the main window closes. Windows destroys child windows too, so a second call is harmless.
    pub fn destroy_content_corner() {
        if let Some(overlay) = OVERLAY.take().filter(|o| unsafe { !GetParent(o.hwnd).is_null() }) {
            unsafe { DestroyWindow(overlay.hwnd) };
        }
    }

    fn create(parent: Handle) -> Option<Overlay> {
        let class: Vec<u16> = "Static\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOPARENTNOTIFY,
                class.as_ptr(),
                null_mut(),
                WS_CHILD,
                0,
                0,
                0,
                0,
                parent,
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if hwnd.is_null() {
            log_warn(format!(
                "Could not create the page corner: {}",
                std::io::Error::last_os_error()
            ));
            return None;
        }
        Some(Overlay { hwnd, drawn: None })
    }

    /// Windows copies the pixels, so every GDI object is released before returning.
    unsafe fn draw(hwnd: Handle, side: i32, pixels: &[u8]) -> bool {
        let info = BitmapInfo {
            size: std::mem::size_of::<BitmapInfo>() as u32,
            width: side,
            height: -side,
            planes: 1,
            bit_count: 32,
            ..Default::default()
        };
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return false;
        }
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, 0, &mut bits, null_mut(), 0);
        let mut drawn = false;
        if !bitmap.is_null() && !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast::<u8>(), pixels.len());
            let previous = SelectObject(dc, bitmap);
            drawn = UpdateLayeredWindow(
                hwnd,
                null_mut(),
                std::ptr::null(),
                &[side, side],
                dc,
                &[0, 0],
                0,
                &BLEND,
                ULW_ALPHA,
            ) != 0;
            if !drawn {
                log_warn(format!(
                    "Could not draw the page corner: {}",
                    std::io::Error::last_os_error()
                ));
            }
            SelectObject(dc, previous);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        drawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: CornerColors = CornerColors {
        chrome: [20, 20, 24],
        border: [44, 44, 52],
    };
    const LIGHT: CornerColors = CornerColors {
        chrome: [241, 241, 244],
        border: [220, 220, 227],
    };
    const SCALES: [f64; 6] = [1.0, 1.25, 1.5, 1.75, 2.0, 3.0];

    fn pixel(pixels: &[u8], side: i32, x: i32, y: i32) -> [u8; 4] {
        let at = ((y * side + x) * 4) as usize;
        pixels[at..at + 4].try_into().unwrap()
    }

    fn opaque([r, g, b]: [u8; 3]) -> [u8; 4] {
        [b, g, r, 255]
    }

    #[test]
    fn corner_is_chrome_outside_and_clear_inside() {
        for scale in SCALES {
            for colors in [DARK, LIGHT] {
                let side = corner_side(scale);
                let pixels = corner_bitmap(scale, colors);
                assert_eq!(pixels.len(), (side * side * 4) as usize);
                assert_eq!(pixel(&pixels, side, 0, 0), opaque(colors.chrome));
                for (x, y) in [(side - 1, side - 1), (side / 2, side / 2)] {
                    assert_eq!(pixel(&pixels, side, x, y), [0; 4], "scale {scale}");
                }
            }
        }
    }

    #[test]
    fn corner_ends_as_the_straight_border_lines() {
        for scale in SCALES {
            let (side, line) = (corner_side(scale), hairline(scale));
            let pixels = corner_bitmap(scale, DARK);
            for i in 0..side {
                let expected = if i < line { opaque(DARK.border) } else { [0; 4] };
                assert_eq!(pixel(&pixels, side, i, side - 1), expected, "scale {scale}");
                assert_eq!(pixel(&pixels, side, side - 1, i), expected, "scale {scale}");
            }
        }
    }

    #[test]
    fn corner_edge_is_smooth_premultiplied_and_symmetric() {
        for scale in SCALES {
            for colors in [DARK, LIGHT] {
                let side = corner_side(scale);
                let pixels = corner_bitmap(scale, colors);
                let mut alphas = std::collections::BTreeSet::new();
                for y in 0..side {
                    for x in 0..side {
                        let bgra = pixel(&pixels, side, x, y);
                        assert!(bgra[..3].iter().all(|c| *c <= bgra[3]), "{bgra:?}");
                        assert_eq!(bgra, pixel(&pixels, side, y, x));
                        alphas.insert(bgra[3]);
                        // Alpha only falls on the way into the page.
                        if x > 0 {
                            assert!(pixel(&pixels, side, x - 1, y)[3] >= bgra[3]);
                        }
                    }
                }
                assert!(alphas.len() >= 6, "scale {scale}: {alphas:?}");
            }
        }
    }

    #[test]
    fn corner_is_squarer_than_a_circle_and_the_hairline_keeps_its_width() {
        let radius = CONTENT_CORNER;
        let circle = radius * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        assert!(depth(circle, circle, radius) > 0.5);
        // Crossing the curve on the diagonal takes one hairline of distance.
        let step = |target: f64| {
            (0..8000)
                .map(|i| f64::from(i) / 1000.0)
                .find(|t| depth(*t, *t, radius) >= target)
                .unwrap()
        };
        let width = (step(1.0) - step(0.0)) * std::f64::consts::SQRT_2;
        assert!((width - 1.0).abs() < 0.05, "{width}");
    }

    #[test]
    fn hairline_matches_css_borders() {
        assert_eq!([1.0, 1.25, 1.75, 2.0, 2.5, 3.0].map(hairline), [1, 1, 1, 2, 2, 3]);
        assert_eq!(hairline(0.5), 1);
    }
}
