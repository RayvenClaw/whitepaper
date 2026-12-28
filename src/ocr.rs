//! OCR with Tesseract (LSTM neural networks, fully offline), run as a subprocess per page.
//! Word boxes come from Tesseract's TSV output and feed the invisible text layer of the archive PDF.
use anyhow::{Context, Result, anyhow, bail};
use image::{DynamicImage, GrayImage, ImageEncoder};
use std::io::{Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// How sure Tesseract is of it, 0.0–1.0.
    pub conf: f32,
    /// Words of the same line have the same number.
    pub line: u32,
}

#[derive(Clone, Debug, Default)]
pub struct PageOcr {
    pub words: Vec<Word>,
    pub text: String,
    /// Mean word confidence reported by Tesseract, 0.0–1.0.
    pub confidence: f32,
    /// Clockwise quarter turns the page was given before it was read.
    pub turns: u8,
}

/// Longest time for one page. Even slow machines need a minute at most; without an end, a page Tesseract gets stuck on would
/// hold up all documents after it.
const PATIENCE: Duration = Duration::from_secs(600);

/// Wait for a program and read what it writes. One that takes longer than `limit` is stopped.
fn finish(mut child: Child, limit: Duration) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    fn all(from: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut f) = from {
                let _ = f.read_to_end(&mut b);
            }
            let _ = tx.send(b);
        });
        rx
    }
    let (out, err) = (all(child.stdout.take()), all(child.stderr.take()));
    // it closes its output when it ends
    let Ok(out) = out.recv_timeout(limit) else {
        let _ = child.kill();
        let _ = child.wait();
        bail!("stopped after {} minutes", limit.as_secs() / 60);
    };
    Ok((child.wait()?, out, err.recv().unwrap_or_default()))
}

pub struct Engine {
    lang: String,
}

/// Languages Tesseract has installed (`tesseract --list-langs`).
pub fn installed_languages() -> Result<Vec<String>> {
    let out = Command::new("tesseract")
        .arg("--list-langs")
        .output()
        .context("running `tesseract` (is Tesseract installed?)")?;
    if !out.status.success() {
        bail!(
            "`tesseract --list-langs` failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(1)
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

impl Engine {
    /// Fails with a precise message when Tesseract or a requested language pack is missing.
    pub fn new(lang: &str) -> Result<Self> {
        let have = installed_languages()?;
        for l in lang.split('+') {
            if !have.iter().any(|h| h == l) {
                bail!(
                    "OCR language {l:?} is not installed; installed languages: {}",
                    have.join(", ")
                );
            }
        }
        Ok(Self {
            lang: lang.to_string(),
        })
    }

    fn tesseract(&self, img: &GrayImage, dpi: u32, args: &[&str]) -> Result<String> {
        // BMP is uncompressed and the fastest format to hand over through a pipe
        let mut bmp = Vec::with_capacity(img.len() + 1100);
        image::codecs::bmp::BmpEncoder::new(&mut bmp).write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::L8,
        )?;
        let mut child = Command::new("tesseract")
            .args(["stdin", "stdout", "--dpi", &dpi.to_string()])
            .args(args)
            .env(
                "OMP_THREAD_LIMIT",
                std::env::var("OMP_THREAD_LIMIT").unwrap_or_else(|_| "2".into()),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("starting tesseract")?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no tesseract stdin"))?;
        let writer = std::thread::spawn(move || stdin.write_all(&bmp)); // separate thread: avoids a pipe deadlock on large pages
        let done = finish(child, PATIENCE);
        let _ = writer.join();
        let (status, out, err) = done?;
        if !status.success() {
            bail!("tesseract failed: {}", String::from_utf8_lossy(&err).trim());
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn run(&self, img: &GrayImage, dpi: u32) -> Result<PageOcr> {
        let tsv = self.tesseract(
            img,
            dpi,
            &["-l", &self.lang, "--psm", "3", "--oem", "1", "tsv"],
        )?;
        Ok(parse_tsv(&tsv))
    }

    /// Orientation from Tesseract's OSD: clockwise quarter turns needed to make the page upright.
    fn orientation(&self, img: &GrayImage, dpi: u32) -> Option<u8> {
        let out = self
            .tesseract(img, dpi, &["-l", "osd", "--psm", "0"])
            .ok()?;
        let field = |name: &str| {
            out.lines()
                .find_map(|l| l.strip_prefix(name))
                .and_then(|v| v.trim().trim_start_matches(':').trim().parse::<f32>().ok())
        };
        let (rotate, conf) = (
            field("Rotate")?,
            field("Orientation confidence").unwrap_or(0.0),
        );
        (conf >= 2.0 && (rotate as u32).is_multiple_of(90))
            .then_some((rotate as u32 / 90 % 4) as u8)
    }

    /// Is there text in a picture where none is expected? One pass, no turning.
    pub fn glance(&self, img: &GrayImage) -> Result<Vec<Word>> {
        Ok(self.run(img, 100)?.words)
    }

    /// OCR one page. When the result does not look like language or its lines run up or down, ask Tesseract's OSD whether the page
    /// is rotated and, if so, re-run on the corrected page.
    /// Returns the OCR result and the clockwise quarter turns applied to the input.
    pub fn recognize(&self, img: &DynamicImage, dpi: u32) -> Result<(PageOcr, u8)> {
        let gray = img.to_luma8();
        let first = self.run(&gray, dpi)?;
        // Tesseract also reads lines that run up or down the page, and reads them well
        let sideways = is_sideways(&first.words);
        if !sideways && first.confidence >= 0.6 && plausibility(&first.text) >= 0.5 {
            return Ok((first, 0));
        }
        let Some(turns) = self.orientation(&gray, dpi).filter(|t| *t != 0) else {
            return Ok((first, 0));
        };
        let rotated = match turns {
            1 => image::imageops::rotate90(&gray),
            2 => image::imageops::rotate180(&gray),
            _ => image::imageops::rotate270(&gray),
        };
        let second = self.run(&rotated, dpi)?;
        let better = match sideways {
            true => !is_sideways(&second.words) && second.confidence > first.confidence - 0.15,
            false => second.confidence > first.confidence,
        };
        Ok(if better { (second, turns) } else { (first, 0) })
    }
}

/// Parse `tesseract ... tsv`: word rows (level 5) grouped into lines by (block, paragraph, line).
fn parse_tsv(tsv: &str) -> PageOcr {
    let mut out = PageOcr::default();
    let (mut conf_sum, mut conf_n) = (0.0f32, 0u32);
    let mut cur: Option<(u32, u32, u32)> = None;
    let mut lines = 0;
    for row in tsv.lines().skip(1) {
        let c: Vec<&str> = row.split('\t').collect();
        if c.len() < 12 || c[0] != "5" {
            continue;
        }
        let num = |i: usize| c[i].parse::<f32>().unwrap_or(0.0);
        let text = c[11].trim();
        let conf = num(10);
        if text.is_empty() || conf < 0.0 {
            continue;
        }
        let line = (num(2) as u32, num(3) as u32, num(4) as u32);
        if cur.is_some_and(|l| l != line) {
            lines += 1;
            out.text.push('\n');
        } else if cur.is_some() {
            out.text.push(' ');
        }
        cur = Some(line);
        out.text.push_str(text);
        out.words.push(Word {
            text: text.to_string(),
            x: num(6),
            y: num(7),
            w: num(8),
            h: num(9),
            conf: conf / 100.0,
            line: lines,
        });
        conf_sum += conf;
        conf_n += 1;
    }
    out.confidence = if conf_n == 0 {
        0.0
    } else {
        conf_sum / conf_n as f32 / 100.0
    };
    out
}

/// Words are wider than high, unless the page lies on its side.
fn is_sideways(words: &[Word]) -> bool {
    let long: Vec<&Word> = words
        .iter()
        .filter(|w| w.text.chars().filter(|c| c.is_alphabetic()).count() >= 4)
        .collect();
    long.len() >= 5 && long.iter().filter(|w| w.h > w.w).count() * 3 > long.len() * 2
}

const STOPWORDS: &[&str] = &[
    "the", "and", "of", "to", "in", "is", "for", "you", "that", "with", "this", "your", "are",
    "from", "have", "will", "not", "date", "total", "amount", "please", "dear", "thank", "order",
    "invoice", "number", "page", "der", "die", "das", "und", "ist", "nicht", "mit", "von", "zu",
    "den", "für", "auf", "ein", "eine", "sie", "wir", "bitte", "betrag", "datum", "rechnung",
    "vielen", "dank", "sehr", "geehrte", "damen", "herren", "im", "am", "bei", "nach", "aus",
    "oder", "wie", "dem", "des", "über", "le", "la", "les", "des", "est", "pour", "vous", "une",
    "que", "dans", "el", "los", "las", "por", "con", "una", "para", "il", "di", "che", "per",
    "non",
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
    // 1 stopword per 6 words already looks like running text
    ((hits as f32) / (words.len() as f32 / 6.0).max(1.0)).min(1.0)
}

/// How much the text looks like running language (letters in plausible words, plus common stopwords).
pub fn plausibility(text: &str) -> f32 {
    let (mut good, mut total) = (0usize, 0usize);
    for w in text.split_whitespace() {
        let n = w.chars().count();
        total += n;
        let letters = w.chars().filter(|c| c.is_alphabetic()).count();
        let vowel = w.chars().any(|c| "aeiouyäöüéèàáíóúAEIOUYÄÖÜ".contains(c));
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
    use super::*;

    #[test]
    fn plausibility_separates_text_from_noise() {
        assert!(
            plausibility(
                "Thank you for your order of three widgets.\nTotal amount due: 149.00 EUR"
            ) > 0.7
        );
        assert!(
            plausibility(
                "Vielen Dank für Ihren Auftrag, bitte überweisen Sie den Betrag mit Rechnung"
            ) > 0.7
        );
        assert!(plausibility("alcnececetetocenwo cde py\nPpui e sel\nS- 7ron nunoleero") < 0.6);
    }

    #[test]
    fn tsv_words_lines_and_confidence() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   1\t1\t0\t0\t0\t0\t0\t0\t100\t100\t-1\t\n\
                   5\t1\t1\t1\t1\t1\t10\t20\t30\t12\t96.5\tRechnung\n\
                   5\t1\t1\t1\t1\t2\t50\t20\t20\t12\t91.5\tNr.\n\
                   5\t1\t1\t1\t2\t1\t10\t40\t40\t12\t88\tGrüße\n\
                   5\t1\t1\t1\t2\t2\t60\t40\t10\t12\t-1\t\n";
        let p = parse_tsv(tsv);
        assert_eq!(p.text, "Rechnung Nr.\nGrüße");
        assert_eq!(p.words.len(), 3);
        assert_eq!((p.words[0].x, p.words[0].w), (10.0, 30.0));
        assert!((p.confidence - 0.92).abs() < 0.01);
    }

    #[test]
    fn a_program_that_hangs_is_stopped() {
        let run = |script: &str, ms| {
            let c = Command::new("sh")
                .args(["-c", script])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            finish(c, Duration::from_millis(ms))
        };
        let t = std::time::Instant::now();
        assert!(run("exec sleep 30", 200).is_err());
        assert!(t.elapsed() < Duration::from_secs(10));
        let (status, out, err) = run("echo text; echo trouble >&2; exit 3", 10_000).unwrap();
        assert_eq!(status.code(), Some(3));
        assert_eq!((&out[..], &err[..]), (&b"text\n"[..], &b"trouble\n"[..]));
    }

    fn tesseract_with_german() -> Option<Engine> {
        // skipped on machines without Tesseract + German data
        installed_languages()
            .ok()
            .filter(|l| l.iter().any(|x| x == "deu") && l.iter().any(|x| x == "osd"))
            .and_then(|_| Engine::new("deu+eng").ok())
    }

    #[test]
    fn german_page_is_read_with_umlauts() {
        let Some(e) = tesseract_with_german() else {
            return;
        };
        let img = image::load_from_memory(include_bytes!("../tests/fixtures/german_invoice.png"))
            .unwrap();
        let (p, turns) = e.recognize(&img, 300).unwrap();
        assert_eq!(turns, 0);
        for want in [
            "Rechnung Nr. 2024-0815",
            "Büroschränke",
            "1.249,00 €",
            "Grüßen",
        ] {
            assert!(p.text.contains(want), "missing {want:?} in {:?}", p.text);
        }
        assert!(p.confidence > 0.8, "{}", p.confidence);
        assert!(
            p.words
                .iter()
                .any(|w| w.text.starts_with("Büroschränke") && w.w > 100.0)
        );
    }

    #[test]
    fn upside_down_page_is_turned_upright() {
        let Some(e) = tesseract_with_german() else {
            return;
        };
        let img =
            image::load_from_memory(include_bytes!("../tests/fixtures/german_invoice_180.png"))
                .unwrap();
        let (p, turns) = e.recognize(&img, 300).unwrap();
        assert_eq!(turns, 2);
        assert!(p.text.contains("Büroschränke"), "{}", p.text);
    }

    #[test]
    fn sideways_pages_are_turned_upright() {
        let Some(e) = tesseract_with_german() else {
            return;
        };
        let upright = image::open("tests/fixtures/german_invoice.png").unwrap();
        for (img, turns) in [(upright.rotate90(), 3), (upright.rotate270(), 1)] {
            let (o, t) = e.recognize(&img, 200).unwrap();
            assert_eq!(t, turns);
            assert!(o.text.contains("Rechnung"), "{}", o.text);
        }
    }

    #[test]
    fn missing_language_is_reported_with_the_installed_ones() {
        let Ok(have) = installed_languages() else {
            return;
        };
        let err = Engine::new("xx-nonexistent").err().unwrap().to_string();
        assert!(
            err.contains("not installed") && err.contains(&have[0]),
            "{err}"
        );
    }
}
