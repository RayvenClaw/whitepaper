//! Searchable-PDF writer: page image + invisible text layer.
use crate::ocr::Word;
use anyhow::{Result, anyhow, bail};
use image::{DynamicImage, GrayImage, ImageEncoder};
use lopdf::{
    Dictionary, Document, Object, ObjectId, Stream, StringFormat,
    content::{Content, Operation},
    dictionary,
};

#[derive(Clone)]
pub struct PdfPage {
    pub img: DynamicImage,
    /// JPEG bytes that exactly encode `img` (enables lossless passthrough).
    pub jpeg: Option<Vec<u8>>,
    pub words: Vec<Word>,
    /// Physical page size in points; derived from `dpi` when None.
    pub size_pt: Option<(f32, f32)>,
    pub dpi: f32,
}

fn cp1252(s: &str) -> Vec<u8> {
    s.chars()
        .map(|c| match c {
            c if (c as u32) < 128 => c as u8,
            '€' => 0x80,
            'ä' => 0xE4,
            'ö' => 0xF6,
            'ü' => 0xFC,
            'Ä' => 0xC4,
            'Ö' => 0xD6,
            'Ü' => 0xDC,
            'ß' => 0xDF,
            'é' => 0xE9,
            'è' => 0xE8,
            'à' => 0xE0,
            'â' => 0xE2,
            'ê' => 0xEA,
            'î' => 0xEE,
            'ô' => 0xF4,
            'û' => 0xFB,
            'ç' => 0xE7,
            'ñ' => 0xF1,
            'á' => 0xE1,
            'í' => 0xED,
            'ó' => 0xF3,
            'ú' => 0xFA,
            '£' => 0xA3,
            '©' => 0xA9,
            '°' => 0xB0,
            '±' => 0xB1,
            '§' => 0xA7,
            'É' => 0xC9,
            'À' => 0xC0,
            'Ç' => 0xC7,
            '–' => 0x96,
            '—' => 0x97,
            '’' => 0x92,
            '‘' => 0x91,
            '“' => 0x93,
            '”' => 0x94,
            c if (0xA0..=0xFF).contains(&(c as u32)) => c as u32 as u8,
            _ => b'?',
        })
        .collect()
}

fn image_stream(page: &PdfPage) -> Result<Stream> {
    let (w, h) = (page.img.width(), page.img.height());
    if let Some(j) = &page.jpeg {
        let gray = matches!(
            page.img.color(),
            image::ColorType::L8 | image::ColorType::La8
        );
        let dict = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64,
        "ColorSpace" => if gray { "DeviceGray" } else { "DeviceRGB" }, "BitsPerComponent" => 8, "Filter" => "DCTDecode" };
        return Ok(Stream::new(dict, j.clone()));
    }
    let rgb = page.img.to_rgb8();
    let is_gray = rgb.pixels().all(|p| p[0] == p[1] && p[1] == p[2]);
    if !is_gray
        && !matches!(page.img.color(), image::ColorType::L8)
        && page.jpeg.is_none()
        && rgb.len() > 6_000_000
    {
        // large colour images: JPEG q88 keeps files small
        let mut buf = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 88).write_image(
            rgb.as_raw(),
            w,
            h,
            image::ExtendedColorType::Rgb8,
        )?;
        let dict = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64, "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "DCTDecode" };
        return Ok(Stream::new(dict, buf));
    }
    if is_gray {
        let gray = page.img.to_luma8();
        if let Some(s) = fax(&gray) {
            return Ok(s);
        }
    }
    let (data, cs) = if is_gray {
        (page.img.to_luma8().into_raw(), "DeviceGray")
    } else {
        (rgb.into_raw(), "DeviceRGB")
    };
    let dict = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64, "ColorSpace" => cs, "BitsPerComponent" => 8 };
    let mut s = Stream::new(dict, data);
    s.compress()?;
    Ok(s)
}

/// A picture of nothing but black and white the way fax machines send it: nothing is lost, and a page of text
/// takes some 50 KB. `None` for other pictures.
fn fax(img: &GrayImage) -> Option<Stream> {
    let (w, h) = img.dimensions();
    let width = u16::try_from(w).ok().filter(|w| *w > 0)?;
    if h == 0 || !crate::clean::is_two_tone(img) {
        return None;
    }
    let mut enc = fax::encoder::Encoder::new(fax::VecWriter::new());
    for row in img.as_raw().chunks_exact(w as usize) {
        let ink = row.iter().map(|v| match v {
            0 => fax::Color::Black,
            _ => fax::Color::White,
        });
        enc.encode_line(ink, width).ok()?;
    }
    let data = enc.finish().ok()?.finish();
    let dict = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64, "ColorSpace" => "DeviceGray", "BitsPerComponent" => 1,
    "Filter" => "CCITTFaxDecode", "DecodeParms" => dictionary! { "K" => -1, "Columns" => w as i64, "Rows" => h as i64 } };
    Some(Stream::new(dict, data))
}

/// The other way round: what `fax` wrote, and what office scanners make. Anything out of the ordinary is
/// refused, for the caller to have the page drawn.
pub fn read_fax(doc: &Document, s: &Stream, w: u32, h: u32) -> Result<GrayImage> {
    let get = |d: &Dictionary, key: &[u8]| {
        d.get(key)
            .and_then(|o| doc.dereference(o))
            .ok()
            .map(|o| o.1.clone())
    };
    let parms = match get(&s.dict, b"DecodeParms") {
        Some(Object::Dictionary(d)) => d,
        Some(Object::Array(a)) if a.len() == 1 => doc.dereference(&a[0])?.1.as_dict()?.clone(),
        _ => bail!("fax picture without parameters"),
    };
    let number = |key: &[u8]| get(&parms, key).and_then(|o| o.as_i64().ok());
    let is = |key: &[u8]| get(&parms, key).is_some_and(|o| matches!(o, Object::Boolean(true)));
    let plain = get(&s.dict, b"ColorSpace")
        .is_some_and(|c| matches!(c.as_name(), Ok(b"DeviceGray")))
        && !s.dict.has(b"Decode")
        && !is(b"EncodedByteAlign");
    let width = u16::try_from(w).ok().filter(|_| {
        plain
            && number(b"K").is_some_and(|k| k < 0)
            && number(b"Columns").unwrap_or(1728) == w as i64
    });
    let (Some(width), Ok(height)) = (width, u16::try_from(h)) else {
        bail!("unusual fax picture");
    };
    let (ink, paper) = match is(b"BlackIs1") {
        // then the bits are the other way round, and so is what they mean
        true => (255, 0),
        false => (0, 255),
    };
    let mut px = Vec::with_capacity(w as usize * h as usize);
    // the decoder may stumble over damaged data
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        fax::decoder::decode_g4(s.content.iter().copied(), width, Some(height), |line| {
            px.extend(fax::decoder::pels(line, width).map(|c| match c {
                fax::Color::Black => ink,
                fax::Color::White => paper,
            }));
        })
    }));
    if !matches!(done, Ok(Some(()))) {
        bail!("damaged fax picture");
    }
    GrayImage::from_raw(w, h, px).ok_or_else(|| anyhow!("fax picture of another size"))
}

/// A PDF that gets one page after the other. It keeps them as they are stored, which is little beside a page's pixels: a
/// scan of a hundred pages unpacked would fill the memory of most servers.
pub struct Pdf {
    doc: Document,
    pages: ObjectId,
    font: ObjectId,
    kids: Vec<Object>,
}

impl Pdf {
    pub fn new() -> Self {
        let mut doc = Document::with_version("1.5");
        let pages = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        Pdf {
            doc,
            pages,
            font,
            kids: vec![],
        }
    }

    pub fn add(&mut self, p: &PdfPage) -> Result<()> {
        let (pw, ph) = p.size_pt.unwrap_or((
            p.img.width() as f32 * 72.0 / p.dpi,
            p.img.height() as f32 * 72.0 / p.dpi,
        ));
        let scale_x = pw / p.img.width() as f32;
        let scale_y = ph / p.img.height() as f32;
        let img = self.doc.add_object(image_stream(p)?);
        let mut ops = vec![
            Operation::new("q", vec![]),
            Operation::new(
                "cm",
                vec![pw.into(), 0.into(), 0.into(), ph.into(), 0.into(), 0.into()],
            ),
            Operation::new("Do", vec!["Im0".into()]),
            Operation::new("Q", vec![]),
            Operation::new("BT", vec![]),
            Operation::new("Tr", vec![3.into()]),
        ];
        for w in &p.words {
            let t = cp1252(&w.text);
            if t.is_empty() {
                continue;
            }
            let fs = (w.h * scale_y).max(1.0);
            let natural = t.len() as f32 * fs * 0.52;
            let tz = ((w.w * scale_x) / natural * 100.0).clamp(10.0, 400.0);
            let x = w.x * scale_x;
            let y = ph - (w.y + w.h) * scale_y + fs * 0.2;
            ops.push(Operation::new("Tf", vec!["F1".into(), fs.into()]));
            ops.push(Operation::new("Tz", vec![tz.into()]));
            ops.push(Operation::new(
                "Tm",
                vec![1.into(), 0.into(), 0.into(), 1.into(), x.into(), y.into()],
            ));
            ops.push(Operation::new(
                "Tj",
                vec![Object::String(t, StringFormat::Literal)],
            ));
        }
        ops.push(Operation::new("ET", vec![]));
        let mut content = Stream::new(dictionary! {}, Content { operations: ops }.encode()?);
        content.compress()?;
        let content = self.doc.add_object(content);
        let page = self.doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => self.pages, "MediaBox" => vec![0.into(), 0.into(), pw.into(), ph.into()], "Contents" => content,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img }, "Font" => dictionary! { "F1" => self.font } },
        });
        self.kids.push(Object::Reference(page));
        Ok(())
    }

    pub fn finish(mut self, title: &str) -> Result<Vec<u8>> {
        let n = self.kids.len() as i64;
        self.doc.objects.insert(
            self.pages,
            Object::Dictionary(
                dictionary! { "Type" => "Pages", "Kids" => self.kids, "Count" => n },
            ),
        );
        let catalog = self
            .doc
            .add_object(dictionary! { "Type" => "Catalog", "Pages" => self.pages });
        let info = self.doc.add_object(dictionary! { "Title" => Object::String(cp1252(title), StringFormat::Literal), "Producer" => Object::string_literal("whitepaper") });
        self.doc.trailer.set("Root", catalog);
        self.doc.trailer.set("Info", info);
        let mut out = vec![];
        self.doc.save_to(&mut out)?;
        Ok(out)
    }
}

/// A PDF of these pages.
#[cfg(test)]
pub fn build(pages: &[PdfPage], title: &str) -> Result<Vec<u8>> {
    let mut pdf = Pdf::new();
    pages.iter().try_for_each(|p| pdf.add(p))?;
    pdf.finish(title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Luma;

    #[test]
    fn black_and_white_pages_are_stored_small_and_without_loss() {
        // starts with black, white and changes at every kind of distance
        let img = GrayImage::from_fn(1003, 700, |x, y| {
            let ink = (y % 3 == 0 && x < 40)
                || (x * x / 97 + y) % 31 < 4
                || (200..210).contains(&y)
                || (x > 900 && y > 300);
            Luma([if ink { 0 } else { 255 }])
        });
        let page = PdfPage {
            img: DynamicImage::ImageLuma8(img.clone()),
            jpeg: None,
            words: vec![],
            size_pt: None,
            dpi: 100.0,
        };
        let s = image_stream(&page).unwrap();
        assert_eq!(
            s.dict.get(b"BitsPerComponent").unwrap().as_i64().unwrap(),
            1
        );
        let doc = Document::new();
        let read = |s: &Stream| read_fax(&doc, s, 1003, 700);
        assert!(read(&s).unwrap() == img, "read as something else");
        // cut short, and what this does not know
        for bad in [&s.content[..s.content.len() / 2], &[]] {
            let bad = Stream::new(s.dict.clone(), bad.to_vec());
            assert!(read(&bad).is_err(), "{} bytes", bad.content.len());
        }
        // noise may look like something, but does no harm
        for v in 0..=255u8 {
            let _ = read(&Stream::new(s.dict.clone(), vec![v; 99]));
        }
        for (key, value) in [
            ("Decode", vec![1.into(), 0.into()].into()),
            ("ColorSpace", "Indexed".into()),
        ] {
            let mut odd = s.clone();
            odd.dict.set(key, Object::clone(&value));
            assert!(read(&odd).is_err(), "{key}");
        }
        // anything between black and white is kept as it is
        let gray = GrayImage::from_pixel(20, 20, Luma([99]));
        assert!(fax(&gray).is_none());
    }
}
