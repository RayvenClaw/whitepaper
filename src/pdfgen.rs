//! Searchable-PDF writer: page image + invisible text layer.
use crate::ocr::Word;
use anyhow::Result;
use image::{DynamicImage, ImageEncoder};
use lopdf::{
    Document, Object, Stream, StringFormat,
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

pub fn build(pages: &[PdfPage], title: &str) -> Result<Vec<u8>> {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let mut kids = vec![];
    for p in pages {
        let (pw, ph) = p.size_pt.unwrap_or((
            p.img.width() as f32 * 72.0 / p.dpi,
            p.img.height() as f32 * 72.0 / p.dpi,
        ));
        let scale_x = pw / p.img.width() as f32;
        let scale_y = ph / p.img.height() as f32;
        let img_id = doc.add_object(image_stream(p)?);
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
        let mut cs = Stream::new(dictionary! {}, Content { operations: ops }.encode()?);
        cs.compress()?;
        let content_id = doc.add_object(cs);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), pw.into(), ph.into()], "Contents" => content_id,
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => img_id }, "Font" => dictionary! { "F1" => font_id } },
        });
        kids.push(Object::Reference(page_id));
    }
    let n = kids.len() as i64;
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => n }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    let info = doc.add_object(dictionary! { "Title" => Object::String(cp1252(title), StringFormat::Literal), "Producer" => Object::string_literal("whitepaper") });
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);
    let mut out = vec![];
    doc.save_to(&mut out)?;
    Ok(out)
}
