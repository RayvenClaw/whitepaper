//! Memos and letters as PDF. The server compiles this very file too (for the web interface), so it
//! needs nothing but the standard library, serde and anyhow.
//!
//! The text uses the fonts every PDF reader has, so nothing is embedded; they cover the languages of
//! Western Europe. What they lack is told by [`lost`] before anything is saved.
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Font {
    #[default]
    Sans,
    Serif,
    Mono,
}

/// How it looks; the same for memos and letters.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub font: Font,
    /// In points.
    pub size: f32,
    /// US Letter instead of A4.
    pub us_letter: bool,
}
impl Default for Look {
    fn default() -> Self {
        Look {
            font: Font::Sans,
            size: 11.0,
            us_letter: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memo {
    pub title: String,
    /// Below the title, e.g. the date; may be empty.
    pub line: String,
    /// Lines may start with `# `, `## `, `- `, `- [ ] `, `- [x] ` or `---`; `**bold**` works everywhere.
    pub text: String,
    pub look: Look,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Letter {
    /// Name and address, one per line.
    pub sender: String,
    /// Phone, e-mail and the like, below the sender at the top.
    pub contact: String,
    pub recipient: String,
    /// `Vienna, 24 December 2026`
    pub place_date: String,
    pub subject: String,
    /// From the salutation to the closing; the same marks as in a memo.
    pub text: String,
    pub look: Look,
}

const MAX_TEXT: usize = 500_000;
const MM: f32 = 72.0 / 25.4;

// ---- characters ----

/// The byte of a character in the encoding of the standard fonts (WinAnsi).
fn byte(c: char) -> Option<u8> {
    Some(match c {
        ' '..='~' => c as u8,
        '\u{a0}'..='\u{ff}' => c as u32 as u8,
        '\u{202f}' | '\u{2009}' => 0xa0,
        '\u{2010}' | '\u{2011}' | '\u{2212}' => b'-',
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8a,
        '‹' => 0x8b,
        'Œ' => 0x8c,
        'Ž' => 0x8e,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9a,
        '›' => 0x9b,
        'œ' => 0x9c,
        'ž' => 0x9e,
        'Ÿ' => 0x9f,
        _ => return None,
    })
}

/// Nothing to see, so nothing is missed: joiners, marks for the direction of writing and the like.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{feff}' | '\u{fe0f}'
        )
}

/// A letter that takes two characters (`a` and dots above it, as macOS writes it) as the one it is.
fn joined(text: &str) -> String {
    const MARKS: [(char, &str, &str); 6] = [
        ('\u{308}', "aouAOUeiyEI", "äöüÄÖÜëïÿËÏ"),
        ('\u{301}', "aeiouyAEIOUY", "áéíóúýÁÉÍÓÚÝ"),
        ('\u{300}', "aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
        ('\u{302}', "aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
        ('\u{303}', "anoANO", "ãñõÃÑÕ"),
        ('\u{327}', "cC", "çÇ"),
    ];
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let one = MARKS.iter().find(|m| m.0 == c).and_then(|(_, from, to)| {
            let last = out.chars().last()?;
            to.chars().nth(from.chars().position(|f| f == last)?)
        });
        match one {
            Some(o) => {
                out.pop();
                out.push(o);
            }
            None => out.push(c),
        }
    }
    out
}

/// The characters of `text` that cannot be printed, each once.
pub fn lost(text: &str) -> String {
    let mut out = String::new();
    for c in joined(text).chars() {
        if byte(c).is_none() && !invisible(c) && !out.contains(c) {
            out.push(c);
        }
    }
    out
}

fn bytes(s: &str) -> Vec<u8> {
    joined(s)
        .chars()
        .filter(|c| !invisible(*c))
        .map(|c| byte(c).unwrap_or(b'?'))
        .collect()
}

// Widths of the characters from space to ~ in thousandths of the size, from Adobe's font metrics.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];
const TIMES: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611,
    556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722,
    722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500,
    278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];
const TIMES_BOLD: [u16; 95] = [
    250, 333, 555, 500, 500, 1000, 833, 278, 333, 333, 500, 570, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 333, 333, 570, 570, 570, 500, 930, 722, 667, 722, 722, 667,
    611, 778, 778, 389, 500, 778, 667, 944, 722, 778, 611, 778, 722, 556, 667, 722, 722, 1000, 722,
    722, 667, 333, 278, 333, 581, 500, 333, 500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 556,
    278, 833, 556, 500, 556, 556, 444, 389, 333, 556, 500, 722, 500, 500, 444, 394, 220, 394, 520,
];

fn width_of(b: u8, font: Font, bold: bool) -> f32 {
    if font == Font::Mono {
        return 600.0;
    }
    let sans = font == Font::Sans;
    let table = match (sans, bold) {
        (true, false) => &HELVETICA,
        (true, true) => &HELVETICA_BOLD,
        (false, false) => &TIMES,
        (false, true) => &TIMES_BOLD,
    };
    // of sans, sans bold, serif, serif bold
    let own = |w: [u16; 4]| w[(!sans) as usize * 2 + bold as usize];
    let plain = |c: u8| table[(c - 32) as usize];
    (match b {
        32..=126 => plain(b),
        0x82 | 0x91 | 0x92 => own([222, 278, 333, 333]),
        0x84 | 0x93 | 0x94 => own([333, 500, 444, 500]),
        0x85 | 0x89 | 0x97 | 0x99 | 0x8c | 0xc6 | 0xbc..=0xbe => 1000,
        0x95 => 350,
        0x8b | 0x9b => 333,
        0xdf => own([611, 611, 500, 556]),
        0x8a => plain(b'S'),
        0x9a => plain(b's'),
        0x8e => plain(b'Z'),
        0x9e => plain(b'z'),
        0xa0 => plain(b' '),
        0xb0 => 400,
        0xad => plain(b'-'),
        0xb7 => own([278, 278, 250, 250]),
        0xb2 | 0xb3 | 0xb9 => own([333, 333, 300, 300]),
        0xc0..=0xc5 => plain(b'A'),
        0xc7 => plain(b'C'),
        0xc8..=0xcb => plain(b'E'),
        0xcc..=0xcf => plain(b'I'),
        0xd1 => plain(b'N'),
        0xd2..=0xd6 | 0xd8 => plain(b'O'),
        0xd9..=0xdc => plain(b'U'),
        0xdd | 0x9f => plain(b'Y'),
        0xe0..=0xe5 => plain(b'a'),
        0xe6 | 0x9c => own([944, 944, 722, 722]),
        0xe7 => plain(b'c'),
        0xe8..=0xeb => plain(b'e'),
        0xec..=0xef => 278,
        0xf1 => plain(b'n'),
        0xf0 | 0xf2..=0xf6 | 0xf8 => plain(b'o'),
        0xf9..=0xfc => plain(b'u'),
        0xfd | 0xff => plain(b'y'),
        0xd7 | 0xf7 | 0xb1 | 0xac => 584,
        // the rest is as wide as a digit, or nearly
        _ => plain(b'0'),
    }) as f32
}

// ---- lines ----

#[derive(Clone, Debug, PartialEq)]
struct Run {
    text: Vec<u8>,
    bold: bool,
}

fn width(runs: &[Run], font: Font, size: f32) -> f32 {
    let w = |r: &Run| {
        r.text
            .iter()
            .map(|b| width_of(*b, font, r.bold))
            .sum::<f32>()
    };
    runs.iter().map(w).sum::<f32>() * size / 1000.0
}

/// Split at `**`; a mark without its partner is text.
fn runs(s: &str, bold: bool) -> Vec<Run> {
    let parts: Vec<&str> = s.split("**").collect();
    let paired = parts.len() / 2 * 2 + 1;
    let mut out = vec![];
    for (i, p) in parts.iter().enumerate() {
        let single = parts.len().is_multiple_of(2) && i + 1 == parts.len();
        let text = if single {
            format!("**{p}")
        } else {
            p.to_string()
        };
        if !text.is_empty() {
            out.push(Run {
                text: bytes(&text),
                bold: bold || (i % 2 == 1 && i < paired && !single),
            });
        }
    }
    out
}

/// Break into lines not wider than `max` points; words longer than a line are broken anywhere.
fn wrap(l: &[Run], font: Font, size: f32, max: f32) -> Vec<Vec<Run>> {
    let chars: Vec<(u8, bool)> = l
        .iter()
        .flat_map(|r| r.text.iter().map(|b| (*b, r.bold)))
        .collect();
    let limit = max * 1000.0 / size;
    let (mut out, mut from) = (vec![], 0);
    loop {
        let (mut w, mut end, mut space) = (0.0, from, None);
        while end < chars.len() {
            let (b, bold) = chars[end];
            w += width_of(b, font, bold);
            if b == b' ' {
                space = Some(end);
            } else if w > limit && end > from {
                break;
            }
            end += 1;
        }
        let (stop, next) = match space {
            _ if end == chars.len() => (end, end),
            // not when the line starts with it: that would be an empty line
            Some(s) if s > from => (s, s + 1),
            _ => (end, end),
        };
        let mut line: Vec<Run> = vec![];
        for (b, bold) in &chars[from..stop] {
            match line.last_mut().filter(|r| r.bold == *bold) {
                Some(r) => r.text.push(*b),
                None => line.push(Run {
                    text: vec![*b],
                    bold: *bold,
                }),
            }
        }
        out.push(line);
        from = next;
        if from >= chars.len() {
            return out;
        }
    }
}

// ---- pages ----

struct Paper {
    look: Look,
    /// Width and height of the page.
    page: (f32, f32),
    left: f32,
    right: f32,
    /// Where text starts on the second page and those after it, and where it ends on each, from the top.
    top: f32,
    bottom: f32,
    pages: Vec<Vec<u8>>,
    /// The base line of the last line, from the top.
    y: f32,
}

impl Paper {
    fn new(look: Look) -> Paper {
        let page = if look.us_letter {
            (612.0, 792.0)
        } else {
            (595.28, 841.89)
        };
        Paper {
            look: Look {
                size: if look.size.is_finite() {
                    look.size.clamp(8.0, 16.0)
                } else {
                    11.0
                },
                ..look
            },
            page,
            left: 25.0 * MM,
            right: page.0 - 20.0 * MM,
            top: 25.0 * MM,
            bottom: page.1 - 25.0 * MM,
            pages: vec![vec![]],
            y: 25.0 * MM,
        }
    }

    fn put(&mut self, s: &str) {
        if let Some(p) = self.pages.last_mut() {
            p.extend_from_slice(s.as_bytes());
        }
    }

    fn text(&mut self, x: f32, y: f32, size: f32, l: &[Run]) {
        if l.is_empty() {
            return;
        }
        self.put(&format!("BT {x:.2} {:.2} Td", self.page.1 - y));
        for r in l {
            let f = if r.bold { "F2" } else { "F1" };
            self.put(&format!(" /{f} {size:.1} Tf <"));
            let hex: String = r.text.iter().map(|b| format!("{b:02X}")).collect();
            self.put(&hex);
            self.put("> Tj");
        }
        self.put(" ET\n");
    }

    fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, thick: f32) {
        let h = self.page.1;
        self.put(&format!(
            "{thick} w {x1:.2} {:.2} m {x2:.2} {:.2} l S\n",
            h - y1,
            h - y2
        ));
    }

    /// Move down by `by`, onto a new page if this one ends.
    fn down(&mut self, by: f32) {
        self.y += by;
        if self.y > self.bottom {
            self.pages.push(vec![]);
            self.y = self.top;
        }
    }

    /// Text with marks at the start of its lines, from the current position on.
    fn body(&mut self, text: &str) {
        let (size, font) = (self.look.size, self.look.font);
        let step = size * 1.4;
        for (i, raw) in text.lines().enumerate() {
            let raw = raw.replace('\t', "    ");
            let t = raw.trim_end();
            let rest = t.trim_start();
            if rest.is_empty() {
                // an empty line is a little less than a line, and none starts a page
                if self.y > self.top {
                    self.down(step * 0.75);
                }
                continue;
            }
            if rest.len() >= 3 && rest.bytes().all(|b| b == b'-') {
                self.down(step * 0.5);
                self.line(self.left, self.y, self.right, self.y, 0.5);
                self.down(step * 0.3);
                continue;
            }
            let heading = [("### ", 1.1), ("## ", 1.2), ("# ", 1.45)]
                .iter()
                .find_map(|(m, k)| rest.strip_prefix(m).map(|r| (r, *k)));
            if let Some((h, k)) = heading {
                if i > 0 {
                    self.down(step * 0.4);
                }
                // not alone at the end of a page
                if self.y + step * k + 2.0 * step > self.bottom {
                    self.y = self.bottom;
                }
                for l in wrap(&runs(h, true), font, size * k, self.right - self.left) {
                    self.down(step * k);
                    self.text(self.left, self.y, size * k, &l);
                }
                self.down(step * 0.2);
                continue;
            }
            let indent = (t.len() - rest.len()).min(12) as f32 * size * 0.35;
            // the mark alone counts, too: an empty box to be filled in by hand
            let after = |s: &'_ str, m: &str| match s.strip_prefix(m) {
                Some(r) if r.is_empty() || r.starts_with(' ') => {
                    Some(s.len() - r.trim_start().len())
                }
                _ => None,
            };
            let item = ["-", "*", "•"]
                .iter()
                .find_map(|m| after(rest, m))
                .map(|n| &rest[n..]);
            let boxed = item.unwrap_or(rest);
            let tick = [("[ ]", false), ("[x]", true), ("[X]", true)]
                .iter()
                .find_map(|(m, on)| after(boxed, m).map(|n| (&boxed[n..], *on)));
            // `12. ` or `12) `
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let number = (1..=3).contains(&digits)
                && matches!(rest.get(digits..digits + 2), Some(". " | ") "));
            let (words, hang) = match (tick, item) {
                (Some((r, _)), _) => (r, size * 1.6),
                (None, Some(r)) => (r, size * 1.2),
                _ if number => (&rest[digits + 2..], size * (0.9 + 0.56 * digits as f32)),
                _ => (rest, 0.0),
            };
            let x = self.left + indent;
            for (n, l) in wrap(&runs(words, false), font, size, self.right - x - hang)
                .iter()
                .enumerate()
            {
                self.down(step);
                if n == 0 && hang > 0.0 {
                    if let Some((_, on)) = tick {
                        self.tick_box(x, on);
                    } else if item.is_some() {
                        self.text(x, self.y, size, &runs("•", false));
                    } else {
                        self.text(x, self.y, size, &runs(&rest[..digits + 1], false));
                    }
                }
                self.text(x + hang, self.y, size, l);
            }
        }
    }

    fn tick_box(&mut self, x: f32, on: bool) {
        let (s, y) = (self.look.size * 0.8, self.page.1 - self.y - 1.0);
        self.put(&format!("0.8 w {x:.2} {y:.2} {s:.2} {s:.2} re S\n"));
        if on {
            self.put(&format!(
                "1.2 w {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l S\n",
                x + s * 0.2,
                y + s * 0.5,
                x + s * 0.42,
                y + s * 0.25,
                x + s * 0.82,
                y + s * 0.8
            ));
        }
    }

    fn finish(mut self, title: &str) -> Vec<u8> {
        let n = self.pages.len();
        if n > 1 {
            // "2 / 3" at the foot, on all pages
            for i in 0..n {
                let l = [Run {
                    text: format!("{} / {n}", i + 1).into_bytes(),
                    bold: false,
                }];
                let x = self.right - width(&l, self.look.font, 9.0);
                let y = self.page.1 - 13.0 * MM;
                // `text` writes on the last page
                self.pages.swap(i, n - 1);
                self.text(x, y, 9.0, &l);
                self.pages.swap(i, n - 1);
            }
        }
        let (plain, bold) = match self.look.font {
            Font::Sans => ("Helvetica", "Helvetica-Bold"),
            Font::Serif => ("Times-Roman", "Times-Bold"),
            Font::Mono => ("Courier", "Courier-Bold"),
        };
        let font = |f: &str| {
            format!("<< /Type /Font /Subtype /Type1 /BaseFont /{f} /Encoding /WinAnsiEncoding >>")
                .into_bytes()
        };
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 6 + 2 * i)).collect();
        // titles may contain anything: UTF-16 with its mark
        let name: String = title.encode_utf16().map(|u| format!("{u:04X}")).collect();
        let mut objects = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            format!("<< /Type /Pages /Count {n} /Kids [{}] >>", kids.join(" ")).into_bytes(),
            font(plain),
            font(bold),
            format!("<< /Title <FEFF{name}> /Producer (whitepaper) >>").into_bytes(),
        ];
        for (i, p) in self.pages.iter().enumerate() {
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Contents {} 0 R /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> >>",
                self.page.0, self.page.1, 7 + 2 * i
            ).into_bytes());
            let mut s = format!("<< /Length {} >>\nstream\n", p.len()).into_bytes();
            s.extend_from_slice(p);
            s.extend_from_slice(b"\nendstream");
            objects.push(s);
        }
        let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut at = vec![];
        for (i, o) in objects.iter().enumerate() {
            at.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let (xref, size) = (out.len(), at.len() + 1);
        let mut t = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for a in at {
            t += &format!("{a:010} 00000 n \n");
        }
        t += &format!(
            "trailer\n<< /Size {size} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        );
        out.extend_from_slice(t.as_bytes());
        out
    }
}

fn lines(s: &str) -> Vec<&str> {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

pub fn memo(m: &Memo) -> Result<Vec<u8>> {
    if m.title.trim().is_empty() && m.text.trim().is_empty() {
        bail!("There is nothing written yet.");
    }
    if m.text.len() + m.title.len() > MAX_TEXT {
        bail!("This text is too long for a memo.");
    }
    let mut p = Paper::new(m.look);
    let (size, font) = (p.look.size, p.look.font);
    p.y = p.top - size;
    if !m.title.trim().is_empty() {
        for l in wrap(
            &runs(m.title.trim(), true),
            font,
            size * 1.7,
            p.right - p.left,
        ) {
            p.down(size * 2.1);
            p.text(p.left, p.y, size * 1.7, &l);
        }
    }
    if !m.line.trim().is_empty() {
        p.down(size * 1.6);
        p.text(p.left, p.y, size * 0.9, &runs(m.line.trim(), false));
    }
    if p.y > p.top {
        p.down(size * 0.9);
    }
    p.body(&m.text);
    Ok(p.finish(m.title.trim()))
}

/// A letter whose address shows in the window of an envelope: DIN 5008 form B, as is usual in
/// Austria, Germany and Switzerland.
pub fn letter(l: &Letter) -> Result<Vec<u8>> {
    if lines(&l.recipient).is_empty() {
        bail!("The letter needs a recipient.");
    }
    if l.text.trim().is_empty() {
        bail!("There is nothing written yet.");
    }
    let all = [&l.sender, &l.contact, &l.recipient, &l.subject, &l.text];
    if all.iter().map(|t| t.len()).sum::<usize>() > MAX_TEXT {
        bail!("This text is too long for a letter.");
    }
    if lines(&l.recipient).len() > 7 {
        bail!("The recipient can have at most seven lines, or the envelope's window hides some.");
    }
    let mut p = Paper::new(l.look);
    let (size, font) = (p.look.size, p.look.font);
    let sender = lines(&l.sender);

    // the sender at the top right, above the fold and beside the window
    let x = 125.0 * MM;
    p.y = 20.0 * MM;
    let head = sender.iter().map(|s| (*s, false));
    let head = head.chain(lines(&l.contact).into_iter().map(|s| (s, true)));
    for (i, (s, small)) in head.enumerate() {
        let k = if small { size * 0.85 } else { size };
        for w in wrap(&runs(s, i == 0), font, k, p.right - x) {
            p.text(x, p.y, k, &w);
            p.y += k * 1.35;
        }
    }
    if p.y > 85.0 * MM {
        bail!("The sender has too many lines.");
    }

    // the window: the sender's address once more, small, then the recipient
    if !sender.is_empty() {
        let mut small = 7.0;
        let line = runs(&sender.join(" · "), false);
        while width(&line, font, small) > 80.0 * MM && small > 4.0 {
            small -= 0.5;
        }
        let (at, w) = (59.0 * MM, width(&line, font, small));
        p.text(p.left, at, small, &line);
        p.line(p.left, at + 2.0, p.left + w, at + 2.0, 0.3);
    }
    let mut y = 65.0 * MM;
    let small = size.min(11.0);
    for s in lines(&l.recipient) {
        // cut rather than let it run out of the window
        if let Some(first) = wrap(&runs(s, false), font, small, 80.0 * MM).first() {
            p.text(p.left, y, small, first);
        }
        y += (27.0 * MM / 7.0).max(small * 1.15).min(5.0 * MM);
    }

    if !l.place_date.trim().is_empty() {
        let d = runs(l.place_date.trim(), false);
        let w = width(&d, font, size);
        p.text((p.right - w).max(p.left), 95.0 * MM, size, &d);
    }
    // marks for folding and punching
    if !l.look.us_letter {
        for (mm, len) in [(105.0, 4.0), (148.5, 6.0), (210.0, 4.0)] {
            p.line(4.0 * MM, mm * MM, (4.0 + len) * MM, mm * MM, 0.3);
        }
    }
    p.y = 98.0 * MM;
    if !l.subject.trim().is_empty() {
        p.y = 103.0 * MM - size * 1.35;
        for w in wrap(&runs(l.subject.trim(), true), font, size, p.right - p.left) {
            p.down(size * 1.35);
            p.text(p.left, p.y, size, &w);
        }
    }
    p.down(size * 1.4);
    p.body(l.text.trim_matches('\n'));
    let title = if l.subject.trim().is_empty() {
        lines(&l.recipient)[0]
    } else {
        l.subject.trim()
    };
    Ok(p.finish(title))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(l: &[Vec<Run>]) -> Vec<String> {
        l.iter()
            .map(|l| {
                l.iter()
                    .map(|r| String::from_utf8_lossy(&r.text).to_string())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn lines_end_between_words_and_long_words_are_broken() {
        let r = runs("one two three", false);
        let w = width(&runs("one two", false), Font::Sans, 10.0);
        assert_eq!(
            plain(&wrap(&r, Font::Sans, 10.0, w + 0.1)),
            ["one two", "three"]
        );
        let long = wrap(&runs(&"x".repeat(100), false), Font::Mono, 10.0, 60.0);
        assert_eq!(plain(&long).iter().map(String::len).max(), Some(10));
        assert_eq!(plain(&long).concat().len(), 100);
        assert_eq!(wrap(&[], Font::Sans, 10.0, 50.0).len(), 1);
    }

    #[test]
    fn bold_needs_both_marks() {
        let b = |s| {
            runs(s, false)
                .iter()
                .map(|r| (String::from_utf8_lossy(&r.text).to_string(), r.bold))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            b("a **b** c"),
            [
                ("a ".into(), false),
                ("b".into(), true),
                (" c".into(), false)
            ]
        );
        assert_eq!(b("2 ** 3"), [("2 ".into(), false), ("** 3".into(), false)]);
    }

    #[test]
    fn tells_what_cannot_be_printed() {
        assert_eq!(lost("Größe 5 € – „gut“\r\n\tnaïve a\u{308}"), "");
        assert_eq!(lost("Łódź 😀 Ł"), "Łź😀");
        assert_eq!(bytes("a\u{308}"), [0xe4]);
    }

    #[test]
    fn long_memos_get_more_pages_and_every_offset_is_right() {
        let m = Memo {
            title: "Shopping (list) \\ ü".into(),
            text: "# Things\n- [ ] milk\n- [x] bread\n1. one\n---\n\n".repeat(60),
            ..Default::default()
        };
        let pdf = memo(&m).unwrap();
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.matches("/Type /Page ").count() > 3);
        let xref: usize = {
            let t = &pdf[pdf.len() - 40..];
            let t = String::from_utf8_lossy(t).to_string();
            let t = t.split("startxref\n").nth(1).unwrap().to_string();
            t.lines().next().unwrap().parse().unwrap()
        };
        let table = String::from_utf8_lossy(&pdf[xref..]).to_string();
        for (i, l) in table
            .lines()
            .skip(3)
            .take_while(|l| l.ends_with("n "))
            .enumerate()
        {
            let at: usize = l[..10].parse().unwrap();
            assert!(pdf[at..].starts_with(format!("{} 0 obj", i + 1).as_bytes()));
        }
        assert!(memo(&Memo::default()).is_err());
    }

    #[test]
    fn empty_boxes_and_items_are_drawn() {
        let of = |t: &str| {
            let m = Memo {
                text: t.into(),
                ..Default::default()
            };
            String::from_utf8_lossy(&memo(&m).unwrap()).to_string()
        };
        // as the checklist template leaves them
        let s = of("- [ ] \n- [ ]\n- [x]\n[ ]");
        assert_eq!(s.matches(" re S").count(), 4);
        assert!(!s.contains("<5B"), "no bracket is printed");
        assert!(of("-").contains("<95>"));
        // a minus is no list
        assert!(of("-5 degrees").contains("<2D35"));
    }

    #[test]
    fn a_letter_needs_somebody_to_go_to() {
        let mut l = Letter {
            sender: "Ann Example\nMain street 1\n1010 Vienna".into(),
            text: "Dear all,\n\nhello.".into(),
            ..Default::default()
        };
        assert!(letter(&l).is_err());
        l.recipient = "Post office\nSide street 2\n1020 Vienna".into();
        let pdf = letter(&l).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&pdf)
                .matches("/Type /Page ")
                .count(),
            1
        );
        l.recipient = "x\n".repeat(8);
        assert!(letter(&l).is_err());
    }
}
