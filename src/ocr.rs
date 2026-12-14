//! Local neural OCR (ocrs on the rten runtime). Fully offline: models are read from disk.
use anyhow::{anyhow, Context, Result};
use image::{DynamicImage, RgbImage};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use rten::Model;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Word { pub text: String, pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

#[derive(Clone, Debug, Default)]
pub struct PageOcr { pub words: Vec<Word>, pub text: String, pub confidence: f32 }

pub struct Engine { inner: OcrEngine }

impl Engine {
    pub fn load(dir: &Path) -> Result<Self> {
        let det = dir.join("text-detection.onnx");
        let rec = dir.join("text-recognition.onnx");
        for p in [&det, &rec] {
            if !p.exists() { return Err(anyhow!("OCR model {} not found (expected in {})", p.file_name().unwrap().to_string_lossy(), dir.display())); }
        }
        let inner = OcrEngine::new(OcrEngineParams {
            detection_model: Some(Model::load_file(&det).context("loading detection model")?),
            recognition_model: Some(Model::load_file(&rec).context("loading recognition model")?),
            ..Default::default()
        }).map_err(|e| anyhow!("initialising OCR engine: {e}"))?;
        Ok(Self { inner })
    }

    fn run(&self, img: &RgbImage) -> Result<PageOcr> {
        let src = ImageSource::from_bytes(img.as_raw(), img.dimensions()).map_err(|e| anyhow!("{e}"))?;
        let input = self.inner.prepare_input(src).map_err(|e| anyhow!("{e}"))?;
        let words = self.inner.detect_words(&input).map_err(|e| anyhow!("{e}"))?;
        let lines = self.inner.find_text_lines(&input, &words);
        let texts = self.inner.recognize_text(&input, &lines).map_err(|e| anyhow!("{e}"))?;
        let mut out = PageOcr::default();
        for line in texts.iter().flatten() {
            let s = line.to_string();
            if s.trim().chars().count() < 2 { continue; }
            for w in line.words() {
                let r = w.bounding_rect();
                out.words.push(Word { text: w.to_string(), x: r.left() as f32, y: r.top() as f32, w: r.width() as f32, h: r.height() as f32 });
            }
            out.text.push_str(s.trim());
            out.text.push('\n');
        }
        out.confidence = plausibility(&out.text);
        Ok(out)
    }

    /// OCR a page; if the text looks implausible, try the other three orientations.
    /// Returns the OCR result and the number of 90° clockwise turns applied to the input.
    pub fn recognize(&self, img: &DynamicImage) -> Result<(PageOcr, u8)> {
        let rgb = img.to_rgb8();
        let first = self.run(&rgb)?;
        if first.confidence >= 0.6 || first.text.trim().is_empty() && rgb.width() < 64 { return Ok((first, 0)); }
        let mut best = (first, 0u8);
        for turns in 1..4u8 {
            let rot = match turns { 1 => image::imageops::rotate90(&rgb), 2 => image::imageops::rotate180(&rgb), _ => image::imageops::rotate270(&rgb) };
            let cand = self.run(&rot)?;
            if cand.confidence > best.0.confidence + 0.15 { best = (cand, turns); }
        }
        Ok(best)
    }
}

/// Fraction of characters that sit in plausible words (>=3 letters, containing a vowel or digit).
pub fn plausibility(text: &str) -> f32 {
    let (mut good, mut total) = (0usize, 0usize);
    for w in text.split_whitespace() {
        let n = w.chars().count();
        total += n;
        let letters = w.chars().filter(|c| c.is_alphabetic()).count();
        let vowel = w.chars().any(|c| "aeiouyäöüéèàáíóúAEIOUY".contains(c));
        let digits = w.chars().filter(|c| c.is_ascii_digit()).count();
        if (letters >= 3 && vowel) || digits >= 2 || (n <= 2 && letters >= 1) { good += n; }
    }
    if total == 0 { 0.0 } else { good as f32 / total as f32 }
}
