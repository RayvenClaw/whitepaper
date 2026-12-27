//! What pages of a PDF look like and say, through a dynamically loaded pdfium. It is optional: without the library text is
//! read in a simpler way, and callers fall back to placeholders for pictures.
use anyhow::{Result, anyhow};
use image::DynamicImage;
use lopdf::{Dictionary, Document, Object, ObjectId};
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

/// What a page says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageText {
    /// The text of the page itself.
    pub printed: String,
    /// What people filled in: values of form fields, and text they put on the page with a PDF program.
    pub filled_in: Vec<String>,
    /// All of it, as people read it.
    pub all: String,
}

/// A text, and after it what was filled in and is not there yet.
pub fn with_filled_in(text: &str, filled_in: &[String]) -> String {
    let words = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = text.to_string();
    for v in filled_in {
        if !words(&out).contains(&words(v)) {
            out += if out.is_empty() { "" } else { "\n" };
            out += v.trim();
        }
    }
    out
}

/// The text of every page.
pub fn page_texts<'a>(
    pdf: &[u8],
    doc: &Document,
    pages: impl Iterator<Item = (&'a u32, &'a ObjectId)>,
) -> Vec<PageText> {
    let pages: Vec<(u32, ObjectId, Vec<String>)> = pages
        .map(|(n, id)| (*n, *id, filled_in(doc, *id)))
        .collect();
    let forms: Vec<bool> = pages.iter().map(|p| !p.2.is_empty()).collect();
    let mut read = texts(pdf, &forms)
        .inspect_err(|e| tracing::debug!("reading text without pdfium: {e:#}"))
        .unwrap_or_default()
        .into_iter();
    pages
        .into_iter()
        .map(|(number, id, filled_in)| {
            let (printed, all) = read.next().unwrap_or_else(|| {
                let t = simple_text(doc, number);
                (t.clone(), t)
            });
            let printed = crate::pdfgen::old_layer(doc, id).unwrap_or(printed);
            // merging the fields must not cost anything of the page
            let length = |t: &str| t.chars().filter(|c| !c.is_whitespace()).count();
            let base = match length(&all) > length(&printed) {
                true => &all,
                false => &printed,
            };
            PageText {
                all: with_filled_in(base, &filled_in),
                printed,
                filled_in,
            }
        })
        .collect()
}

/// The values of a page's form fields and the texts put on it, if they can be seen.
fn filled_in(doc: &Document, page: ObjectId) -> Vec<String> {
    let get = |d: &Dictionary, key: &[u8]| {
        let o = doc.dereference(d.get(key).ok()?).ok()?.1;
        Some(o.clone())
    };
    // a field's value may stand in the field it belongs to
    let inherited = |d: &Dictionary, key: &[u8]| {
        let mut d = d.clone();
        for _ in 0..16 {
            if let Some(v) = get(&d, key) {
                return Some(v);
            }
            d = get(&d, b"Parent")?.as_dict().ok()?.clone();
        }
        None
    };
    let annotations = doc
        .get_dictionary(page)
        .ok()
        .and_then(|p| get(p, b"Annots"));
    let mut out = vec![];
    let list = match annotations {
        Some(Object::Array(a)) => a,
        _ => return out,
    };
    // no form has more
    for a in list.iter().take(5000) {
        let Ok((_, Object::Dictionary(a))) = doc.dereference(a) else {
            continue;
        };
        let number = |o: Option<Object>| o.and_then(|o| o.as_i64().ok()).unwrap_or(0);
        // hidden, or not to be seen on a screen
        if number(get(a, b"F")) & (2 | 32) != 0 {
            continue;
        }
        let kind = get(a, b"Subtype");
        let value = match kind.as_ref().and_then(|k| k.as_name().ok()) {
            Some(b"FreeText") => get(a, b"Contents"),
            Some(b"Widget") => {
                let kind = inherited(a, b"FT");
                let text = matches!(
                    kind.as_ref().and_then(|k| k.as_name().ok()),
                    Some(b"Tx" | b"Ch")
                );
                let password = number(inherited(a, b"Ff")) & (1 << 13) != 0;
                (text && !password).then(|| inherited(a, b"V")).flatten()
            }
            _ => None,
        };
        let values = match value {
            Some(Object::Array(v)) => v,
            Some(v) => vec![v],
            None => continue,
        };
        for v in values {
            if let Ok(t) = lopdf::decode_text_string(&v) {
                let t = t.replace("\r\n", "\n").replace(['\r', '\0'], "\n");
                if !t.trim().is_empty() {
                    out.push(t.trim().to_string());
                }
            }
        }
    }
    out
}

/// The text of a page without pdfium: the words as they come, no matter where they are.
pub fn simple_text(doc: &Document, page: u32) -> String {
    doc.extract_text_with_limit(&[page], MAX_CONTENT)
        .unwrap_or_default()
}

/// Of each page the text, and for those with `forms` also the text with what is in the fields, where it is.
fn texts(pdf: &[u8], forms: &[bool]) -> Result<Vec<(String, String)>> {
    let read = |page: &PdfPage| {
        // not `text.all()`: that leaves out what lies outside a rectangle which is wrong for turned or cropped pages
        page.text()
            .map(|t| tidy(t.chars().iter().map(|c| c.unicode_value())))
            .unwrap_or_default()
    };
    with(|p| {
        let doc = p.load_pdf_from_byte_slice(pdf, None)?;
        Ok(doc
            .pages()
            .iter()
            .enumerate()
            .map(|(i, mut page)| {
                let printed = read(&page);
                // only in memory
                let all = match forms.get(i) == Some(&true) && page.flatten().is_ok() {
                    true => read(&page),
                    false => String::new(),
                };
                (printed, all)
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
    use super::*;
    use lopdf::dictionary;

    #[test]
    fn what_people_filled_in_is_part_of_the_text() {
        let page = crate::pdfgen::PdfPage {
            img: DynamicImage::new_luma8(10, 10),
            jpeg: None,
            words: vec![],
            size_pt: Some((600.0, 800.0)),
            dpi: 72.0,
        };
        let pdf = crate::pdfgen::build(&[page.clone(), page], "t").unwrap();
        let mut doc = Document::load_mem(&pdf).unwrap();
        let first = doc.get_pages()[&1];
        crate::pdfgen::tests::write_text(&mut doc, first, "Name: Betrag: 5 EUR");
        let rect: Object = vec![10.into(), 10.into(), 90.into(), 30.into()].into();
        let widget = |kind: &str, value: Object| dictionary! { "Type" => "Annot", "Subtype" => "Widget", "Rect" => rect.clone(), "FT" => kind, "V" => value };
        let text = lopdf::text_string;
        let parent = doc.add_object(dictionary! { "FT" => "Tx", "V" => text("Straße 5\rWien") });
        let mut hidden = widget("Tx", text("hidden"));
        hidden.set("F", 2);
        let mut password = widget("Tx", text("secret"));
        password.set("Ff", 1 << 13);
        let fields = [
            widget("Tx", text("Müller")),
            widget("Ch", vec![text("a choice"), text("5 EUR")].into()),
            dictionary! { "Subtype" => "Widget", "Rect" => rect.clone(), "Parent" => parent },
            dictionary! { "Subtype" => "FreeText", "Rect" => rect.clone(), "Contents" => text("put on it") },
            hidden,
            password,
            widget("Btn", "Yes".into()),
            widget("Tx", text(" ")),
            dictionary! { "Subtype" => "Text", "Rect" => rect.clone(), "Contents" => text("a comment") },
        ];
        let fields: Vec<Object> = fields
            .into_iter()
            .map(|f| doc.add_object(f).into())
            .collect();
        doc.get_dictionary_mut(first).unwrap().set("Annots", fields);
        let mut pdf = vec![];
        doc.save_to(&mut pdf).unwrap();
        let read = page_texts(&pdf, &doc, doc.get_pages().iter());
        assert_eq!(read[0].printed, "Name: Betrag: 5 EUR");
        let mut all: Vec<&str> = read[0].all.lines().collect();
        assert_eq!(all.remove(0), "Name: Betrag: 5 EUR");
        assert_eq!(all, ["Müller", "a choice", "Straße 5", "Wien", "put on it"]);
        assert_eq!(read[1], PageText::default());
    }

    #[test]
    fn letters_become_lines_of_text() {
        let units = |s: &str| s.encode_utf16().map(u32::from).collect::<Vec<_>>();
        let text = units("Rech\u{2}\r\nnung \r\n\r\nfür 😀\0\r\n");
        assert_eq!(tidy(text.into_iter()), "Rech-\nnung\n\nfür 😀");
        assert_eq!(tidy([0x1F600].into_iter()), "😀");
    }
}
