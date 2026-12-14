//! PDF page rasterising through a dynamically loaded pdfium (optional: only used for thumbnails of
//! text PDFs and for scanned pages that carry no embedded image). Without the library everything
//! else keeps working; callers fall back to placeholders.
use anyhow::{Result, anyhow};
use image::DynamicImage;
use pdfium_render::prelude::*;
use std::sync::{Mutex, OnceLock};

static PDFIUM: OnceLock<Mutex<Option<Pdfium>>> = OnceLock::new();

fn candidates() -> Vec<String> {
    let mut v = vec![];
    if let Ok(p) = std::env::var("PAPERLESS_PDFIUM_LIB") {
        v.push(p);
    }
    v.extend(["/opt/whitepaper/lib".into(), "./lib".into(), ".".into()]);
    v
}

fn load() -> Option<Pdfium> {
    for c in candidates() {
        let path = std::path::Path::new(&c);
        let lib = if path.is_file() {
            c.clone()
        } else {
            Pdfium::pdfium_platform_library_name_at_path(&format!("{c}/"))
                .to_string_lossy()
                .to_string()
        };
        if let Ok(b) = Pdfium::bind_to_library(lib) {
            return Some(Pdfium::new(b));
        }
    }
    Pdfium::bind_to_system_library().ok().map(Pdfium::new)
}

fn with<T>(f: impl FnOnce(&Pdfium) -> Result<T>) -> Result<T> {
    let guard = PDFIUM.get_or_init(|| Mutex::new(load()));
    let g = guard.lock().map_err(|_| anyhow!("pdfium lock poisoned"))?;
    match g.as_ref() {
        Some(p) => f(p),
        None => Err(anyhow!("pdfium library not available")),
    }
}

pub fn available() -> bool {
    with(|_| Ok(())).is_ok()
}

/// Render page `index` (0-based) to an image `width` pixels wide.
pub fn render_page(pdf: &[u8], index: i32, width: u32) -> Result<DynamicImage> {
    with(|p| {
        let doc = p.load_pdf_from_byte_slice(pdf, None)?;
        let page = doc.pages().get(index)?;
        let bitmap = page.render_with_config(
            &PdfRenderConfig::new()
                .set_target_width(width as i32)
                .set_maximum_height((width * 3) as i32)
                .rotate_if_landscape(PdfPageRenderRotation::None, false),
        )?;
        Ok(bitmap.as_image()?)
    })
}
