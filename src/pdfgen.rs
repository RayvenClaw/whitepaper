//! Searchable-PDF writer: page image + invisible text layer.
use crate::ocr::Word;
use anyhow::{Result, anyhow, bail};
use image::{DynamicImage, GrayImage, ImageEncoder};
use lopdf::{
    Dictionary, Document, Object, ObjectId, Stream, StringFormat,
    content::{Content, Operation},
    dictionary, text_string,
};
use std::collections::HashMap;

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

/// Characters of a font whose letters show nothing. A scan's text lies over its picture, to be found, marked and copied;
/// how it looks is up to the picture. So one empty letter will do for all characters of all languages, and each of them is
/// as wide as this says: a word covers exactly its place on the page.
pub struct Glyphs {
    font: ObjectId,
    /// Each character's number in the file, counted from 1.
    numbers: HashMap<char, u16>,
    chars: Vec<char>,
}

/// Made by scripts/blank_font.py.
const BLANK: &[u8] = include_bytes!("blank.ttf");
/// Width of every letter, as a part of the size of the font.
const WIDE: f32 = 0.5;
/// How far below the line the letters reach, likewise.
const BELOW: f32 = 0.2;

impl Glyphs {
    pub fn new(doc: &mut Document) -> Self {
        Glyphs {
            font: doc.new_object_id(),
            numbers: HashMap::new(),
            chars: vec![],
        }
    }

    pub fn font(&self) -> ObjectId {
        self.font
    }

    /// The text as it is written into the file, and how many letters that is.
    fn encode(&mut self, text: &str) -> (Object, usize) {
        let mut out = vec![];
        for c in text.chars().filter(|c| !c.is_control()) {
            let next = self.chars.len() + 1;
            let number = match self.numbers.get(&c) {
                Some(n) => *n,
                // no page has so many different ones
                None if next > u16::MAX as usize => continue,
                None => {
                    self.chars.push(c);
                    self.numbers.insert(c, next as u16);
                    next as u16
                }
            };
            out.extend(number.to_be_bytes());
        }
        let n = out.len() / 2;
        (Object::String(out, StringFormat::Hexadecimal), n)
    }

    /// Writes the words of a page, `at` points for a pixel, on a page `height` points high.
    pub fn layer(&mut self, words: &[Word], at: (f32, f32), height: f32) -> Vec<Operation> {
        let num = |v: f32| Object::Real((f64::from(v) * 100.0).round() / 100.0);
        let mut ops = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tr", vec![3.into()]),
        ];
        // as wide as this on the page
        let stretch = |width: f32, letters: usize, size: f32| {
            num((width * at.0 / (letters as f32 * size * WIDE) * 100.0).clamp(1.0, 2000.0))
        };
        for line in words.chunk_by(|a, b| a.line == b.line) {
            let top = line.iter().map(|w| w.y).fold(f32::MAX, f32::min);
            let bottom = line.iter().map(|w| w.y + w.h).fold(0.0, f32::max);
            let tallest = line.iter().map(|w| w.h).fold(0.0, f32::max);
            // the words of a line stand on it together, unless it runs up or down
            let straight = bottom - top <= 1.6 * tallest;
            for (i, w) in line.iter().enumerate() {
                let (end, h) = match straight {
                    true => (bottom, bottom - top),
                    false => (w.y + w.h, w.h),
                };
                let size = (h * at.1).max(1.0);
                let (text, letters) = self.encode(&w.text);
                if letters == 0 {
                    continue;
                }
                let (x, y) = (w.x * at.0, height - end * at.1 + size * BELOW);
                ops.push(Operation::new("Tf", vec![FONT.into(), num(size)]));
                ops.push(Operation::new("Tz", vec![stretch(w.w, letters, size)]));
                ops.push(Operation::new(
                    "Tm",
                    vec![1.into(), 0.into(), 0.into(), 1.into(), num(x), num(y)],
                ));
                ops.push(Operation::new("Tj", vec![text]));
                // the space up to the next word
                if let Some(next) = line.get(i + 1) {
                    let gap = Some(next.x - w.x - w.w).filter(|g| *g > 0.0);
                    let width = gap.unwrap_or(h * BELOW);
                    ops.push(Operation::new("Tz", vec![stretch(width, 1, size)]));
                    ops.push(Operation::new("Tj", vec![self.encode(" ").0]));
                }
            }
        }
        ops.push(Operation::new("ET", vec![]));
        ops
    }

    /// Puts the font into the file. Call it when all pages have their text.
    pub fn finish(self, doc: &mut Document) -> Result<()> {
        let packed = |dict: Dictionary, data: Vec<u8>| -> Result<Stream> {
            let mut s = Stream::new(dict, data);
            s.compress()?;
            Ok(s)
        };
        let file = packed(
            dictionary! { "Length1" => BLANK.len() as i64 },
            BLANK.to_vec(),
        )?;
        let file = doc.add_object(file);
        let descriptor = doc.add_object(dictionary! {
            "Type" => "FontDescriptor", "FontName" => "Blank", "Flags" => 4, "FontBBox" => vec![0.into(), (-200).into(), 500.into(), 800.into()],
            "ItalicAngle" => 0, "Ascent" => 800, "Descent" => -200, "CapHeight" => 700, "StemV" => 80, "FontFile2" => file,
        });
        // every number stands for the font's only letter
        let letters = packed(dictionary! {}, [0, 1].repeat(self.chars.len() + 1))?;
        let letters = doc.add_object(letters);
        let cid = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "Blank",
            "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
            "FontDescriptor" => descriptor, "DW" => (WIDE * 1000.0) as i64, "CIDToGIDMap" => letters,
        });
        let meaning = doc.add_object(packed(dictionary! {}, self.meaning().into_bytes())?);
        doc.objects.insert(
            self.font,
            Object::Dictionary(dictionary! {
                "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Blank", "Encoding" => "Identity-H",
                "DescendantFonts" => vec![cid.into()], "ToUnicode" => meaning,
            }),
        );
        Ok(())
    }

    /// Says which character each number is.
    fn meaning(&self) -> String {
        let mut s = String::from(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        let all: Vec<(usize, &char)> = (1..).zip(&self.chars).collect();
        // more in one part are not allowed
        for some in all.chunks(100) {
            s += &format!("{} beginbfchar\n", some.len());
            for (number, c) in some {
                s += &format!("<{number:04X}> <");
                for unit in c.encode_utf16(&mut [0; 2]) {
                    s += &format!("{unit:04X}");
                }
                s += ">\n";
            }
            s += "endbfchar\n";
        }
        s + "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n"
    }
}

/// The file of a PDF that was changed: without what nothing refers to any more.
pub fn packed(mut doc: Document) -> Result<Vec<u8>> {
    doc.prune_objects();
    // the file says how many objects it has
    doc.max_id = doc.objects.keys().map(|k| k.0).max().unwrap_or(0);
    doc.compress();
    let mut out = vec![];
    doc.save_to(&mut out)?;
    Ok(out)
}

/// What the font is called on the pages.
pub const FONT: &str = "BlankText";

/// The text up to version 0.11.1 this program put over scans, which had no spaces and guessed how wide the words are, so
/// that other programs read some of them as one. `None` for any other page.
pub fn old_layer(doc: &Document, page: ObjectId) -> Option<String> {
    let fonts = doc.get_page_fonts(page).ok()?;
    let ours = fonts.len() == 1
        && fonts.get(b"F1".as_slice()).is_some_and(|f| {
            f.get(b"BaseFont").and_then(|n| n.as_name()).ok() == Some(b"Helvetica")
        });
    if !ours {
        return None;
    }
    let content = doc.get_page_content_with_limit(page, 64 << 20).ok()?;
    let content = Content::decode(&content).ok()?;
    let mut out = String::new();
    let (mut size, mut place, mut last) = (0.0f32, None, None);
    let mut hidden = false;
    let number = |o: Option<&Object>| o.and_then(|o| o.as_float().ok());
    for op in &content.operations {
        match op.operator.as_str() {
            "Tr" => hidden = matches!(op.operands.first(), Some(Object::Integer(3))),
            "Tf" => size = number(op.operands.get(1))?,
            "Tm" => place = number(op.operands.get(5)),
            "Tj" => {
                // each word was put to its own place
                let y = place.take().filter(|_| hidden)?;
                let Some(Object::String(word, _)) = op.operands.first() else {
                    return None;
                };
                match last.replace(y) {
                    Some(before) if f32::abs(y - before) > 0.6 * size => out.push('\n'),
                    Some(_) => out.push(' '),
                    None => {}
                }
                out.extend(word.iter().map(|b| match b {
                    0x80 => '€',
                    0x91 => '‘',
                    0x92 => '’',
                    0x93 => '“',
                    0x94 => '”',
                    0x96 => '–',
                    0x97 => '—',
                    b => *b as char,
                }));
            }
            "Td" | "TD" | "T*" | "TJ" | "'" | "\"" => return None,
            _ => {}
        }
    }
    (!out.is_empty()).then_some(out)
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
    glyphs: Glyphs,
    kids: Vec<Object>,
}

impl Pdf {
    pub fn new() -> Self {
        let mut doc = Document::with_version("1.5");
        let pages = doc.new_object_id();
        let glyphs = Glyphs::new(&mut doc);
        Pdf {
            doc,
            pages,
            glyphs,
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
        ];
        ops.extend(self.glyphs.layer(&p.words, (scale_x, scale_y), ph));
        let mut content = Stream::new(dictionary! {}, Content { operations: ops }.encode()?);
        content.compress()?;
        let content = self.doc.add_object(content);
        let page = self.doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => self.pages, "MediaBox" => vec![0.into(), 0.into(), pw.into(), ph.into()], "Contents" => content,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img }, "Font" => dictionary! { FONT => self.glyphs.font() } },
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
        self.glyphs.finish(&mut self.doc)?;
        let info = self.doc.add_object(dictionary! { "Title" => text_string(title), "Producer" => Object::string_literal("whitepaper") });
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
pub mod tests {
    use super::*;
    use crate::render::{page_texts, simple_text};
    use image::Luma;

    /// Puts a text that can be seen in the place of a page.
    pub fn write_text(doc: &mut Document, page: ObjectId, text: &str) {
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let content = format!("BT /Real 12 Tf 50 700 Td ({text}) Tj ET");
        let content = doc.add_object(Stream::new(dictionary! {}, content.into()));
        let page = doc.get_dictionary_mut(page).unwrap();
        page.set("Contents", content);
        page.set(
            "Resources",
            dictionary! { "Font" => dictionary! { "Real" => font } },
        );
    }

    /// Words of lines, set close and with letters as wide as they are in print.
    pub fn words(lines: &[&str]) -> Vec<Word> {
        let mut out = vec![];
        for (n, line) in lines.iter().enumerate() {
            let mut x = 40.0;
            for word in line.split(' ') {
                let w = word.chars().count() as f32 * 17.0;
                out.push(Word {
                    text: word.into(),
                    x,
                    y: 100.0 + 50.0 * n as f32,
                    w,
                    h: if word.contains(['g', 'y', 'p']) {
                        32.0
                    } else {
                        26.0
                    },
                    conf: 0.9,
                    line: n as u32,
                });
                x += w + 6.0;
            }
        }
        out
    }

    fn page(words: Vec<Word>) -> PdfPage {
        PdfPage {
            img: DynamicImage::new_luma8(1200, 1600),
            jpeg: None,
            words,
            size_pt: Some((600.0, 800.0)),
            dpi: 144.0,
        }
    }

    #[test]
    fn a_scan_keeps_its_words_apart_in_every_language() {
        let lines = [
            "Sehr geehrte Frau Müller, die Miete für Mai 2025",
            "Zażółć gęślą jaźń. Ελληνικά, Москва",
            "Ñandú „quoted“ 1.234,56 € 日本 😀",
        ];
        let pdf = build(&[page(words(&lines)), page(vec![])], "Žluťoučký kůň").unwrap();
        let doc = Document::load_mem(&pdf).unwrap();
        let pages = doc.get_pages();
        let read = page_texts(&pdf, &doc, pages.iter());
        assert_eq!(
            (&read[0].all, &read[0].printed),
            (&lines.join("\n"), &lines.join("\n"))
        );
        assert_eq!(read[1], Default::default());
        // likewise without pdfium, but for the lines
        let simple = simple_text(&doc, 1);
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            flat(&simple).replace(' ', ""),
            flat(&lines.join(" ")).replace(' ', "")
        );
    }

    #[test]
    fn the_text_older_versions_wrote_is_read_word_by_word() {
        let mut doc = Document::load_mem(&build(&[page(vec![])], "t").unwrap()).unwrap();
        let id = doc.get_pages()[&1];
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let word =
            |x: i32, y: i32, w: &str| format!("/F1 12 Tf 130 Tz 1 0 0 1 {x} {y} Tm ({w}) Tj\n");
        let text = format!(
            "BT 3 Tr\n{}{}{}ET",
            word(50, 700, "Rechnung"),
            word(101, 702, "Nr."),
            word(50, 680, "2025")
        );
        let content = doc.add_object(Stream::new(dictionary! {}, text.into()));
        let page = doc.get_dictionary_mut(id).unwrap();
        page.set("Contents", content);
        page.set(
            "Resources",
            dictionary! { "Font" => dictionary! { "F1" => font } },
        );
        assert_eq!(old_layer(&doc, id).unwrap(), "Rechnung Nr.\n2025");
        write_text(&mut doc, id, "Visible text");
        assert_eq!(old_layer(&doc, id), None);
    }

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
