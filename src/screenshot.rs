//! Screenshot of a region of our own window (the agent's `screenshot` tool). Windows-only:
//! `PrintWindow(PW_RENDERFULLCONTENT)` also captures the WebView2 child's GPU content.

/// Largest edge sent to a model; bigger captures are downscaled (keeps tokens and request size sane).
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_EDGE: u32 = 1400;

/// Captures client-area rectangle `(x, y, w, h)` (physical px) of `hwnd` as PNG bytes.
#[cfg(target_os = "windows")]
pub fn capture_region_png(hwnd: isize, x: i32, y: i32, w: u32, h: u32) -> Result<Vec<u8>, String> {
    use std::ffi::c_void;

    #[repr(C)]
    struct Rect {
        l: i32,
        t: i32,
        r: i32,
        b: i32,
    }
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct BitmapInfoHeader {
        size: u32,
        width: i32,
        height: i32,
        planes: u16,
        bit_count: u16,
        compression: u32,
        size_image: u32,
        x_ppm: i32,
        y_ppm: i32,
        clr_used: u32,
        clr_important: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetWindowRect(hwnd: isize, r: *mut Rect) -> i32;
        fn ClientToScreen(hwnd: isize, p: *mut Point) -> i32;
        fn GetDC(hwnd: isize) -> isize;
        fn ReleaseDC(hwnd: isize, dc: isize) -> i32;
        fn PrintWindow(hwnd: isize, dc: isize, flags: u32) -> i32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(dc: isize) -> isize;
        fn CreateCompatibleBitmap(dc: isize, w: i32, h: i32) -> isize;
        fn SelectObject(dc: isize, obj: isize) -> isize;
        fn DeleteObject(obj: isize) -> i32;
        fn DeleteDC(dc: isize) -> i32;
        fn GetDIBits(
            dc: isize,
            bmp: isize,
            start: u32,
            lines: u32,
            bits: *mut c_void,
            info: *mut c_void,
            usage: u32,
        ) -> i32;
    }
    const PW_RENDERFULLCONTENT: u32 = 2;

    if w == 0 || h == 0 {
        return Err(tr!("빈 캡처 영역").into());
    }
    // PrintWindow draws the whole window rect; find where the client origin sits inside it.
    let mut wr = Rect { l: 0, t: 0, r: 0, b: 0 };
    let mut origin = Point { x: 0, y: 0 };
    let (ww, wh, ox, oy) = unsafe {
        if GetWindowRect(hwnd, &mut wr) == 0 || ClientToScreen(hwnd, &mut origin) == 0 {
            return Err(tr!("창 위치를 읽지 못했습니다").into());
        }
        (wr.r - wr.l, wr.b - wr.t, origin.x - wr.l, origin.y - wr.t)
    };
    if ww <= 0 || wh <= 0 {
        return Err(tr!("창 크기가 0입니다").into());
    }
    let mut bgra = vec![0u8; (ww as usize) * (wh as usize) * 4];
    let ok = unsafe {
        let screen = GetDC(0);
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, ww, wh);
        let old = SelectObject(mem, bmp);
        let printed = PrintWindow(hwnd, mem, PW_RENDERFULLCONTENT) != 0;
        SelectObject(mem, old);
        let mut info = BitmapInfoHeader {
            size: std::mem::size_of::<BitmapInfoHeader>() as u32,
            width: ww,
            height: -wh, // top-down rows
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        };
        let lines = GetDIBits(
            mem,
            bmp,
            0,
            wh as u32,
            bgra.as_mut_ptr().cast(),
            (&mut info as *mut BitmapInfoHeader).cast(),
            0,
        );
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(0, screen);
        printed && lines > 0
    };
    if !ok {
        return Err(tr!("화면 캡처 실패 (PrintWindow)").into());
    }
    crop_to_png(
        &bgra,
        ww as u32,
        wh as u32,
        (x + ox).max(0) as u32,
        (y + oy).max(0) as u32,
        w,
        h,
    )
}

#[cfg(not(target_os = "windows"))]
pub fn capture_region_png(_hwnd: isize, _x: i32, _y: i32, _w: u32, _h: u32) -> Result<Vec<u8>, String> {
    Err(tr!("화면 캡처는 Windows에서만 지원됩니다").into())
}

/// Crops a top-down BGRA buffer, downscales to `MAX_EDGE`, and encodes PNG.
#[cfg_attr(not(windows), allow(dead_code))]
fn crop_to_png(bgra: &[u8], bw: u32, bh: u32, x: u32, y: u32, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let x = x.min(bw.saturating_sub(1));
    let y = y.min(bh.saturating_sub(1));
    let w = w.min(bw - x);
    let h = h.min(bh - y);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * bw + x) * 4) as usize;
        for px in bgra[start..start + (w * 4) as usize].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    let mut img = image::RgbaImage::from_raw(w, h, rgba).ok_or(tr!("캡처 버퍼 크기 오류"))?;
    if w.max(h) > MAX_EDGE {
        let scale = MAX_EDGE as f32 / w.max(h) as f32;
        img = image::imageops::resize(
            &img,
            ((w as f32 * scale) as u32).max(1),
            ((h as f32 * scale) as u32).max(1),
            image::imageops::FilterType::Triangle,
        );
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| tr!("PNG 인코딩 실패: {e}", e = e))?;
    Ok(out.into_inner())
}

/// Standard base64 (for data URIs / API image blocks). ponytail: tiny encoder instead of a crate.
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (i, o) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(i.as_bytes()), o);
        }
    }

    /// Real Win32 capture of the taskbar (needs a desktop session): `cargo test -- --ignored`.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore]
    fn captures_a_real_window() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn FindWindowW(class: *const u16, title: *const u16) -> isize;
        }
        let class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
        let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
        assert_ne!(hwnd, 0, "taskbar window not found");
        let png = capture_region_png(hwnd, 0, 0, 400, 40).unwrap();
        let img = image::load_from_memory(&png).unwrap();
        assert!(img.width() > 0 && img.height() > 0);
    }

    #[test]
    fn crop_swaps_bgr_and_clamps() {
        // 2x1 BGRA: blue, red. Crop the right pixel → one red RGBA pixel.
        let bgra = [255, 0, 0, 255, 0, 0, 255, 255];
        let png = crop_to_png(&bgra, 2, 1, 1, 0, 5, 5).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((img.width(), img.height()), (1, 1));
        assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }
}
