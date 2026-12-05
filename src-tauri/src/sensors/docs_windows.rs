//! Windows: lee el texto de un PDF (primera página) o de una imagen con lo
//! que trae el sistema: Windows.Data.Pdf para pintar la página y el mismo
//! OCR de Windows que lee la pantalla. Nada de bibliotecas propias.

use std::path::Path;

use windows::core::HSTRING;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode, SoftwareBitmap,
};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Storage::{FileAccessMode, StorageFile};

use super::DocReader;

pub struct WindowsDocs;

fn err(e: windows::core::Error) -> String {
    e.message().to_string()
}

impl DocReader for WindowsDocs {
    fn read_file(&self, path: &Path) -> Result<String, String> {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|_| "Windows no tiene el reconocimiento de texto instalado para tu idioma")?;
        let max = OcrEngine::MaxImageDimension().unwrap_or(2600);
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str())).map_err(err)?.join().map_err(err)?;
        let pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let bitmap = if pdf {
            let doc = PdfDocument::LoadFromFileAsync(&file).map_err(err)?.join().map_err(err)?;
            if doc.PageCount().map_err(err)? == 0 {
                return Err("el PDF no tiene páginas".into());
            }
            let page = doc.GetPage(0).map_err(err)?;
            let size = page.Size().map_err(err)?;
            // Bastante resolución para leer letra pequeña, sin pasarse del OCR.
            let scale = (max as f32 / size.Width.max(size.Height).max(1.0)).min(2.5);
            let opts = PdfPageRenderOptions::new().map_err(err)?;
            opts.SetDestinationWidth((size.Width * scale) as u32).map_err(err)?;
            opts.SetDestinationHeight((size.Height * scale) as u32).map_err(err)?;
            let stream = InMemoryRandomAccessStream::new().map_err(err)?;
            page.RenderWithOptionsToStreamAsync(&stream, &opts).map_err(err)?.join().map_err(err)?;
            stream.Seek(0).map_err(err)?;
            decode(&stream.cast_stream()?, max)?
        } else {
            let stream = file.OpenAsync(FileAccessMode::Read).map_err(err)?.join().map_err(err)?;
            decode(&stream, max)?
        };
        let result = engine.RecognizeAsync(&bitmap).map_err(err)?.join().map_err(err)?;
        let mut text = String::new();
        for line in result.Lines().map_err(err)? {
            text.push_str(&line.Text().map_err(err)?.to_string_lossy());
            text.push('\n');
        }
        Ok(text)
    }
}

trait CastStream {
    fn cast_stream(&self) -> Result<IRandomAccessStream, String>;
}

impl CastStream for InMemoryRandomAccessStream {
    fn cast_stream(&self) -> Result<IRandomAccessStream, String> {
        windows::core::Interface::cast(self).map_err(err)
    }
}

/// Decodifica la imagen en BGRA, reducida si supera lo que admite el OCR.
fn decode(stream: &IRandomAccessStream, max: u32) -> Result<SoftwareBitmap, String> {
    let dec = BitmapDecoder::CreateAsync(stream).map_err(err)?.join().map_err(err)?;
    let (w, h) = (dec.PixelWidth().map_err(err)?, dec.PixelHeight().map_err(err)?);
    let big = w.max(h);
    if big > max {
        let t = BitmapTransform::new().map_err(err)?;
        t.SetScaledWidth((w as u64 * max as u64 / big as u64) as u32).map_err(err)?;
        t.SetScaledHeight((h as u64 * max as u64 / big as u64) as u32).map_err(err)?;
        t.SetInterpolationMode(BitmapInterpolationMode::Fant).map_err(err)?;
        dec.GetSoftwareBitmapTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &t,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .map_err(err)?
        .join()
        .map_err(err)
    } else {
        dec.GetSoftwareBitmapConvertedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied)
            .map_err(err)?
            .join()
            .map_err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lee un PDF mínimo escrito a mano (una factura de muestra). Necesita
    /// Windows: lo ejecuta la CI.
    #[test]
    #[ignore]
    fn reads_a_small_pdf() {
        let file = std::env::temp_dir().join("coma-factura.pdf");
        std::fs::write(&file, crate::recipes::descargas::tests::sample_pdf()).unwrap();
        let t0 = std::time::Instant::now();
        let text = WindowsDocs.read_file(&file).expect("OCR del PDF");
        println!("PDF: {:.2}s · {}", t0.elapsed().as_secs_f32(), text.replace('\n', " / "));
        assert!(text.to_lowercase().contains("factura"));
    }
}
