//! Showing documents: PDF pages, pictures and text.
use crate::{scan, util};
use anyhow::{Context, Result, anyhow, bail};
use image::{RgbaImage, imageops};
use pdfium_render::prelude::*;
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

static LIB: OnceLock<PathBuf> = OnceLock::new();

/// Where the PDF library is, if not where the system's loader looks (tests, desktop).
pub fn set_pdfium(path: PathBuf) {
    let _ = LIB.set(path);
}

fn pdfium() -> Result<&'static Pdfium> {
    static P: OnceLock<Result<Pdfium, String>> = OnceLock::new();
    P.get_or_init(|| {
        let path = LIB
            .get()
            .cloned()
            .unwrap_or_else(|| match std::env::var_os("PDFIUM_DIR") {
                Some(d) => PathBuf::from(d).join("host/libpdfium.so"),
                // on Android the loader finds it among the app's own libraries
                None => PathBuf::from("libpdfium.so"),
            });
        Pdfium::bind_to_library(&path)
            .map(Pdfium::new)
            .map_err(|e| format!("the PDF library could not be loaded: {e}"))
    })
    .as_ref()
    .map_err(|e| anyhow!("{e}"))
}

/// One exists at a time, so the size of the largest variant does not matter.
#[allow(clippy::large_enum_variant)]
pub enum Viewer {
    Pdf(PdfDocument<'static>, Vec<(f32, f32)>),
    Picture(Box<image::RgbImage>),
    Text(String),
}

impl Viewer {
    pub fn open(path: &Path, mime: &str) -> Result<Viewer> {
        let mut head = [0u8; 5];
        {
            let mut f =
                std::fs::File::open(path).with_context(|| "the file is not on this phone")?;
            let _ = std::io::Read::read(&mut f, &mut head)?;
        }
        // what the file is counts, not what someone called it
        if head.starts_with(b"%PDF") || mime == "application/pdf" {
            let doc = pdfium()?
                .load_pdf_from_file(path, None)
                .map_err(|e| match e {
                    PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
                        anyhow!("this PDF is protected with a password; open it in another app")
                    }
                    _ => anyhow!("this PDF is damaged and cannot be shown"),
                })?;
            // without reading the pages themselves: there may be hundreds
            let pages = doc.pages();
            let sizes: Vec<(f32, f32)> = (pages.as_range())
                .map(|i| match pages.page_size(i) {
                    Ok(r) => (r.width().value.max(1.0), r.height().value.max(1.0)),
                    // a broken one among others: the size of most
                    Err(_) => (595.0, 842.0),
                })
                .collect();
            if sizes.is_empty() {
                bail!("this PDF has no pages");
            }
            return Ok(Viewer::Pdf(doc, sizes));
        }
        if mime.starts_with("text/") {
            // enough to read; a screen of megabytes would only stall
            let b = std::fs::read(path)?;
            let cut = b.len() > 500_000;
            let mut t = String::from_utf8_lossy(&b[..b.len().min(500_000)]).replace('\r', "");
            if cut {
                t.push_str("\n…");
            }
            return Ok(Viewer::Text(t));
        }
        Ok(Viewer::Picture(Box::new(scan::load(path)?)))
    }

    pub fn pages(&self) -> usize {
        match self {
            Viewer::Pdf(_, s) => s.len(),
            _ => 1,
        }
    }

    /// Height divided by width.
    pub fn ratio(&self, page: usize) -> f32 {
        match self {
            Viewer::Pdf(_, s) => s.get(page).map_or(1.414, |(w, h)| h / w),
            Viewer::Picture(i) => i.height() as f32 / i.width().max(1) as f32,
            Viewer::Text(_) => 1.0,
        }
    }

    /// One page, `width` pixels wide (less if that would need too much memory).
    pub fn render(&self, page: usize, width: u32) -> Result<RgbaImage> {
        let r = self.ratio(page).max(0.01);
        // 24 million pixels are about 100 MB
        let max = (24e6 / r).sqrt().min(8000.0 / r.max(1.0)) as u32;
        let width = width.clamp(16, max.max(16));
        match self {
            Viewer::Pdf(..) => {
                let h = ((width as f32 * r).round() as u32).max(1);
                self.part(page, width, [0, 0, width, h])
            }
            Viewer::Picture(i) => {
                let w = width.min(i.width());
                let h = ((w as f32 * r) as u32).max(1);
                let s = imageops::resize(i.as_ref(), w, h, imageops::FilterType::Triangle);
                Ok(image::DynamicImage::ImageRgb8(s).into_rgba8())
            }
            Viewer::Text(_) => bail!("text has no picture"),
        }
    }

    /// Of a page that is `width` pixels wide in all, only the rectangle `[left, top, width, height]`. So a page can be
    /// looked at as closely as one likes, without drawing much more than fits the screen.
    pub fn part(&self, page: usize, width: u32, [x, y, w, h]: [u32; 4]) -> Result<RgbaImage> {
        match self {
            Viewer::Pdf(doc, _) => {
                let e = |e: PdfiumError| anyhow!("page {} cannot be shown: {e}", page + 1);
                let p = doc.pages().get(page as _).map_err(e)?;
                let mut b = PdfBitmap::empty(w as _, h as _, PdfBitmapFormat::BGRA).map_err(e)?;
                let how = PdfRenderConfig::new()
                    .set_target_width(width as _)
                    .set_origin(-(x as i32), -(y as i32));
                p.render_into_bitmap_with_config(&mut b, &how).map_err(e)?;
                Ok(b.as_image().map_err(e)?.into_rgba8())
            }
            Viewer::Picture(i) => {
                let k = i.width() as f32 / width.max(1) as f32;
                let of = |v: u32| (v as f32 * k) as u32;
                let s = if k > 1.0 {
                    let (x, y) = (of(x).min(i.width() - 1), of(y).min(i.height() - 1));
                    let cut = imageops::crop_imm(i.as_ref(), x, y, of(w).max(1), of(h).max(1));
                    imageops::resize(&*cut, w, h, imageops::FilterType::Triangle)
                } else {
                    // it has no more than this; and exactly there, or it would jump when it comes
                    let (ow, oh) = (of(w).max(1), of(h).max(1));
                    let at = |o: u32, all: u32, from: u32, len: u32, end: u32| {
                        let v = from as f32 + (o as f32 + 0.5) * len as f32 / all as f32;
                        (v * k - 0.5).clamp(0.0, (end - 1) as f32)
                    };
                    image::RgbImage::from_fn(ow, oh, |ox, oy| {
                        let (sx, sy) = (at(ox, ow, x, w, i.width()), at(oy, oh, y, h, i.height()));
                        let p = imageops::interpolate_bilinear(i.as_ref(), sx, sy);
                        p.unwrap_or(image::Rgb([255; 3]))
                    })
                };
                Ok(image::DynamicImage::ImageRgb8(s).into_rgba8())
            }
            Viewer::Text(_) => bail!("text has no picture"),
        }
    }
}

/// A thumbnail or other small picture, no wider than `width`.
pub fn thumbnail(path: &Path, width: u32) -> Result<RgbaImage> {
    let i = image::DynamicImage::ImageRgb8(scan::load(path)?);
    let i = if i.width() > width {
        i.thumbnail(width, u32::MAX)
    } else {
        i
    };
    Ok(i.into_rgba8())
}

/// A picture the server sent.
pub fn picture(b: &[u8]) -> Result<RgbaImage> {
    Ok(image::load_from_memory(b)?.into_rgba8())
}

/// The media type of a file, from its first bytes, else its name.
pub fn sniff(head: &[u8], name: &str) -> Option<&'static str> {
    if head.starts_with(b"%PDF") {
        return Some("application/pdf");
    }
    if let Ok(f) = image::guess_format(head) {
        return Some(f.to_mime_type());
    }
    match util::safe_name(name, "").to_lowercase().rsplit_once('.')?.1 {
        "txt" | "md" | "markdown" => Some("text/plain"),
        "csv" => Some("text/csv"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scan::PdfWriter, store::tests::TempDir};

    #[test]
    fn shows_pdf_picture_and_text() {
        let d = TempDir::new();
        let mut w = PdfWriter::new(vec![]).unwrap();
        let red = image::RgbImage::from_pixel(300, 400, image::Rgb([200, 10, 10]));
        w.page(&red.clone().into()).unwrap();
        w.page(&image::GrayImage::from_pixel(400, 300, image::Luma([0])).into())
            .unwrap();
        let p = d.0.join("x.pdf");
        std::fs::write(&p, w.finish().unwrap()).unwrap();
        let v = Viewer::open(&p, "").unwrap();
        assert_eq!(v.pages(), 2);
        assert!((v.ratio(0) - 4.0 / 3.0).abs() < 0.01 && (v.ratio(1) - 0.75).abs() < 0.01);
        let i = v.render(0, 300).unwrap();
        assert_eq!(i.dimensions(), (300, 400));
        let px = i.get_pixel(150, 200).0;
        assert!(px[0] > 180 && px[2] < 40 && px[3] == 255, "{px:?}");
        assert!(v.render(7, 300).is_err());
        assert!(v.render(1, 100_000).unwrap().width() <= 8000);
        // a part is what the whole page shows there
        let part = v.part(0, 300, [120, 100, 90, 50]).unwrap();
        assert_eq!(part.dimensions(), (90, 50));
        assert_eq!(part.get_pixel(45, 25), i.get_pixel(165, 125));

        red.save(d.0.join("x.png")).unwrap();
        let v = Viewer::open(&d.0.join("x.png"), "image/png").unwrap();
        assert_eq!(v.render(0, 150).unwrap().dimensions(), (150, 200));
        let part = |width, r| v.part(0, width, r).unwrap().dimensions();
        assert_eq!(part(150, [50, 100, 100, 100]), (100, 100));
        // looked at more closely than it was taken: as it is
        assert_eq!(part(600, [300, 400, 300, 400]), (150, 200));
        assert_eq!(part(600, [590, 790, 10, 10]), (5, 5));
        // to the half of one of its own pixels
        let two =
            image::RgbImage::from_fn(4, 4, |x, _| image::Rgb([if x < 2 { 0 } else { 200 }; 3]));
        let v = Viewer::Picture(Box::new(two));
        let i = v.part(0, 16, [6, 0, 4, 4]).unwrap();
        assert_eq!(i.get_pixel(0, 0).0, [100, 100, 100, 255]);
        std::fs::write(d.0.join("t"), "Grüße\r\nZeile 2").unwrap();
        assert!(
            matches!(Viewer::open(&d.0.join("t"), "text/plain").unwrap(), Viewer::Text(t) if t == "Grüße\nZeile 2")
        );
        std::fs::write(&p, "%PDF-1.4 broken").unwrap();
        assert!(Viewer::open(&p, "").is_err());
    }

    #[test]
    fn sniffs() {
        assert_eq!(sniff(b"%PDF-1.7", "x.txt"), Some("application/pdf"));
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0], "x"), Some("image/jpeg"));
        assert_eq!(sniff(b"hello", "Notes.TXT"), Some("text/plain"));
        assert_eq!(sniff(b"PK", "a.docx"), None);
    }
}
