//! The live scanner: looks at the pictures the camera sends while it is pointed at a sheet, says where the
//! sheet is and when to take the photo. No Android here, so all of it can be tested with drawn pictures.
use crate::{
    scan::{self, Corners, WORK_SIDE, far, usable},
    scene::{self, Found, LIKELY, SURE},
};
use anyhow::Result;
use image::{
    GrayImage, ImageFormat, Luma, Rgb, RgbImage,
    imageops::{self, FilterType},
};
use imageproc::{
    filter::gaussian_blur_f32,
    geometric_transformations::{Border, Interpolation, Projection, warp_into},
};
use std::{collections::VecDeque, path::Path};

/// Less than this is nothing at all, and less than `LIKELY` a guess. From `SURE` on the photo is taken without
/// being asked for.
const GUESS: f32 = 0.5;
/// So long, and in so many pictures, the sheet has to lie still: a moving one gives a blurred photo.
const HOLD_MS: u64 = 700;
const HOLD_FRAMES: usize = 4;
/// How far a corner may move meanwhile, as a share of the picture. Hands are never quite still.
const STEADY: f32 = 0.015;
/// A single picture in which nothing is found does not make the marking flicker.
const BLINK_MS: u64 = 300;
/// Out of sight for so long, what comes next is probably another page.
const GONE_MS: u64 = 500;

/// What to tell the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Say {
    Looking = 0,
    Closer = 1,
    /// Part of the sheet is outside the picture.
    Whole = 2,
    /// Found; it only has to be held still.
    Still = 3,
    /// The page that was taken last.
    Same = 4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    pub corners: Option<Corners>,
    /// 0 to 1.
    pub sure: f32,
    /// How much of the time to hold still is over: 0 to 1.
    pub held: f32,
    /// Take the photo now. Stays so until `taken` is called.
    pub take: bool,
    pub say: Say,
}

/// A page made so small that only the layout of its text is left, light and contrast taken out.
type Print = Vec<f32>;

#[derive(Default)]
pub struct Live {
    /// The pictures in which the sheet has been lying still: when, where, how sure.
    run: VecDeque<(u64, Corners, f32)>,
    /// When a sheet was seen last.
    seen: Option<u64>,
    /// The page of the last photo, and whether it has been out of sight since.
    last: Option<Print>,
    gone: bool,
    now: Option<Print>,
}

impl Live {
    /// `small`: the picture upright and small, see `colours`. `ms`: any clock that only goes forward.
    pub fn frame(&mut self, small: &RgbImage, ms: u64) -> Sight {
        let found =
            scene::glance(small, self.run.back().map(|r| &r.1), usable).filter(|f| f.sure >= GUESS);
        if !found.is_some_and(|f| f.sure >= LIKELY) {
            let since = ms.saturating_sub(*self.seen.get_or_insert(ms));
            self.gone |= since >= GONE_MS;
            if since >= BLINK_MS {
                self.run.clear();
            }
            // rather the place it had a moment ago than a guess
            let shown = self.run.back().map(|r| r.1);
            return Sight {
                corners: shown.or(found.map(|f| f.corners)),
                sure: found.map_or(0.0, |f| f.sure),
                held: 0.0,
                take: false,
                say: Say::Looking,
            };
        }
        let Found { corners, sure } = found.expect("checked above");
        self.seen = Some(ms);
        let sight = |held: f32, take: bool, say: Say| Sight {
            corners: Some(corners),
            sure,
            held,
            take,
            say,
        };
        if corners
            .iter()
            .any(|c| !(0.012..=0.988).contains(&c.0) || !(0.012..=0.988).contains(&c.1))
        {
            self.run.clear();
            return sight(0.0, false, Say::Whole);
        }
        if area(&corners) < 0.2 {
            self.run.clear();
            return sight(0.0, false, Say::Closer);
        }
        if self.run.iter().any(|r| far(&r.1, &corners) > STEADY) {
            self.run.clear();
        }
        self.run.push_back((ms, corners, sure));
        // only the last moments count: it may have become better or worse since it lies there
        while self.run.len() > HOLD_FRAMES && ms - self.run[1].0 >= HOLD_MS {
            self.run.pop_front();
        }
        let mean = self.run.iter().map(|r| r.2).sum::<f32>() / self.run.len() as f32;
        if mean < SURE {
            return sight(0.0, false, Say::Still);
        }
        let now = print(&imageops::grayscale(small), &corners);
        // The same page gives 0.75 and more, also from elsewhere and in other light, two pages of text
        // rarely 0.5. One that never went out of sight has to be clearly another.
        let same = self
            .last
            .as_ref()
            .is_some_and(|l| alike(l, &now) > if self.gone { 0.72 } else { 0.5 });
        self.now = Some(now);
        if same {
            return sight(0.0, false, Say::Same);
        }
        let held = ((ms - self.run[0].0) as f32 / HOLD_MS as f32)
            .min(self.run.len() as f32 / HOLD_FRAMES as f32)
            .min(1.0);
        sight(held, held >= 1.0, Say::Still)
    }

    /// A photo was taken of what the last picture showed, asked for by `take` or by the user.
    pub fn taken(&mut self) {
        self.last = self.now.take().or(self.last.take());
        self.run.clear();
        self.gone = false;
    }
}

fn area(c: &Corners) -> f32 {
    (0..4)
        .map(|i| {
            let (a, b) = (c[i], c[(i + 1) % 4]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f32>()
        .abs()
        / 2.0
}

fn print(gray: &GrayImage, c: &Corners) -> Print {
    const W: u32 = 48;
    const H: u32 = 64;
    let (w, h) = ((gray.width() - 1) as f32, (gray.height() - 1) as f32);
    // drawn four times as large and then averaged, so that a hair's breadth makes no difference
    let (bw, bh) = ((W * 4 - 1) as f32, (H * 4 - 1) as f32);
    let to = [(0.0, 0.0), (bw, 0.0), (bw, bh), (0.0, bh)];
    let mut big = GrayImage::new(W * 4, H * 4);
    if let Some(p) = Projection::from_control_points(c.map(|p| (p.0 * w, p.1 * h)), to) {
        let white = Border::Constant(Luma([255]));
        warp_into(gray, p, Interpolation::Bilinear, white, &mut big);
    }
    let small = gaussian_blur_f32(&imageops::resize(&big, W, H, FilterType::Triangle), 1.0);
    // shadows are much larger than words: what is left without them is the text
    let light = gaussian_blur_f32(&small, 6.0);
    let ink = |x: u32, y: u32| {
        let (v, l) = (small.get_pixel(x, y).0[0], light.get_pixel(x, y).0[0]);
        (v as f32 - l as f32) / (l as f32).max(1.0)
    };
    // the rim is where the corners being a little off shows most
    let v: Vec<f32> = (2..H - 2)
        .flat_map(|y| (2..W - 2).map(move |x| (x, y)))
        .map(|(x, y)| ink(x, y))
        .collect();
    let n = v.len() as f32;
    let mean = v.iter().sum::<f32>() / n;
    let spread = (v.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n).sqrt();
    // an empty page has only noise, which must not be blown up to something
    v.iter().map(|v| (v - mean) / spread.max(0.01)).collect()
}

/// 1: the same; around 0: nothing in common.
fn alike(a: &Print, b: &Print) -> f32 {
    let n = a.len() as f32;
    let power = |p: &Print| p.iter().map(|v| v * v).sum::<f32>() / n;
    let (pa, pb) = (power(a), power(b));
    // two empty pages cannot be told apart
    if pa < 0.5 && pb < 0.5 {
        return 1.0;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() / n / (pa * pb).sqrt().max(1e-6)
}

/// The brightness part of a picture from the camera, whose lines may be longer than the picture is wide.
/// `None` if the numbers do not fit together.
pub fn brightness(y: &[u8], stride: usize, w: u32, h: u32) -> Option<GrayImage> {
    let (width, rows) = (w as usize, h as usize);
    // the last line may end with the picture
    if width == 0 || rows == 0 || stride < width || y.len() < stride * (rows - 1) + width {
        return None;
    }
    let packed = y
        .chunks(stride)
        .take(rows)
        .flat_map(|l| &l[..width])
        .copied();
    GrayImage::from_raw(w, h, packed.collect())
}

/// The tint of a picture from the camera, in two parts of a quarter of its size: every `step`-th byte of lines
/// that are `stride` bytes long.
#[derive(Clone, Copy)]
pub struct Tint<'a> {
    pub u: &'a [u8],
    pub v: &'a [u8],
    pub stride: usize,
    pub step: usize,
}

/// The picture in colour, small enough to look at several times a second, and turned clockwise by `turns`
/// quarters. Where the tint is missing, it is grey.
pub fn colours(gray: &GrayImage, tint: Tint, turns: u8) -> RgbImage {
    let (w, h) = gray.dimensions();
    let m = w.max(h).max(1);
    let f = |v: u32| {
        if m > WORK_SIDE {
            (v * WORK_SIDE / m).max(1)
        } else {
            v
        }
    };
    let small = match m > WORK_SIDE {
        true => &imageops::thumbnail(gray, f(w), f(h)),
        false => gray,
    };
    let (sw, sh) = small.dimensions();
    let out = RgbImage::from_fn(sw, sh, |x, y| {
        let l = small.get_pixel(x, y).0[0] as f32;
        // the middle of what this pixel shows
        let (cx, cy) = ((2 * x + 1) * w / (4 * sw), (2 * y + 1) * h / (4 * sh));
        let at = cy as usize * tint.stride + cx as usize * tint.step;
        let part = |p: &[u8]| p.get(at).map_or(0.0, |v| *v as f32 - 128.0);
        let (u, v) = (part(tint.u), part(tint.v));
        Rgb([l + 1.402 * v, l - 0.344 * u - 0.714 * v, l + 1.772 * u]
            .map(|c| c.round().clamp(0.0, 255.0) as u8))
    });
    match turns % 4 {
        1 => imageops::rotate90(&out),
        2 => imageops::rotate180(&out),
        3 => imageops::rotate270(&out),
        _ => out,
    }
}

/// Looks for a QR code that can be read. The picture it was read in is stored as the photo, so that
/// what is done with photos works on, and finds the same.
pub fn code(gray: &GrayImage, photo: &Path) -> Result<bool> {
    if crate::desk::decode(gray).is_none() {
        return Ok(false);
    }
    let part = scan::beside(photo, "part");
    gray.save_with_format(&part, ImageFormat::Png)?;
    std::fs::rename(part, photo)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLAT: Corners = [(0.15, 0.1), (0.86, 0.12), (0.84, 0.9), (0.13, 0.88)];

    /// A page of text on a table as the camera sees it; `text` decides what is written there, 0: nothing.
    fn view(at: Corners, text: u32, table: u8) -> RgbImage {
        let mut seed = text.wrapping_mul(2_654_435_761) | 1;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        // paragraphs of lines of differing length
        let lines: Vec<u32> = (0..26)
            .map(|_| {
                if next() % 5 == 0 {
                    0
                } else {
                    120 + next() % 440
                }
            })
            .collect();
        let sheet = GrayImage::from_fn(640, 900, |x, y| {
            let line = lines.get((y / 34).wrapping_sub(1) as usize);
            let ink = text > 0
                && y % 34 > 18
                && x > 50
                && (x / 7) % 6 != 0
                && line.is_some_and(|l| x - 50 < *l);
            Luma([if ink { 60 } else { 225 }])
        });
        let (w, h) = (375.0, 500.0);
        let p = Projection::from_control_points(
            [(0.0, 0.0), (639.0, 0.0), (639.0, 899.0), (0.0, 899.0)],
            at.map(|c| (c.0 * w, c.1 * h)),
        )
        .unwrap();
        let mut out = GrayImage::new(375, 500);
        let table = Border::Constant(Luma([table]));
        warp_into(&sheet, p, Interpolation::Bilinear, table, &mut out);
        coloured(&out)
    }
    fn coloured(g: &GrayImage) -> RgbImage {
        image::DynamicImage::ImageLuma8(g.clone()).into_rgb8()
    }
    fn plain(v: u8) -> RgbImage {
        RgbImage::from_pixel(375, 500, Rgb([v; 3]))
    }
    fn moved(c: Corners, by: f32) -> Corners {
        c.map(|p| (p.0 + by, p.1 - by / 2.0))
    }

    /// Some pictures a second for a while; when the photo was asked for, and what was seen last.
    fn watch(
        l: &mut Live,
        from: u64,
        ms: u64,
        f: impl Fn(u64) -> RgbImage,
    ) -> (Option<u64>, Sight) {
        let mut last = None;
        for t in (from..=from + ms).step_by(180) {
            let s = l.frame(&f(t), t);
            if s.take {
                return (Some(t - from), s);
            }
            last = Some(s);
        }
        (None, last.unwrap())
    }

    #[test]
    fn takes_a_sheet_that_lies_still() {
        for table in [40, 120, 185] {
            let mut l = Live::default();
            // a hand that holds the phone trembles a little
            let (at, s) = watch(&mut l, 5000, 2000, |t| {
                view(moved(FLAT, (t % 300) as f32 / 60_000.0), 7, table)
            });
            let at = at.unwrap_or_else(|| panic!("table {table}: not taken, {s:?}"));
            assert!((700..=1100).contains(&at), "table {table}: {at}");
            assert!(s.sure >= SURE && s.held == 1.0);
            assert!(far(&s.corners.unwrap(), &FLAT) < 0.03, "{s:?}");
        }
    }

    #[test]
    fn waits_while_the_phone_moves() {
        let mut l = Live::default();
        let (at, s) = watch(&mut l, 0, 3000, |t| {
            view(moved(FLAT, (t % 1000) as f32 / 10_000.0 - 0.05), 7, 50)
        });
        assert_eq!(at, None);
        assert!(s.corners.is_some() && s.held < 1.0);
    }

    #[test]
    fn takes_no_photo_of_a_table_or_of_half_a_sheet() {
        let mut l = Live::default();
        let (at, s) = watch(&mut l, 0, 2000, |_| plain(90));
        assert_eq!((at, s.corners, s.say), (None, None, Say::Looking));
        // the lower end is outside
        let low: Corners = [(0.1, 0.4), (0.9, 0.4), (0.9, 1.4), (0.1, 1.4)];
        let (at, s) = watch(&mut l, 5000, 2000, |_| view(low, 7, 50));
        assert_eq!(at, None, "{s:?}");
        let small: Corners = [(0.3, 0.3), (0.65, 0.3), (0.65, 0.75), (0.3, 0.75)];
        let (at, s) = watch(&mut l, 9000, 2000, |_| view(small, 7, 50));
        assert_eq!((at, s.say), (None, Say::Closer));
        // a table printed on a page that fills the picture
        let (at, s) = watch(&mut l, 13_000, 2000, |_| {
            RgbImage::from_fn(375, 500, |x, y| {
                let (a, b) = ((50..325).contains(&x), (90..420).contains(&y));
                let line = |v: u32, from: u32| (v - from) % 55 < 2;
                let on = a && b && (line(x, 50) || line(y, 90));
                Rgb([if on { 40 } else { 230 }; 3])
            })
        });
        assert_eq!(at, None, "{s:?}");
    }

    /// Another sheet looks out from below it: it is marked, but its corners are not sure enough.
    #[test]
    fn leaves_the_photo_to_the_user_where_the_outline_is_not_clear() {
        let mut l = Live::default();
        let below: Corners = [(0.09, 0.2), (0.8, 0.06), (0.93, 0.8), (0.22, 0.94)];
        let pile = {
            let (mut under, over) = (view(below, 0, 50), view(FLAT, 7, 50));
            for (u, o) in under.pixels_mut().zip(over.pixels()) {
                // what is not table in the upper picture hides the lower one
                if o.0[0] != 50 {
                    *u = *o;
                }
            }
            under
        };
        let (at, s) = watch(&mut l, 0, 3000, |_| pile.clone());
        assert_eq!(at, None, "{s:?}");
        assert!(s.corners.is_some() && s.sure < SURE, "{s:?}");
    }

    #[test]
    fn takes_every_page_once() {
        let mut l = Live::default();
        let mut now = 0;
        let mut see = |l: &mut Live, ms, f: &dyn Fn(u64) -> RgbImage| {
            now += 100_000;
            watch(l, now, ms, f)
        };
        assert!(see(&mut l, 2000, &|_| view(FLAT, 1, 50)).0.is_some());
        l.taken();
        // it still lies there, then the phone is moved a little
        let (at, s) = see(&mut l, 3000, &|_| view(FLAT, 1, 50));
        assert_eq!((at, s.say), (None, Say::Same));
        let (at, _) = see(&mut l, 3000, &|_| view(moved(FLAT, 0.04), 1, 50));
        assert_eq!(at, None);
        // a hand comes and goes
        let bare = |_| plain(50);
        see(&mut l, 1000, &bare);
        let (at, s) = see(&mut l, 3000, &|_| view(FLAT, 1, 50));
        assert_eq!((at, s.say), (None, Say::Same));
        // the next page, at the same place, without and with something in between
        for (text, between) in [(2, false), (3, true)] {
            if between {
                see(&mut l, 1000, &bare);
            }
            assert!(see(&mut l, 2000, &|_| view(FLAT, text, 50)).0.is_some());
            l.taken();
        }
        // an empty page after one with text is a page; another empty one has to be asked for
        assert!(see(&mut l, 2000, &|_| view(FLAT, 0, 50)).0.is_some());
        l.taken();
        see(&mut l, 1000, &bare);
        let (at, s) = see(&mut l, 2000, &|_| view(FLAT, 0, 50));
        assert_eq!((at, s.say), (None, Say::Same));
        // taken by hand while nothing was found: the page before is still known
        see(&mut l, 1000, &bare);
        l.taken();
        assert!(see(&mut l, 2000, &|_| view(FLAT, 1, 50)).0.is_some());
    }

    #[test]
    fn one_missed_picture_does_not_flicker() {
        let mut l = Live::default();
        l.frame(&view(FLAT, 1, 50), 0);
        l.frame(&view(FLAT, 1, 50), 100);
        let bare = plain(50);
        assert!(l.frame(&bare, 200).corners.is_some());
        assert_eq!(l.frame(&bare, 500).corners, None);
    }

    #[test]
    fn reads_what_the_camera_sends() {
        // 4 x 3 with two bytes of padding, the last line without
        let mut y: Vec<u8> = (0..18).collect();
        y.truncate(16);
        let g = brightness(&y, 6, 4, 3).unwrap();
        assert_eq!(g.get_pixel(1, 2).0[0], 13);
        assert_eq!(brightness(&y, 6, 4, 4), None);
        assert_eq!(brightness(&y, 3, 4, 3), None);
        assert_eq!(brightness(&[], 0, 0, 0), None);
        // turned a quarter clockwise: the first line becomes the last column
        let none = Tint {
            u: &[],
            v: &[],
            stride: 0,
            step: 1,
        };
        let t = colours(&g, none, 1);
        assert_eq!((t.dimensions(), t.get_pixel(2, 3).0), ((3, 4), [3; 3]));
        // both parts of the tint in one line, as most phones send them: red on the left, blue on the right
        let gray = GrayImage::from_pixel(1280, 960, Luma([120]));
        let mut uv = vec![0u8; 1300 * 480];
        for (i, p) in uv.iter_mut().enumerate() {
            *p = match (i % 1300 < 640, i % 2 == 0) {
                (true, true) | (false, false) => 90,
                _ => 200,
            };
        }
        let tint = Tint {
            u: &uv,
            v: &uv[1..],
            stride: 1300,
            step: 2,
        };
        let c = colours(&gray, tint, 0);
        assert_eq!(c.dimensions(), (500, 375));
        let (l, r) = (c.get_pixel(20, 370).0, c.get_pixel(480, 5).0);
        assert!(
            l[0] > 200 && l[2] < 70 && r[0] < 80 && r[2] > 230,
            "{l:?} {r:?}"
        );
        assert_eq!(colours(&gray, none, 3).dimensions(), (375, 500));
    }
}
