//! Local neural OCR (ocrs on the rten runtime). Fully offline: models are read from disk.
use anyhow::{Context, Result, anyhow, bail};
use image::{DynamicImage, RgbImage};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use rten::Model;
use std::path::Path;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PageOcr {
    pub words: Vec<Word>,
    pub text: String,
    pub confidence: f32,
}

/// The neural OCR engine, running inside the worker process.
struct LocalEngine {
    inner: OcrEngine,
}

impl LocalEngine {
    fn load(dir: &Path) -> Result<Self> {
        let det = dir.join("text-detection.onnx");
        let rec = dir.join("text-recognition.onnx");
        for p in [&det, &rec] {
            if !p.exists() {
                return Err(anyhow!(
                    "OCR model {} not found (expected in {})",
                    p.file_name().unwrap().to_string_lossy(),
                    dir.display()
                ));
            }
        }
        let inner = OcrEngine::new(OcrEngineParams {
            detection_model: Some(Model::load_file(&det).context("loading detection model")?),
            recognition_model: Some(Model::load_file(&rec).context("loading recognition model")?),
            ..Default::default()
        })
        .map_err(|e| anyhow!("initialising OCR engine: {e}"))?;
        Ok(Self { inner })
    }

    fn run(&self, img: &RgbImage) -> Result<PageOcr> {
        let src =
            ImageSource::from_bytes(img.as_raw(), img.dimensions()).map_err(|e| anyhow!("{e}"))?;
        let input = self.inner.prepare_input(src).map_err(|e| anyhow!("{e}"))?;
        let words = self
            .inner
            .detect_words(&input)
            .map_err(|e| anyhow!("{e}"))?;
        let lines = self.inner.find_text_lines(&input, &words);
        let texts = self
            .inner
            .recognize_text(&input, &lines)
            .map_err(|e| anyhow!("{e}"))?;
        let mut out = PageOcr::default();
        for line in texts.iter().flatten() {
            let s = line.to_string();
            if s.trim().chars().count() < 2 {
                continue;
            }
            for w in line.words() {
                let r = w.bounding_rect();
                out.words.push(Word {
                    text: w.to_string(),
                    x: r.left() as f32,
                    y: r.top() as f32,
                    w: r.width() as f32,
                    h: r.height() as f32,
                });
            }
            out.text.push_str(s.trim());
            out.text.push('\n');
        }
        out.confidence = plausibility(&out.text);
        Ok(out)
    }
}

// ---- worker process --------------------------------------------------------------------------------
// OCR runs in a child process (this same binary, `ocr-worker`). That keeps the server's memory small
// while idle (the child exits when unused), isolates crashes in the model runtime, and needs no
// external OCR binary. Protocol: parent writes `u32 width, u32 height, RGB bytes`; the worker answers
// with one JSON line per image. EOF on stdin ends the worker.

pub fn worker_main(models: &Path) -> Result<()> {
    use std::io::{Read, Write};
    let engine = LocalEngine::load(models);
    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();
    loop {
        let mut hdr = [0u8; 8];
        if stdin.read_exact(&mut hdr).is_err() {
            return Ok(());
        }
        let (w, h) = (
            u32::from_le_bytes(hdr[0..4].try_into()?),
            u32::from_le_bytes(hdr[4..8].try_into()?),
        );
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 3];
        stdin.read_exact(&mut buf)?;
        let reply = match (&engine, RgbImage::from_raw(w, h, buf)) {
            (Ok(e), Some(img)) => e
                .run(&img)
                .map(|p| serde_json::json!({ "ok": p }))
                .unwrap_or_else(|e| serde_json::json!({ "error": format!("{e:#}") })),
            (Err(e), _) => serde_json::json!({ "error": format!("{e:#}") }),
            (_, None) => serde_json::json!({ "error": "bad image buffer" }),
        };
        writeln!(stdout, "{reply}")?;
        stdout.flush()?;
    }
}

struct Worker {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    stdout: std::io::BufReader<std::process::ChildStdout>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Client handle to the OCR worker process (spawned lazily, respawned after a crash).
pub struct Engine {
    models: std::path::PathBuf,
    worker: std::sync::Mutex<Option<Worker>>,
}

impl Engine {
    pub fn load(dir: &Path) -> Result<Self> {
        for f in ["text-detection.onnx", "text-recognition.onnx"] {
            if !dir.join(f).exists() {
                return Err(anyhow!(
                    "OCR model {f} not found (expected in {})",
                    dir.display()
                ));
            }
        }
        Ok(Self {
            models: dir.to_path_buf(),
            worker: std::sync::Mutex::new(None),
        })
    }

    fn spawn(&self) -> Result<Worker> {
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .arg("ocr-worker")
            .arg("--models")
            .arg(&self.models)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .context("starting OCR worker")?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no worker stdin"))?;
        let stdout = std::io::BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| anyhow!("no worker stdout"))?,
        );
        Ok(Worker {
            child,
            stdin,
            stdout,
        })
    }

    fn run(&self, img: &RgbImage) -> Result<PageOcr> {
        use std::io::{BufRead, Write};
        let mut guard = self.worker.lock().unwrap();
        if guard.is_none() {
            *guard = Some(self.spawn()?);
        }
        let w = guard.as_mut().unwrap();
        let io: Result<String> = (|| {
            w.stdin.write_all(&img.width().to_le_bytes())?;
            w.stdin.write_all(&img.height().to_le_bytes())?;
            w.stdin.write_all(img.as_raw())?;
            w.stdin.flush()?;
            let mut line = String::new();
            if w.stdout.read_line(&mut line)? == 0 {
                bail!("OCR worker exited unexpectedly");
            }
            Ok(line)
        })();
        let line = match io {
            Ok(l) => l,
            Err(e) => {
                *guard = None;
                return Err(e);
            }
        };
        let v: serde_json::Value = serde_json::from_str(&line)?;
        if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
            bail!("{e}");
        }
        Ok(serde_json::from_value(v["ok"].clone())?)
    }

    /// OCR a page; if the text does not look like language, try the other three orientations.
    /// Returns the OCR result and the number of 90° clockwise turns applied to the input.
    pub fn recognize(&self, img: &DynamicImage) -> Result<(PageOcr, u8)> {
        let rgb = img.to_rgb8();
        let first = self.run(&rgb)?;
        if first.confidence >= 0.85 {
            return Ok((first, 0));
        }
        let mut best = (first, 0u8);
        for turns in 1..4u8 {
            let rot = match turns {
                1 => image::imageops::rotate90(&rgb),
                2 => image::imageops::rotate180(&rgb),
                _ => image::imageops::rotate270(&rgb),
            };
            let cand = self.run(&rot)?;
            // require a clear win so a merely different (not better) reading never flips a page
            if cand.confidence > best.0.confidence + 0.1 {
                best = (cand, turns);
            }
            if best.0.confidence >= 0.85 {
                break;
            }
        }
        Ok(best)
    }
}

const STOPWORDS: &[&str] = &[
    "the", "and", "of", "to", "in", "is", "for", "you", "that", "with", "this", "your", "are",
    "from", "have", "will", "not", "date", "total", "amount", "please", "dear", "thank", "order",
    "invoice", "number", "page", "der", "die", "das", "und", "ist", "nicht", "mit", "von", "zu",
    "den", "für", "auf", "ein", "eine", "sie", "wir", "bitte", "betrag", "datum", "rechnung",
    "vielen", "dank", "sehr", "geehrte", "le", "la", "les", "des", "est", "pour", "vous", "une",
    "que", "dans", "el", "los", "las", "por", "con", "una", "para", "il", "di", "che", "per",
    "non", "una",
];

fn stopword_ratio(text: &str) -> f32 {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    if words.is_empty() {
        return 0.0;
    }
    let hits = words
        .iter()
        .filter(|w| STOPWORDS.contains(&w.as_str()))
        .count();
    // 1 stopword hit per 6 words already looks like running text
    ((hits as f32) / (words.len() as f32 / 6.0).max(1.0)).min(1.0)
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
        if (letters >= 3 && vowel) || digits >= 2 || (n <= 2 && letters >= 1) {
            good += n;
        }
    }
    if total == 0 {
        0.0
    } else {
        0.4 * (good as f32 / total as f32) + 0.6 * stopword_ratio(text)
    }
}

#[cfg(test)]
mod tests {
    use super::plausibility;
    #[test]
    fn plausibility_separates_text_from_noise() {
        assert!(
            plausibility(
                "Thank you for your order of three widgets.\nTotal amount due: 149.00 EUR"
            ) > 0.85
        );
        assert!(plausibility("alcnececetetocenwo cde py\nPpui e sel\nS- 7ron nunoleero") < 0.6);
    }
}
