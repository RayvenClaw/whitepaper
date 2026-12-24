//! Making a page that was photographed or badly scanned look like a printed one: white paper, no shadows, no
//! tint of the lamp, dark and sharp writing.
//!
//! This only happens when somebody asks for it, page by page, and only to the archive version: the original
//! stays as it was sent.
use crate::sheet;
use image::{
    DynamicImage, GrayImage, Luma, RgbImage,
    imageops::{self, FilterType},
};
use imageproc::filter::gaussian_blur_f32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Colours are kept.
    Color,
    Gray,
    /// Ink or paper and nothing between, like a fax, but fine enough to look smooth.
    BlackWhite,
}

impl Look {
    /// The names the app uses for its scans, too.
    pub fn name(self) -> &'static str {
        match self {
            Look::Color => "color",
            Look::Gray => "gray",
            Look::BlackWhite => "bw",
        }
    }
    pub fn from_name(s: &str) -> Option<Look> {
        [Look::Color, Look::Gray, Look::BlackWhite]
            .into_iter()
            .find(|l| l.name() == s)
    }
}

/// Longest side of a page in black and white: 360 dpi on A4. Coarser pictures are enlarged, or the
/// writing would have stairs.
const FINE: u32 = 4200;
const ENLARGE: f32 = 3.0;

/// What evenly lit paper is after dividing by the light; the rest is room for what is brighter.
const PAPER: f32 = 200.0;

pub fn clean(img: &DynamicImage, look: Look) -> DynamicImage {
    at_most(img, look, FINE)
}

/// The same for a preview: in black and white, the longest side is at most `fine`.
pub fn at_most(img: &DynamicImage, look: Look, fine: u32) -> DynamicImage {
    let img = sheet::opaque(img);
    let (w, h) = img.dimensions();
    if w < 16 || h < 16 {
        return match look {
            Look::Color => DynamicImage::ImageRgb8(img),
            _ => DynamicImage::ImageLuma8(imageops::grayscale(&img)),
        };
    }
    let light = Light::of(&img);
    let gray = light.even_gray(&img);
    // the edges of the writing, to be added once more
    let soft = gaussian_blur_f32(&gray, (w.max(h) as f32 / 3000.0).clamp(0.7, 2.0));
    let crisp = |i: usize| (gray.as_raw()[i] as f32 - soft.as_raw()[i] as f32) * 0.8;
    let mut levels = Levels::of(&gray);
    match look {
        Look::Color => {
            // more would make all colours glaring
            levels.black = levels.black.min(0.4 * levels.white);
            let mut out = light.even_color(&img);
            for (i, p) in out.pixels_mut().enumerate() {
                let c = crisp(i);
                p.0 = p.0.map(|v| levels.apply(v as f32 + c));
            }
            DynamicImage::ImageRgb8(out)
        }
        _ => {
            let mut sharp = gray.clone();
            for (i, p) in sharp.pixels_mut().enumerate() {
                p.0[0] = levels.apply(p.0[0] as f32 + crisp(i));
            }
            DynamicImage::ImageLuma8(match look {
                Look::BlackWhite => ink(sharp, fine),
                _ => sharp,
            })
        }
    }
}

// ---- the light ------------------------------------------------------------------------------------------

/// How brightly the paper is lit at each place, as a small map, and the colour it has in that light.
struct Light {
    map: Plane,
    tint: [f32; 3],
}

const MAP_SIDE: u32 = 256;
/// Each place of the map is the brightest of so many pixels in a row and a column: paper between the lines.
const CELL: u32 = 4;

fn luma(p: [f32; 3]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

impl Light {
    fn of(img: &RgbImage) -> Light {
        let small = sheet::shrink(&DynamicImage::ImageRgb8(img.clone()), MAP_SIDE * CELL);
        let (w, h) = (
            small.width().div_ceil(CELL) as usize,
            small.height().div_ceil(CELL) as usize,
        );
        let mut brightest = vec![[0f32; 3]; w * h];
        for (x, y, p) in small.enumerate_pixels() {
            let cell = &mut brightest[(y / CELL) as usize * w + (x / CELL) as usize];
            let p = p.0.map(f32::from);
            if luma(p) > luma(*cell) {
                *cell = p;
            }
        }
        let bright = Plane {
            v: brightest.iter().map(|p| luma(*p)).collect(),
            w,
            h,
        };
        // the colour of the paper: what most of the brighter half has
        let half = percentile(&bright.v, 0.5);
        let tint: [f32; 3] = std::array::from_fn(|c| {
            let of: Vec<f32> = brightest
                .iter()
                .filter(|p| luma(**p) >= half)
                .map(|p| p[c] / luma(*p).max(1.0))
                .collect();
            percentile(&of, 0.5).max(0.05)
        });
        // Without the writing: dark places that are small are filled from around them. What is larger is a
        // shadow, unless it is much darker than all around, or has another colour: that is printed.
        let near = bright.close(6);
        let wide = bright.close(40);
        let printed: Vec<f32> = (0..w * h)
            .map(|i| {
                let p = brightest[i];
                let y = luma(p).max(1.0);
                let coloured = (0..3).any(|c| (p[c] / y / tint[c] - 1.0).abs() > 0.2);
                let written = bright.v[i] < 0.7 * near.v[i];
                (near.v[i] < 0.65 * wide.v[i] || coloured && !written) as u8 as f32
            })
            .collect();
        // a picture has bright spots, too: it counts as a whole, and a little around it
        let printed = Plane { v: printed, w, h }.close(5).dilate(1);
        let is_paper = Plane {
            v: printed.v.iter().map(|p| 1.0 - p).collect(),
            w,
            h,
        };
        let mut map = near.clone();
        for (x, m) in map.v.iter_mut().zip(&is_paper.v) {
            *x *= m;
        }
        // where nothing is known, from ever farther away
        let common = percentile(&near.v, 0.8).max(1.0);
        let levels = [1.5, 6.0, 24.0, 90.0].map(|s| (map.blur(s), is_paper.blur(s)));
        for i in 0..map.v.len() {
            map.v[i] = levels
                .iter()
                .find(|(_, m)| m.v[i] > 0.25)
                .map_or(common, |(v, m)| v.v[i] / m.v[i])
                // darker than that is no paper, but a black bar or the table
                .max(0.22 * common);
        }
        Light { map, tint }
    }

    /// Calls `f` for each pixel with its number and the factor that makes paper there `PAPER`.
    fn each(&self, w: u32, h: u32, mut f: impl FnMut(usize, f32)) {
        let along = |n: u32, cells: usize| -> Vec<(usize, usize, f32)> {
            (0..n)
                .map(|i| {
                    let at = ((i as f32 + 0.5) * cells as f32 / n as f32 - 0.5)
                        .clamp(0.0, (cells - 1) as f32);
                    let a = at as usize;
                    (a, (a + 1).min(cells - 1), at - a as f32)
                })
                .collect()
        };
        let (xs, ys) = (along(w, self.map.w), along(h, self.map.h));
        let mut i = 0;
        for (t, b, fy) in ys {
            let row = |r: usize| &self.map.v[r * self.map.w..(r + 1) * self.map.w];
            let (t, b) = (row(t), row(b));
            for &(l, r, fx) in &xs {
                let mix = |v: &[f32]| v[l] + (v[r] - v[l]) * fx;
                let (a, c) = (mix(t), mix(b));
                f(i, PAPER / (a + (c - a) * fy));
                i += 1;
            }
        }
    }

    fn even_color(&self, img: &RgbImage) -> RgbImage {
        let mut out = img.clone();
        let px: &mut [u8] = &mut out;
        self.each(img.width(), img.height(), |i, k| {
            for c in 0..3 {
                let v = &mut px[i * 3 + c];
                *v = (*v as f32 * k / self.tint[c]).min(255.0) as u8;
            }
        });
        out
    }

    fn even_gray(&self, img: &RgbImage) -> GrayImage {
        let mut out = GrayImage::new(img.width(), img.height());
        let (px, to): (&[u8], &mut [u8]) = (img, &mut out);
        self.each(img.width(), img.height(), |i, k| {
            let p = std::array::from_fn(|c| px[i * 3 + c] as f32 / self.tint[c]);
            to[i] = (luma(p) * k).min(255.0) as u8;
        });
        out
    }
}

fn percentile(v: &[f32], share: f32) -> f32 {
    let mut v = v.to_vec();
    if v.is_empty() {
        return 0.0;
    }
    let n = ((v.len() - 1) as f32 * share) as usize;
    *v.select_nth_unstable_by(n, f32::total_cmp).1
}

/// A small picture of one number per place.
#[derive(Clone)]
struct Plane {
    v: Vec<f32>,
    w: usize,
    h: usize,
}

impl Plane {
    /// `f` over the places up to `r` away, first along the rows and then along the columns.
    fn both_ways(&self, f: impl Fn(&[f32], usize) -> f32) -> Plane {
        let mut out = self.clone();
        for y in 0..self.h {
            let row = &self.v[y * self.w..(y + 1) * self.w];
            for x in 0..self.w {
                out.v[y * self.w + x] = f(row, x);
            }
        }
        for x in 0..self.w {
            let col: Vec<f32> = (0..self.h).map(|y| out.v[y * self.w + x]).collect();
            for y in 0..self.h {
                out.v[y * self.w + x] = f(&col, y);
            }
        }
        out
    }
    fn around(l: &[f32], i: usize, r: usize) -> &[f32] {
        &l[i.saturating_sub(r)..(i + r + 1).min(l.len())]
    }
    fn dilate(&self, r: usize) -> Plane {
        self.both_ways(|l, i| {
            Self::around(l, i, r)
                .iter()
                .copied()
                .fold(f32::MIN, f32::max)
        })
    }
    fn erode(&self, r: usize) -> Plane {
        self.both_ways(|l, i| {
            Self::around(l, i, r)
                .iter()
                .copied()
                .fold(f32::MAX, f32::min)
        })
    }
    /// Fills what is dark and no larger than `2 * r`; everything else keeps its shape.
    fn close(&self, r: usize) -> Plane {
        self.dilate(r).erode(r)
    }
    fn blur(&self, sigma: f32) -> Plane {
        let r = (sigma * 2.5).ceil() as usize;
        let k: Vec<f32> = (0..=r)
            .map(|d| (-((d * d) as f32) / (2.0 * sigma * sigma)).exp())
            .collect();
        self.both_ways(|l, i| {
            let (mut sum, mut of) = (0.0, 0.0);
            for n in i.saturating_sub(r)..(i + r + 1).min(l.len()) {
                let k = k[n.abs_diff(i)];
                sum += l[n] * k;
                of += k;
            }
            sum / of
        })
    }
}

// ---- black and white ------------------------------------------------------------------------------------

/// What becomes black and what white, and everything between them in proportion.
struct Levels {
    black: f32,
    white: f32,
}

impl Levels {
    /// `gray` is evenly lit: most of it is paper, spread by the grain of the picture.
    fn of(gray: &GrayImage) -> Levels {
        let mut count = [0u64; 256];
        for p in gray.as_raw() {
            count[*p as usize] += 1;
        }
        let smooth = |i: usize| {
            count[i.saturating_sub(2)..(i + 3).min(256)]
                .iter()
                .sum::<u64>()
        };
        let paper = (150..254).max_by_key(|i| smooth(*i)).unwrap_or(200);
        // above the paper there is only grain, below it also writing
        let above: u64 = count[paper..].iter().sum();
        let mut seen = 0;
        let grain = (paper..256)
            .find(|i| {
                seen += count[*i];
                seen * 100 >= above * 68
            })
            .unwrap_or(paper)
            - paper;
        let paper = paper as f32;
        // faint shades, folds and what shines through from the back are paper, too
        let white = (paper - 3.0 * grain as f32)
            .min(0.9 * paper)
            .max(0.72 * paper);
        // the darker part of the writing is black, however pale the pen or the printer was
        let dark = &count[..(0.96 * white) as usize];
        let ink: u64 = dark.iter().sum();
        let mut seen = 0;
        let black = dark
            .iter()
            .position(|n| {
                seen += n;
                ink * 1000 > gray.len() as u64 && seen * 100 >= ink * 20
            })
            .unwrap_or((0.2 * paper) as usize) as f32;
        Levels {
            black: black.min(0.6 * white),
            white,
        }
    }
    fn apply(&self, v: f32) -> u8 {
        ((v - self.black) / (self.white - self.black) * 255.0).clamp(0.0, 255.0) as u8
    }
}

/// Ink or paper for each pixel, by comparing it with what is around it (Sauvola's method).
fn ink(gray: GrayImage, fine: u32) -> GrayImage {
    let (w, h) = gray.dimensions();
    let long = w.max(h);
    // mean and spread of the brightness around each place, measured in blocks
    let block = (long / 500).max(1);
    let (bw, bh) = (w.div_ceil(block) as usize, h.div_ceil(block) as usize);
    let mut sums = [
        vec![0f32; bw * bh],
        vec![0f32; bw * bh],
        vec![0f32; bw * bh],
    ];
    for (x, y, p) in gray.enumerate_pixels() {
        let i = (y / block) as usize * bw + (x / block) as usize;
        let v = p.0[0] as f32;
        sums[0][i] += 1.0;
        sums[1][i] += v;
        sums[2][i] += v * v;
    }
    let [n, v, vv] = sums.map(|v| {
        Plane { v, w: bw, h: bh }.both_ways(|l, i| Plane::around(l, i, 5).iter().sum::<f32>())
    });
    let limit = GrayImage::from_fn(bw as u32, bh as u32, |x, y| {
        let i = y as usize * bw + x as usize;
        let mean = v.v[i] / n.v[i];
        let spread = (vv.v[i] / n.v[i] - mean * mean).max(0.0).sqrt();
        let t = mean * (1.0 + 0.3 * (spread / 128.0 - 1.0));
        // inside of thick letters everything around is ink
        Luma([t.clamp(115.0, 215.0) as u8])
    });
    // enlarged before deciding, so that the outlines are smooth
    let k = (fine as f32 / long as f32).min(ENLARGE);
    let gray = if k > 1.05 || k < 0.95 {
        let to = |v: u32| ((v as f32 * k).round() as u32).max(1);
        imageops::resize(&gray, to(w), to(h), FilterType::CatmullRom)
    } else {
        gray
    };
    let limit = imageops::resize(&limit, gray.width(), gray.height(), FilterType::Triangle);
    let mut out = gray;
    for (p, t) in out.iter_mut().zip(limit.iter()) {
        *p = if *p < *t { 0 } else { 255 };
    }
    drop_specks(&mut out);
    out
}

/// Dirt and grain: ink too small to be a full stop, and strips of table or shadow along the edge of the page.
fn drop_specks(img: &mut GrayImage) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let long = w.max(h) as f32;
    let small = (12.0 * (long / FINE as f32).powi(2)).max(1.0) as usize;
    let rim = (long * 0.01) as usize;
    let px: &mut [u8] = img;
    let mut seen = vec![false; px.len()];
    let mut part: Vec<u32> = vec![];
    for from in 0..px.len() {
        if px[from] != 0 || seen[from] {
            continue;
        }
        part.clear();
        part.push(from as u32);
        seen[from] = true;
        let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
        let mut n = 0;
        while let Some(&i) = part.get(n) {
            n += 1;
            let (x, y) = (i as usize % w, i as usize / w);
            (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
            for y in y.saturating_sub(1)..(y + 2).min(h) {
                for x in x.saturating_sub(1)..(x + 2).min(w) {
                    let i = y * w + x;
                    if px[i] == 0 && !seen[i] {
                        seen[i] = true;
                        part.push(i as u32);
                    }
                }
            }
        }
        // long and thin: a letter at the edge stays
        let strip = |thick: usize, length: usize| length > 5 * thick && length > 3 * rim;
        let on_rim = (r < rim || l + rim >= w) && strip(r + 1 - l, b + 1 - t)
            || (b < rim || t + rim >= h) && strip(b + 1 - t, r + 1 - l);
        if part.len() <= small || on_rim {
            for i in &part {
                px[*i as usize] = 255;
            }
        }
    }
}

/// Whether a picture is black and white only, so that one bit for each pixel is enough.
pub fn is_two_tone(img: &GrayImage) -> bool {
    img.iter().all(|v| matches!(v, 0 | 255))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A page in warm light that fades, half of it in the shadow of a hand, with some grain. `ink` is the
    /// share of light that the writing gives back.
    fn page(ink: f32) -> RgbImage {
        let (w, h) = (600u32, 840u32);
        let mut dice = 1u32;
        RgbImage::from_fn(w, h, |x, y| {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = ((dice >> 16) % 7) as f32 - 3.0;
            let mut light = 235.0 - 90.0 * x as f32 / w as f32;
            light *= 1.0 - 0.4 / (1.0 + (-(x as f32 - 300.0) / 6.0).exp());
            let of = colour(x, y, ink);
            let lamp = [1.0, 0.92, 0.78];
            Rgb(std::array::from_fn(|c| {
                (light * lamp[c] * of[c] + grain).clamp(0.0, 255.0) as u8
            }))
        })
    }
    fn colour(x: u32, y: u32, ink: f32) -> [f32; 3] {
        match (x, y) {
            _ if is_ink(x, y) => [ink; 3],
            // a red stamp, and a dark picture
            (60..140, 700..740) => [0.8, 0.15, 0.15],
            (380..540, 640..800) => [0.25; 3],
            _ => [1.0; 3],
        }
    }
    fn is_ink(x: u32, y: u32) -> bool {
        (50..550).contains(&x) && (60..600).contains(&y) && y % 20 < 5 && !(x / 6).is_multiple_of(4)
    }
    /// The middle of ink and of paper, not their edges.
    fn sure(x: u32, y: u32) -> Option<bool> {
        let all = |ink: bool, r: u32| {
            (y - r..=y + r).all(|y| (x - r..=x + r).all(|x| is_ink(x, y) == ink))
        };
        let plain = y > 10 && y < 620 && x > 10 && x < 590;
        match (plain && all(true, 1), plain && all(false, 3)) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    }

    #[test]
    fn paper_becomes_white_and_writing_dark_whatever_the_light() {
        // printed, and with a pale pen
        for ink in [0.2, 0.62] {
            let pale = ink > 0.5;
            let img = DynamicImage::ImageRgb8(page(ink));
            for look in [Look::Color, Look::Gray, Look::BlackWhite] {
                let out = at_most(&img, look, 840);
                assert_eq!((out.width(), out.height()), (600, 840));
                assert_eq!(out.color().has_color(), look == Look::Color);
                // next to a dark picture, a pale pen does not become black, unless there is nothing between
                let dark = if pale && look != Look::BlackWhite {
                    170
                } else {
                    100
                };
                let g = out.to_luma8();
                let (mut wrong, mut n) = (0, 0);
                for (x, y, p) in g.enumerate_pixels() {
                    if x < 10 || y < 10 || x > 589 || y > 829 {
                        continue;
                    }
                    let Some(is_ink) = sure(x, y) else { continue };
                    n += 1;
                    wrong += match is_ink {
                        true => p.0[0] > dark,
                        false => p.0[0] < 240,
                    } as usize;
                }
                assert!(
                    n > 100_000 && wrong * 200 < n,
                    "{ink} {look:?}: {wrong} of {n}"
                );
            }
        }
    }

    #[test]
    fn colours_and_pictures_stay() {
        let out = clean(&DynamicImage::ImageRgb8(page(0.2)), Look::Color).to_rgb8();
        let stamp = out.get_pixel(100, 720).0;
        assert!(
            stamp[0] > 150 && stamp[1] < 60 && stamp[2] < 60,
            "{stamp:?}"
        );
        let picture = out.get_pixel(460, 720).0;
        assert!(picture.iter().all(|v| *v < 90), "{picture:?}");
    }

    #[test]
    fn black_and_white_is_fine_enough_to_look_smooth() {
        let small = DynamicImage::ImageRgb8(page(0.2)).crop_imm(40, 40, 200, 280);
        let out = clean(&small, Look::BlackWhite);
        assert_eq!((out.width(), out.height()), (600, 840));
        assert!(is_two_tone(&out.to_luma8()));
        assert!(!is_two_tone(&clean(&small, Look::Gray).to_luma8()));
    }

    #[test]
    fn dirt_and_strips_along_the_edge_go_but_no_letters() {
        let mut g = GrayImage::from_pixel(1000, 1400, Luma([255]));
        let mut put = |xs: std::ops::Range<u32>, ys: std::ops::Range<u32>| {
            for y in ys {
                for x in xs.clone() {
                    g.put_pixel(x, y, Luma([0]));
                }
            }
        };
        put(300..301, 300..301); // a speck
        put(0..6, 200..1200); // the table next to the page
        put(500..504, 700..704); // a full stop
        put(992..1000, 400..425); // half a letter
        put(0..1000, 0..90); // a letterhead
        drop_specks(&mut g);
        let at = |x, y| g.get_pixel(x, y).0[0];
        assert_eq!((at(300, 300), at(3, 700)), (255, 255));
        assert_eq!((at(501, 701), at(995, 410), at(500, 50)), (0, 0, 0));
    }

    #[test]
    fn odd_pictures_do_no_harm() {
        for (w, h) in [(1, 1), (3000, 1), (16, 16), (17, 900)] {
            for v in [0, 128, 255] {
                let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb([v; 3])));
                for look in [Look::Color, Look::Gray, Look::BlackWhite] {
                    let out = clean(&img, look);
                    assert!(out.width() >= w && out.height() >= h, "{w}x{h} {v}");
                }
            }
        }
        // a blank sheet stays blank
        let blank = DynamicImage::ImageRgb8(RgbImage::from_pixel(300, 400, Rgb([190, 180, 160])));
        let out = clean(&blank, Look::BlackWhite).to_luma8();
        assert!(out.iter().all(|v| *v == 255));
        assert_eq!(Look::from_name("bw"), Some(Look::BlackWhite));
        assert_eq!(Look::from_name("original"), None);
    }
}
