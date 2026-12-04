//! Windows: lee el texto de la ventana activa con el OCR que trae Windows
//! (Windows.Media.Ocr). La imagen se captura en memoria, se pasa al OCR y se
//! descarta: nunca se guarda en disco.

use std::ffi::c_void;

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject, SetStretchBltMode,
    StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use super::foreground_windows::inspect_target;
use super::{guarded_capture, ActiveApp, ScreenReader};

/// Pide a la ventana que se pinte entera, aunque esté tapada (Chrome, Electron…).
const PW_RENDERFULLCONTENT: u32 = 2;

pub struct WindowsOcr;

impl ScreenReader for WindowsOcr {
    fn read(&self, target: &ActiveApp, allowed: &dyn Fn(&ActiveApp) -> bool) -> Result<String, String> {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|_| "Windows no tiene el reconocimiento de texto instalado para tu idioma")?;
        let max = OcrEngine::MaxImageDimension().unwrap_or(2600) as i32;
        let t0 = std::time::Instant::now();
        let (pixels, w, h) = capture(target, allowed, max)?;
        let captured = t0.elapsed();

        let writer = DataWriter::new().map_err(err)?;
        writer.WriteBytes(&pixels).map_err(err)?;
        let buffer = writer.DetachBuffer().map_err(err)?;
        let bitmap = // La captura de GDI no trae alfa fiable: se ignora.
        SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w, h, BitmapAlphaMode::Ignore).map_err(err)?;
        let result = engine.RecognizeAsync(&bitmap).map_err(err)?.join().map_err(err)?;

        if cfg!(test) {
            println!("OCR: captura {w}x{h} en {:.2}s, total {:.2}s", captured.as_secs_f32(), t0.elapsed().as_secs_f32());
        }
        let mut text = String::new();
        for line in result.Lines().map_err(err)? {
            text.push_str(&line.Text().map_err(err)?.to_string_lossy());
            text.push('\n');
        }
        Ok(text)
    }
}

fn err(e: windows::core::Error) -> String {
    e.message().to_string()
}

/// Captura la ventana en un buffer BGRA, reducida si supera lo que admite el OCR.
fn capture(target: &ActiveApp, allowed: &dyn Fn(&ActiveApp) -> bool, max: i32) -> Result<(Vec<u8>, i32, i32), String> {
    let hwnd = HWND(target.window.ok_or("no encuentro la ventana original")?.hwnd as *mut c_void);
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(err)?;
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w <= 0 || h <= 0 {
        return Err("la ventana está minimizada".into());
    }
    let scale = (max as f64 / w.max(h) as f64).min(1.0);
    let (tw, th) = (((w as f64) * scale) as i32, ((h as f64) * scale) as i32);

    unsafe {
        let screen = GetDC(None);
        let full_dc = CreateCompatibleDC(Some(screen));
        let (full_bmp, _) = dib(screen, w, h)?;
        let old_full = SelectObject(full_dc, full_bmp.into());
        let painted = guarded_capture(
            target,
            inspect_target,
            allowed,
            |id| PrintWindow(HWND(id.hwnd as *mut c_void), full_dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool(),
        );
        if !matches!(painted, Ok(true)) {
            SelectObject(full_dc, old_full);
            let _ = DeleteObject(full_bmp.into());
            let _ = DeleteDC(full_dc);
            ReleaseDC(None, screen);
            return Err(painted.err().unwrap_or_else(|| "no he podido ver esa ventana".into()));
        }

        let small_dc = CreateCompatibleDC(Some(screen));
        let (small_bmp, bits) = dib(screen, tw, th)?;
        let old_small = SelectObject(small_dc, small_bmp.into());
        SetStretchBltMode(small_dc, HALFTONE);
        let copied = StretchBlt(small_dc, 0, 0, tw, th, Some(full_dc), 0, 0, w, h, SRCCOPY).as_bool();

        let len = (tw * th * 4) as usize;
        let pixels = std::slice::from_raw_parts(bits as *const u8, len).to_vec();

        SelectObject(small_dc, old_small);
        SelectObject(full_dc, old_full);
        let _ = DeleteObject(small_bmp.into());
        let _ = DeleteObject(full_bmp.into());
        let _ = DeleteDC(small_dc);
        let _ = DeleteDC(full_dc);
        ReleaseDC(None, screen);

        if !copied {
            return Err("no he podido ver esa ventana".into());
        }
        Ok((pixels, tw, th))
    }
}

/// Bitmap de 32 bits, de arriba abajo, con acceso directo a sus píxeles.
unsafe fn dib(dc: HDC, w: i32, h: i32) -> Result<(HBITMAP, *mut c_void), String> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let bmp = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }.map_err(err)?;
    if bits.is_null() {
        return Err("sin memoria para la captura".into());
    }
    Ok((bmp, bits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensors::{ForegroundSensor, foreground_windows::{remember, WindowsForeground}};
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

    /// Abre el Bloc de notas con un texto y comprueba que el OCR lo lee.
    /// Necesita un escritorio de Windows: lo ejecuta la CI.
    #[test]
    #[ignore]
    fn reads_text_from_notepad() {
        let file = std::env::temp_dir().join("coma-ocr.txt");
        std::fs::write(&file, "Coma lee esta frase de prueba\nreunion a las cinco").unwrap();
        let mut child = std::process::Command::new("notepad.exe").arg(&file).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(3));
        let hwnd = unsafe { FindWindowW(w!("Notepad"), None) }.expect("ventana del Bloc de notas");
        remember(hwnd);
        let target = WindowsForeground.active().expect("identidad del Bloc de notas");
        // La primera lectura incluye cargar el OCR; la segunda es la habitual.
        let mut runs = Vec::new();
        for _ in 0..2 {
            let t0 = std::time::Instant::now();
            runs.push((WindowsOcr.read(&target, &|app| !crate::privacy::is_private(app, &[])), t0.elapsed()));
        }
        let _ = child.kill();
        let (first, second) = (&runs[0], &runs[1]);
        let text = second.0.clone().expect("OCR");
        println!(
            "OCR (primera {:.2}s, siguiente {:.2}s): {}",
            first.1.as_secs_f32(),
            second.1.as_secs_f32(),
            text.replace('\n', " / ")
        );
        assert!(text.to_lowercase().contains("prueba"));
    }
}
