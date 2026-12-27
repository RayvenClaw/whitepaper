//! What pages of a PDF look like and say, through a dynamically loaded pdfium. It is optional: without the library text is
//! read in a simpler way, and callers fall back to placeholders for pictures.
use anyhow::{Result, anyhow};
use image::DynamicImage;
use lopdf::{Document, ObjectId};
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

/// Bytes a page's content may unpack to: a few kilobytes can become gigabytes.
const MAX_CONTENT: usize = 64 << 20;

/// The text of every page.
pub fn page_texts<'a>(
    pdf: &[u8],
    doc: &Document,
    pages: impl Iterator<Item = (&'a u32, &'a ObjectId)>,
) -> Vec<String> {
    let read = texts(pdf)
        .inspect_err(|e| tracing::debug!("reading text without pdfium: {e:#}"))
        .unwrap_or_default();
    pages
        .enumerate()
        .map(|(i, (number, id))| {
            crate::pdfgen::old_layer(doc, *id).unwrap_or_else(|| match read.get(i) {
                Some(t) => t.clone(),
                None => simple_text(doc, *number),
            })
        })
        .collect()
}

/// The text of a page without pdfium: the words as they come, no matter where they are.
pub fn simple_text(doc: &Document, page: u32) -> String {
    doc.extract_text_with_limit(&[page], MAX_CONTENT)
        .unwrap_or_default()
}

fn texts(pdf: &[u8]) -> Result<Vec<String>> {
    with(|p| {
        let doc = p.load_pdf_from_byte_slice(pdf, None)?;
        let pages = doc.pages();
        // not `text.all()`: that leaves out what lies outside a rectangle which is wrong for turned or cropped pages
        Ok(pages
            .iter()
            .map(|page| {
                page.text()
                    .map(|t| tidy(t.chars().iter().map(|c| c.unicode_value())))
                    .unwrap_or_default()
            })
            .collect())
    })
}

/// Text from what pdfium gives for each letter, which are parts of UTF-16.
fn tidy(letters: impl Iterator<Item = u32>) -> String {
    let mut units = vec![];
    for v in letters {
        match u16::try_from(v) {
            // a hyphen at the end of a line
            Ok(0x02 | 0xFFFE) => units.push(u16::from(b'-')),
            Ok(0x00 | 0x0D | 0xAD | 0xFEFF) => {}
            Ok(u) => units.push(u),
            Err(_) => units.extend(
                char::from_u32(v)
                    .unwrap_or('\u{FFFD}')
                    .encode_utf16(&mut [0; 2])
                    .iter(),
            ),
        }
    }
    let text = String::from_utf16_lossy(&units);
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n").trim().to_string()
}

/// Every letter of a page, and where its line begins below it.
#[cfg(test)]
pub fn letters(pdf: &[u8], page: i32) -> Vec<(char, f32, f32)> {
    with(|p| {
        let doc = p.load_pdf_from_byte_slice(pdf, None)?;
        let page = doc.pages().get(page)?;
        let all = page.text()?;
        Ok(all
            .chars()
            .iter()
            .filter_map(|c| {
                Some((
                    c.unicode_char()?,
                    c.origin_x().ok()?.value,
                    c.origin_y().ok()?.value,
                ))
            })
            .collect())
    })
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::tidy;

    #[test]
    fn letters_become_lines_of_text() {
        let units = |s: &str| s.encode_utf16().map(u32::from).collect::<Vec<_>>();
        let text = units("Rech\u{2}\r\nnung \r\n\r\nfür 😀\0\r\n");
        assert_eq!(tidy(text.into_iter()), "Rech-\nnung\n\nfür 😀");
        assert_eq!(tidy([0x1F600].into_iter()), "😀");
    }
}
