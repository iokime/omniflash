use std::fs::File;
use std::io::BufWriter;
use std::mem::{size_of, zeroed};
use std::path::Path;

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

extern "system" {
    fn PrintWindow(hwnd: HWND, hdcblt: windows_sys::Win32::Graphics::Gdi::HDC, nflags: u32) -> i32;
}

const PW_RENDERFULLCONTENT: u32 = 2;

/// Capture a live Win32 window into a crisp PNG file using `PrintWindow` + GDI DIB -> `png`.
pub fn capture_window_to_png(hwnd: HWND, out_path: &Path) -> Result<(), String> {
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {}", parent.display(), e))?;
    }

    unsafe {
        let mut rect: RECT = zeroed();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return Err("GetWindowRect failed".to_string());
        }
        let width = (rect.right - rect.left).max(1) as u32;
        let height = (rect.bottom - rect.top).max(1) as u32;

        let screen_dc = GetDC(hwnd);
        if screen_dc.is_null() {
            return Err("GetDC failed".to_string());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        let bmp = CreateCompatibleBitmap(screen_dc, width as i32, height as i32);
        let old = SelectObject(mem_dc, bmp);

        let ok = PrintWindow(hwnd, mem_dc, PW_RENDERFULLCONTENT);
        if ok == 0 {
            let _ = PrintWindow(hwnd, mem_dc, 0);
        }

        let mut bmi: BITMAPINFO = zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = width as i32;
        bmi.bmiHeader.biHeight = -(height as i32); // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bgra = vec![0u8; (width * height * 4) as usize];
        let lines = GetDIBits(
            mem_dc,
            bmp,
            0,
            height,
            bgra.as_mut_ptr() as *mut _,
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(mem_dc, old);
        DeleteObject(bmp);
        DeleteDC(mem_dc);
        ReleaseDC(hwnd, screen_dc);

        if lines == 0 {
            return Err("GetDIBits returned 0 lines".to_string());
        }

        // Convert BGRA -> RGBA with opaque alpha
        let mut rgba = Vec::with_capacity(bgra.len());
        for px in bgra.chunks_exact(4) {
            rgba.push(px[2]); // R
            rgba.push(px[1]); // G
            rgba.push(px[0]); // B
            rgba.push(255);   // A
        }

        let file = File::create(out_path)
            .map_err(|e| format!("create {}: {}", out_path.display(), e))?;
        let mut enc = png::Encoder::new(BufWriter::new(file), width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| format!("png header: {}", e))?;
        writer.write_image_data(&rgba).map_err(|e| format!("png write: {}", e))?;
    }
    Ok(())
}
