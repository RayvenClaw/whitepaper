//! Is the paper in a picture cut and straightened as it should be? Finds the sheet in a photo, the dark
//! margins of a scanner and lines of text that run crooked, and says which part of the picture to keep.
//!
//! Finding the sheet works as in the Android app (mobile/core/src/scan.rs). A server is sent mostly pages that
//! already fit, so what is found here has to pass more checks before it is proposed.
use image::{
    DynamicImage, GrayImage, Rgb, RgbImage,
    imageops::{self, FilterType},
};
use imageproc::{
    contours::{BorderType, find_contours},
    contrast::{ThresholdType, otsu_level, threshold},
    distance_transform::Norm,
    edges::canny,
    filter::gaussian_blur_f32,
    geometric_transformations::{Border, Interpolation, Projection, warp_into},
    geometry::{contour_area, convex_hull},
    morphology::dilate,
    point::Point,
};

const WORK_SIDE: u32 = 500;

/// Corners of the part to keep as fractions of the picture: top left, top right, bottom right, bottom left.
/// A crooked page that fills its picture reaches a little beyond it.
pub type Corners = [(f32, f32); 4];
pub const WHOLE: Corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
/// How far beyond the picture corners may lie.
const BEYOND: f32 = 0.25;
/// A corner this near to that of the picture needs no cut.
const NEAR: f32 = 0.035;

/// A recognised word: its text and its middle, as fractions of the picture.
pub struct Mark<'a> {
    pub text: &'a str,
    /// How sure the recognition is, 0.0–1.0.
    pub conf: f32,
    pub at: (f32, f32),
}

/// What to cut off the picture, if it does not fit. `words` are those recognised in it, `None` if nobody looked.
pub fn propose(img: &DynamicImage, words: Option<&[Mark]>) -> Option<Corners> {
    // words, not the grain of a table that was taken for some
    let words: Option<Vec<(f32, f32)>> = words.map(|w| {
        w.iter()
            .filter(|m| is_word(m.text, m.conf))
            .map(|m| m.at)
            .collect()
    });
    let small = shrink(img, WORK_SIDE);
    let fits = |c: &Corners| {
        c.iter()
            .zip(WHOLE)
            .all(|(p, q)| (p.0 - q.0).abs() < NEAR && (p.1 - q.1).abs() < NEAR)
    };
    let blurred = gaussian_blur_f32(&small, 1.5);
    let paper = |c: &Corners, sides| is_paper(&blurred, c, sides, words.as_deref());
    // a band of colour at one side is a letterhead; only a black one is a margin
    sheets(&small)
        .into_iter()
        // the page itself: what else has four corners is something on it
        .take_while(|c| !fits(c))
        .find(|c| paper(c, 2))
        .or_else(|| {
            // one free side is enough if it leans: that is a photo and no column of a design
            let free = |c: &Corners| if leans(c, &small) { 1 } else { 2 };
            by_edges(&small, &blurred).filter(|c| !fits(c) && paper(c, free(c)))
        })
        .or_else(|| dark_margins(&small).filter(|c| !fits(c) && paper(c, 1)))
        .or_else(|| crooked(img, words.as_deref()))
}

/// What lies around the part to keep, at a size quick to read; the part itself is painted over. Where
/// this has text on it, the proposal would cut off a piece of the page.
pub fn around(img: &DynamicImage, c: &Corners) -> GrayImage {
    let mut g = imageops::grayscale(&shrink(img, 1600));
    let (w, h) = (g.width() as f32, g.height() as f32);
    // a little more than the part, so that its rim does not stay as a line
    let mid = (
        c.iter().map(|p| p.0).sum::<f32>() / 4.0,
        c.iter().map(|p| p.1).sum::<f32>() / 4.0,
    );
    let q = c.map(|p| {
        let grow = |v: f32, m: f32| m + (v - m) * 1.04;
        (grow(p.0, mid.0), grow(p.1, mid.1))
    });
    let within = |x: f32, y: f32| {
        (0..4).all(|i| {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0) > 0.0
        })
    };
    let (mut rest, mut inside) = (vec![], vec![]);
    for (x, y, p) in g.enumerate_pixels() {
        match within(x as f32 / w, y as f32 / h) {
            true => inside.push((x, y)),
            false => rest.push(p.0[0] as i32),
        }
    }
    let ground = median(&mut rest).unwrap_or(255) as u8;
    for (x, y) in inside {
        g.put_pixel(x, y, image::Luma([ground]));
    }
    // light type on a dark ground is read worse than the other way round
    if ground < 110 {
        imageops::invert(&mut g);
    }
    g
}

/// Two words nobody doubts. Fewer may be the grain of a table.
pub fn has_text<'a>(words: impl Iterator<Item = (&'a str, f32)>) -> bool {
    words.filter(|(t, conf)| is_word(t, *conf)).take(2).count() == 2
}

fn is_word(text: &str, conf: f32) -> bool {
    conf >= 0.75 && text.chars().filter(|c| c.is_alphanumeric()).count() >= 3
}

/// The part of a page between the corners, as a page of its own.
pub fn cut(img: &DynamicImage, c: &Corners) -> DynamicImage {
    let out = flatten(&opaque(img), c);
    match img.color().has_color() {
        true => DynamicImage::ImageRgb8(out),
        false => DynamicImage::ImageLuma8(imageops::grayscale(&out)),
    }
}

/// Clear areas are paper, not black.
pub fn opaque(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let a = img.to_rgba8();
    RgbImage::from_fn(a.width(), a.height(), |x, y| {
        let p = a.get_pixel(x, y).0;
        let mix = |c: u8| ((c as u32 * p[3] as u32 + 255 * (255 - p[3] as u32)) / 255) as u8;
        Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    })
}

/// The picture with its longest side at most `side`.
pub fn shrink(img: &DynamicImage, side: u32) -> RgbImage {
    let (w, h) = (img.width(), img.height());
    let m = w.max(h);
    if m <= side {
        return opaque(img);
    }
    let f = |v: u32| ((v as u64 * side as u64 / m as u64) as u32).max(1);
    // `thumbnail` averages over the covered pixels and is quick on a page of many megapixels
    opaque(
        &img.thumbnail_exact((f(w) * 2).min(w), (f(h) * 2).min(h))
            .resize_exact(f(w), f(h), FilterType::Triangle),
    )
}

/// Corners as they were after a clockwise quarter turn of the picture.
pub fn turn(c: &Corners, quarters: i64) -> Corners {
    (0..quarters.rem_euclid(4)).fold(*c, |c, _| {
        // what was at the bottom left is now at the top left
        [c[3], c[0], c[1], c[2]].map(|p| (1.0 - p.1, p.0))
    })
}

/// Where a point of a picture turned clockwise by `quarters` was before.
pub fn unturn(p: (f32, f32), quarters: u8) -> (f32, f32) {
    (0..quarters % 4).fold(p, |p, _| (p.1, 1.0 - p.0))
}

/// Corners somebody set: not far outside, in order around the page, not crossed and not all on one line.
pub fn usable(c: &Corners) -> bool {
    c.iter()
        .flat_map(|p| [p.0, p.1])
        .all(|v| (-BEYOND..=1.0 + BEYOND).contains(&v))
        && (0..4).all(|i| {
            let (p, a, b) = (c[i], c[(i + 3) % 4], c[(i + 1) % 4]);
            (b.0 - p.0) * (a.1 - p.1) - (b.1 - p.1) * (a.0 - p.0) > 0.0005
        })
}

fn median(v: &mut [i32]) -> Option<i32> {
    v.sort_unstable();
    v.get(v.len() / 2).copied()
}

/// What changes from the outer to the inner side of a line.
struct Step {
    /// The brightness inside, and how much brighter it is there.
    inner: i32,
    light: i32,
    /// The largest difference of a channel.
    colour: i32,
}

/// Compare both sides of a line that goes clockwise around a sheet, at these distances from it. `None` if
/// there is nothing beyond it.
fn step(
    blurred: &RgbImage,
    a: (f32, f32),
    b: (f32, f32),
    inside: (i32, i32),
    outside: (i32, i32),
) -> Option<Step> {
    let (w, h) = (blurred.width() as f32, blurred.height() as f32);
    let at = |x: f32, y: f32| {
        (x >= 0.0 && y >= 0.0 && x < w && y < h)
            .then(|| blurred.get_pixel(x as u32, y as u32).0.map(|v| v as i32))
    };
    let len = dist(a, b).max(1.0);
    // to the right of the way around: into the sheet
    let into = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
    let (mut inner, mut light, mut colour) = (vec![], vec![], vec![]);
    for s in 0..60 {
        let t = 0.05 + 0.9 * s as f32 / 59.0;
        let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        // the brightest nearby is the ground: lines of text next to the edge do not count
        let ground = |(from, to): (i32, i32)| {
            (from..to)
                .step_by(2)
                .filter_map(|d| at(x + into.0 * d as f32, y + into.1 * d as f32))
                .max_by_key(|p| p.iter().sum::<i32>())
        };
        let (Some(i), Some(o)) = (ground(inside), ground(outside)) else {
            continue;
        };
        let sum = |p: [i32; 3]| p.iter().sum::<i32>() / 3;
        inner.push(sum(i));
        light.push(sum(i) - sum(o));
        colour.push((0..3).map(|k| (i[k] - o[k]).abs()).max().unwrap_or(0));
    }
    if light.len() < 30 {
        return None;
    }
    Some(Step {
        inner: median(&mut inner)?,
        light: median(&mut light)?,
        colour: median(&mut colour)?,
    })
}

/// A sheet that nearly fills the photo, or reaches out of it, has no closed outline. Look for each of its
/// sides by itself: a straight edge near the border with paper on the inner side and something darker or of
/// another colour beyond it. A side that is not found is the border of the photo.
fn by_edges(small: &RgbImage, blurred: &RgbImage) -> Option<Corners> {
    let (w, h) = small.dimensions();
    if w < 50 || h < 50 {
        return None;
    }
    let edges = [imageops::grayscale(small), weakest(small)].map(|c| {
        dilate(
            &canny(&gaussian_blur_f32(&c, 1.5), 15.0, 45.0),
            Norm::LInf,
            1,
        )
    });
    let hit = |x: f32, y: f32| {
        let (x, y) = (x as u32, y as u32);
        x < w && y < h && edges.iter().any(|e| e.get_pixel(x, y).0[0] > 0)
    };
    let (fw, fh) = ((w - 1) as f32, (h - 1) as f32);
    let side = |i: usize| {
        // the line that leaves the border by `p` at its start and by `q` at its end
        let line = |p: f32, q: f32| match i {
            0 => ((0.0, p), (fw, q)),
            1 => ((fw - p, 0.0), (fw - q, fh)),
            2 => ((fw, fh - p), (0.0, fh - q)),
            _ => ((p, fh), (q, 0.0)),
        };
        let (deep, len) = if i.is_multiple_of(2) {
            (fh, fw)
        } else {
            (fw, fh)
        };
        let reach = (deep * 0.3) as i32;
        let slant = (len * 0.14) as i32;
        let mut all = vec![];
        for p in (4..reach).step_by(2) {
            for q in ((p - slant).max(4)..(p + slant).min(reach)).step_by(2) {
                let (a, b) = line(p as f32, q as f32);
                let n = (0..100)
                    .filter(|s| {
                        let t = (*s as f32 + 0.5) / 100.0;
                        hit(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
                    })
                    .count();
                if n >= 55 {
                    all.push((n, a, b));
                }
            }
        }
        all.sort_by_key(|l| std::cmp::Reverse(l.0));
        all.into_iter()
            .take(60)
            .find(|(_, a, b)| {
                step(blurred, *a, *b, (5, 17), (-17, -4))
                    .is_some_and(|s| s.colour >= 15 && s.light >= 8)
            })
            .map_or(line(0.0, 0.0), |(_, a, b)| (a, b))
    };
    let lines: [_; 4] = std::array::from_fn(side);
    let mut q = [(0.0, 0.0); 4];
    for (i, corner) in q.iter_mut().enumerate() {
        let ((p, p2), (r, r2)) = (lines[(i + 3) % 4], lines[i]);
        let (d, e) = ((p2.0 - p.0, p2.1 - p.1), (r2.0 - r.0, r2.1 - r.1));
        let det = d.0 * e.1 - d.1 * e.0;
        if det.abs() < 1.0 {
            return None;
        }
        let t = ((r.0 - p.0) * e.1 - (r.1 - p.1) * e.0) / det;
        *corner = (p.0 + d.0 * t, p.1 + d.1 * t);
    }
    plausible(&q).then(|| drawn_in(q, 3.0, w, h))
}

/// Does the left or the right side deviate from upright, by more than rounding can?
fn leans(c: &Corners, small: &RgbImage) -> bool {
    let off = |a: usize, b: usize| (c[a].0 - c[b].0).abs() * small.width() as f32;
    off(0, 3).max(off(1, 2)) >= 5.0
}

/// Corners in pixels as fractions, moved a little inside: a rim of table looks worse than a hair less paper.
fn drawn_in(q: [(f32, f32); 4], by: f32, w: u32, h: u32) -> Corners {
    let f = |v: f32, m: u32| (v / (m - 1) as f32).clamp(0.0, 1.0);
    let c = (
        q.iter().map(|p| p.0).sum::<f32>() / 4.0,
        q.iter().map(|p| p.1).sum::<f32>() / 4.0,
    );
    q.map(|p| {
        let k = 1.0 - by / dist(p, c).max(25.0);
        (f(c.0 + (p.0 - c.0) * k, w), f(c.1 + (p.1 - c.1) * k, h))
    })
}

/// White paper and light wood are equally bright, but wood has little blue: the weakest channel tells them apart.
fn weakest(img: &RgbImage) -> GrayImage {
    GrayImage::from_fn(img.width(), img.height(), |x, y| {
        let p = img.get_pixel(x, y).0;
        image::Luma([p[0].min(p[1]).min(p[2])])
    })
}

/// Is that really a sheet with something else around it? A frame, a table or a picture on a page that
/// fits looks alike, but has the same paper on both sides of its outline, or text around it.
/// At least `free` of its sides must not be the border of the picture.
fn is_paper(blurred: &RgbImage, c: &Corners, free: usize, words: Option<&[(f32, f32)]>) -> bool {
    let (w, h) = (blurred.width() as f32, blurred.height() as f32);
    let q = c.map(|p| (p.0 * (w - 1.0), p.1 * (h - 1.0)));
    let (mut inner, mut brighter, mut sides, mut apart) = (vec![], vec![], 0usize, 0usize);
    let mut banded = true;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        // `sheets` stays a little inside of the edge
        let Some(step) = step(blurred, a, b, (2, 14), (-24, -10)) else {
            // this side is the border of the picture
            continue;
        };
        banded &= i.is_multiple_of(2);
        sides += 1;
        if step.colour >= 12 {
            apart += 1;
        }
        inner.push(step.inner);
        brighter.push(step.light);
    }
    // a side may lie in the shadow, but there is paper along each
    let lit = inner.iter().max().copied().unwrap_or(0);
    if inner.iter().any(|i| i * 3 < lit) {
        return false;
    }
    // from edge to edge at the top and the bottom only: a letterhead and its footer
    if free > 1 && banded {
        return false;
    }
    // one side may be lost in a shadow
    if sides < free || apart < sides.min(3) {
        return false;
    }
    let (mut inside, mut outside) = (0, 0);
    if let Some(words) = words {
        let mid = (
            c.iter().map(|p| p.0).sum::<f32>() / 4.0,
            c.iter().map(|p| p.1).sum::<f32>() / 4.0,
        );
        let wide = c.map(|p| (mid.0 + (p.0 - mid.0) * 1.05, mid.1 + (p.1 - mid.1) * 1.05));
        for p in words {
            let within = (0..4).all(|i| {
                let (a, b) = (wide[i], wide[(i + 1) % 4]);
                (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) > 0.0
            });
            if within { inside += 1 } else { outside += 1 }
        }
    }
    if outside >= 2 {
        return false;
    }
    // paper is bright and lies on something darker, or it has text on it
    inside >= 5 || median(&mut brighter).unwrap_or(0) >= 8 && median(&mut inner).unwrap_or(0) >= 90
}

/// The black bars some scanners and apps leave around a page.
fn dark_margins(small: &RgbImage) -> Option<Corners> {
    let gray = imageops::grayscale(small);
    let (w, h) = gray.dimensions();
    let black = |n: u32, px: &dyn Fn(u32) -> u8| {
        (0..n).filter(|i| px(*i) < 60).count() * 100 >= n as usize * 96
    };
    let row = |y: u32| black(w, &|x| gray.get_pixel(x, y).0[0]);
    let t = (0..h).take_while(|y| row(*y)).count() as u32;
    if t > h / 2 {
        return None;
    }
    let b = (0..h).rev().take_while(|y| row(*y)).count() as u32;
    // columns count between the bars at the top and the bottom only
    let n = h - t - b;
    let col = |x: u32| black(n, &|y| gray.get_pixel(x, t + y).0[0]);
    let l = (0..w).take_while(|x| col(*x)).count() as u32;
    if l > w / 2 {
        return None;
    }
    let r = (0..w).rev().take_while(|x| col(*x)).count() as u32;
    if t + b + l + r == 0 || b > h / 2 || r > w / 2 {
        return None;
    }
    // the edge itself is a mix of both
    let edge = |v: u32, n: u32| {
        if v == 0 {
            0.0
        } else {
            (v + 1) as f32 / n as f32
        }
    };
    let (l, t, r, b) = (edge(l, w), edge(t, h), 1.0 - edge(r, w), 1.0 - edge(b, h));
    Some([(l, t), (r, t), (r, b), (l, b)])
}

/// The page turned back by the few degrees its lines of text are off, if they are.
fn crooked(img: &DynamicImage, words: Option<&[(f32, f32)]>) -> Option<Corners> {
    // a photo without text has edges in all directions
    if words.is_some_and(|w| w.len() < 15) {
        return None;
    }
    let gray = imageops::grayscale(&shrink(img, 1000));
    let deg = skew(&gray)?;
    let (w, h) = (img.width() as f32, img.height() as f32);
    let (sin, cos) = deg.to_radians().sin_cos();
    Some(WHOLE.map(|p| {
        let (x, y) = ((p.0 - 0.5) * w, (p.1 - 0.5) * h);
        (0.5 + (x * cos - y * sin) / w, 0.5 + (x * sin + y * cos) / h)
    }))
}

/// By how many degrees clockwise the lines of a page are off. Seen along the lines, the rows of a page
/// are either full of ink or empty; seen at any other angle they blur into each other.
fn skew(gray: &GrayImage) -> Option<f32> {
    let level = otsu_level(gray);
    let mut ink: Vec<(f32, f32)> = gray
        .enumerate_pixels()
        .filter(|(_, _, p)| p.0[0] <= level)
        .map(|(x, y, _)| (x as f32, y as f32))
        .collect();
    let share = ink.len() as f32 / gray.len().max(1) as f32;
    if ink.len() < 500 || share > 0.4 {
        return None;
    }
    // fewer will do, but not every n-th: that is a grid, which has rows of its own at some angle
    let every = ink.len().div_ceil(60_000) as u32;
    let mut dice = 1u32;
    ink.retain(|_| {
        dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (dice >> 16).is_multiple_of(every)
    });
    let reach = (gray.width() + gray.height()) as usize;
    let sharpness = |deg: f32| {
        let (sin, cos) = deg.to_radians().sin_cos();
        let mut rows = vec![0f64; reach * 2];
        for (x, y) in &ink {
            let r = y * cos - x * sin + gray.width() as f32 * 0.5;
            if let Some(n) = rows.get_mut(r.max(0.0) as usize) {
                *n += 1.0;
            }
        }
        rows.windows(2).map(|p| (p[1] - p[0]).powi(2)).sum::<f64>()
    };
    let best = |from: f32, step: f32, n: i32| {
        (0..=n)
            .map(|i| from + i as f32 * step)
            .map(|d| (d, sharpness(d)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
    };
    let rough = best(-10.0, 0.5, 40)?.0;
    // at the end of the range it is no maximum
    if rough.abs() > 9.0 {
        return None;
    }
    let (deg, sharp) = best(rough - 0.5, 0.1, 10)?;
    // less than that nobody sees; and the lines must be clearly sharper that way
    (deg.abs() >= 0.8 && sharp >= 1.3 * sharpness(0.0)).then_some(deg)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Bring four corners into the order top left, top right, bottom right, bottom left.
fn order(p: [(f32, f32); 4]) -> [(f32, f32); 4] {
    let c = (
        p.iter().map(|q| q.0).sum::<f32>() / 4.0,
        p.iter().map(|q| q.1).sum::<f32>() / 4.0,
    );
    let mut q = p;
    // clockwise on a screen, where y points down
    q.sort_by(|a, b| {
        (a.1 - c.1)
            .atan2(a.0 - c.0)
            .total_cmp(&(b.1 - c.1).atan2(b.0 - c.0))
    });
    let first = (0..4)
        .min_by(|a, b| (q[*a].0 + q[*a].1).total_cmp(&(q[*b].0 + q[*b].1)))
        .unwrap_or(0);
    q.rotate_left(first);
    q
}

/// Every corner turns the same way and none is sharper than 40° or flatter than 140°; seen at an angle, the
/// far side is shorter than the near one, but not half as long.
fn plausible(q: &[(f32, f32); 4]) -> bool {
    let side = |i: usize| dist(q[i], q[(i + 1) % 4]);
    let alike = |a: f32, b: f32| a.min(b) >= 0.55 * a.max(b);
    alike(side(0), side(2))
        && alike(side(1), side(3))
        && (0..4).all(|i| {
            let (p, a, b) = (q[i], q[(i + 3) % 4], q[(i + 1) % 4]);
            let (u, v) = ((a.0 - p.0, a.1 - p.1), (b.0 - p.0, b.1 - p.1));
            let cross = v.0 * u.1 - v.1 * u.0;
            let cos = (u.0 * v.0 + u.1 * v.1) / (dist(p, a) * dist(p, b)).max(1e-6);
            cross > 0.0 && cos.abs() < 0.766
        })
}

/// What in a photo looks like a sheet of paper, the most likely one first.
fn sheets(small: &RgbImage) -> Vec<Corners> {
    let (w, h) = small.dimensions();
    if w < 50 || h < 50 {
        return vec![];
    }
    let mut found = outlines(&imageops::grayscale(small));
    found.extend(outlines(&weakest(small)));
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found
        .into_iter()
        .map(|(_, q)| drawn_in(q, 4.0, w, h))
        .collect()
}

/// Areas with four corners in one channel, in pixels, and how much each looks like a sheet.
fn outlines(channel: &GrayImage) -> Vec<(f32, [(f32, f32); 4])> {
    let gray = gaussian_blur_f32(channel, 1.5);
    let (w, h) = gray.dimensions();
    let edges = canny(&gray, 15.0, 45.0);
    // closes gaps where the edge is faint
    let thick = dilate(&edges, Norm::LInf, 2);
    // a light sheet on a darker table is one bright region, even with a broken outline
    let bright = threshold(&gray, otsu_level(&gray), ThresholdType::Binary);

    let area_of = |h: &[Point<i32>]| contour_area(h);
    let all = (w * h) as f64;
    let mut shapes: Vec<Vec<Point<i32>>> = vec![];
    let mut cells: Vec<Vec<Point<i32>>> = vec![];
    for mask in [&thick, &bright] {
        // a frame of background: a sheet touching the border still has a closed outline
        let mut framed = GrayImage::new(w + 2, h + 2);
        imageops::replace(&mut framed, mask, 1, 1);
        for c in find_contours::<i32>(&framed) {
            if c.points.len() < 40 {
                continue;
            }
            let hull = convex_hull(c.points);
            if hull.len() < 4 || area_of(&hull) < 0.04 * all {
                continue;
            }
            if c.border_type == BorderType::Hole {
                cells.push(hull.clone());
            }
            shapes.push(hull);
        }
    }
    // the edge of a shadow or a fold cuts a sheet in two: also try what two areas make together
    cells.sort_by(|a, b| area_of(b).total_cmp(&area_of(a)));
    cells.truncate(8);
    for i in 0..cells.len() {
        for j in i + 1..cells.len() {
            shapes.push(convex_hull([cells[i].as_slice(), &cells[j]].concat()));
        }
    }

    let mut found: Vec<(f32, [(f32, f32); 4])> = vec![];
    for hull in shapes {
        if area_of(&hull) < 0.12 * all {
            continue;
        }
        let Some(q) = four_corners(&hull) else {
            continue;
        };
        let q = order(sharpen(&hull, q).map(|p| (p.0 - 1.0, p.1 - 1.0)));
        if !plausible(&q) {
            continue;
        }
        let area = contour_area(&q.map(|p| Point::new(p.0 as f64, p.1 as f64))) as f32;
        // the area must really have that shape, and its sides must lie on edges of the photo
        let shape = area_of(&hull) as f32 / area;
        if !(0.9..1.12).contains(&shape) {
            continue;
        }
        // where paper and table are alike the edge is faint; then the shape must be right to the point
        let support = support(&thick, &q);
        if support
            < if (shape - 1.0).abs() < 0.03 {
                0.42
            } else {
                0.6
            }
        {
            continue;
        }
        found.push((area * support * support, q));
    }
    found
}

/// Leave out the corner that matters least until four are left. Whether the result still has the
/// shape of the hull is checked by the caller.
fn four_corners(hull: &[Point<i32>]) -> Option<[Point<i32>; 4]> {
    let mut p = hull.to_vec();
    while p.len() > 4 {
        let n = p.len();
        let cut = |i: usize| {
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            ((b.x - a.x) as i64 * (c.y - a.y) as i64 - (b.y - a.y) as i64 * (c.x - a.x) as i64)
                .abs()
        };
        let least = (0..n).min_by_key(|i| cut(*i))?;
        p.remove(least);
    }
    p.try_into().ok()
}

/// Smoothing rounds the corners of a sheet. Its sides are still straight, so lay a line along each
/// side, leaving out the parts near the corners, and take the points where these lines meet.
fn sharpen(hull: &[Point<i32>], q: [Point<i32>; 4]) -> [(f32, f32); 4] {
    let q = q.map(|p| (p.x as f32, p.y as f32));
    let n = hull.len();
    let mut dense = vec![];
    for i in 0..n {
        let (a, b) = (hull[i], hull[(i + 1) % n]);
        let (dx, dy) = ((b.x - a.x) as f32, (b.y - a.y) as f32);
        let steps = dx.abs().max(dy.abs()).max(1.0) as usize;
        dense.extend((0..steps).map(|s| {
            let t = s as f32 / steps as f32;
            (a.x as f32 + dx * t, a.y as f32 + dy * t)
        }));
    }
    // a line as a point on it and its direction
    let lines: Vec<((f32, f32), (f32, f32))> = (0..4)
        .map(|i| {
            let (a, b) = (q[i], q[(i + 1) % 4]);
            let len = dist(a, b).max(1.0);
            let d = ((b.0 - a.0) / len, (b.1 - a.1) / len);
            let near: Vec<(f32, f32)> = dense
                .iter()
                .copied()
                .filter(|p| {
                    let (x, y) = (p.0 - a.0, p.1 - a.1);
                    let along = (x * d.0 + y * d.1) / len;
                    (0.12..0.88).contains(&along) && (x * d.1 - y * d.0).abs() < len * 0.06
                })
                .collect();
            if near.len() < 10 {
                return (a, d);
            }
            let m = near.len() as f32;
            let c = (
                near.iter().map(|p| p.0).sum::<f32>() / m,
                near.iter().map(|p| p.1).sum::<f32>() / m,
            );
            let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
            for p in &near {
                let (x, y) = (p.0 - c.0, p.1 - c.1);
                xx += x * x;
                xy += x * y;
                yy += y * y;
            }
            let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
            (c, (angle.cos(), angle.sin()))
        })
        .collect();
    std::array::from_fn(|i| {
        let ((p, d), (r, e)) = (lines[(i + 3) % 4], lines[i]);
        let det = d.0 * e.1 - d.1 * e.0;
        if det.abs() < 0.1 {
            return q[i];
        }
        let t = ((r.0 - p.0) * e.1 - (r.1 - p.1) * e.0) / det;
        let x = (p.0 + d.0 * t, p.1 + d.1 * t);
        // far from where the corner was: do not trust it
        if dist(x, q[i]) < WORK_SIDE as f32 * 0.06 {
            x
        } else {
            q[i]
        }
    })
}

/// The share of the outline that lies on an edge, or on the border of the photo.
fn support(edges: &GrayImage, q: &[(f32, f32); 4]) -> f32 {
    let (w, h) = (edges.width() as i32, edges.height() as i32);
    let (mut hit, mut n) = (0, 0);
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let steps = dist(a, b).max(1.0) as usize;
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let (x, y) = (
                (a.0 + (b.0 - a.0) * t) as i32,
                (a.1 + (b.1 - a.1) * t) as i32,
            );
            n += 1;
            let near = (-1..=1).any(|dx| {
                (-1..=1).any(|dy| {
                    let (x, y) = (x + dx, y + dy);
                    x >= 0
                        && y >= 0
                        && x < w
                        && y < h
                        && edges.get_pixel(x as u32, y as u32).0[0] > 0
                })
            });
            // half: the border says nothing about the sheet, but does not speak against it
            hit += if near {
                2
            } else if x <= 2 || y <= 2 || x >= w - 3 || y >= h - 3 {
                1
            } else {
                0
            };
        }
    }
    hit as f32 / (2 * n.max(1)) as f32
}

/// The sheet between the corners as a rectangle.
pub fn flatten(img: &RgbImage, c: &Corners) -> RgbImage {
    let (w, h) = img.dimensions();
    let from = c.map(|p| (p.0 * (w - 1) as f32, p.1 * (h - 1) as f32));
    let ow = dist(from[0], from[1])
        .max(dist(from[3], from[2]))
        .round()
        .max(8.0);
    let oh = dist(from[0], from[3])
        .max(dist(from[1], from[2]))
        .round()
        .max(8.0);
    // never more pixels than there were, whatever the corners
    let most = (w as f32 * h as f32).max(64.0);
    let k = (most / (ow * oh)).sqrt().min(1.0);
    let (ow, oh) = ((ow * k).floor().max(8.0), (oh * k).floor().max(8.0));
    let to = [
        (0.0, 0.0),
        (ow - 1.0, 0.0),
        (ow - 1.0, oh - 1.0),
        (0.0, oh - 1.0),
    ];
    let Some(p) = Projection::from_control_points(from, to) else {
        return img.clone();
    };
    let mut out = RgbImage::new(ow as u32, oh as u32);
    warp_into(
        img,
        p,
        Interpolation::Bilinear,
        Border::Constant(Rgb([255; 3])),
        &mut out,
    );
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A sheet with lines of "text" at an angle on a table, half of it in shadow.
    pub fn photo(corners: Corners, table: u8, shadow: bool) -> RgbImage {
        let (w, h) = (1200u32, 1600u32);
        let sheet = RgbImage::from_fn(800, 1130, |x, y| {
            let line = y % 40 > 28
                && (80..720).contains(&x)
                && (100..1030).contains(&y)
                && (x / 9) % 5 != 0;
            // the top left has a block, so that turning can be seen
            let block = (60..200).contains(&x) && (40..80).contains(&y);
            Rgb(if line || block {
                [40, 40, 45]
            } else {
                [236, 233, 225]
            })
        });
        let to = corners.map(|c| (c.0 * w as f32, c.1 * h as f32));
        let p = Projection::from_control_points(
            [(0.0, 0.0), (799.0, 0.0), (799.0, 1129.0), (0.0, 1129.0)],
            to,
        )
        .unwrap();
        let mut out = RgbImage::new(w, h);
        // the table has some grain
        let bg = Rgb([table, table.saturating_sub(12), table.saturating_sub(25)]);
        warp_into(
            &sheet,
            p,
            Interpolation::Bilinear,
            Border::Constant(bg),
            &mut out,
        );
        for (x, y, px) in out.enumerate_pixels_mut() {
            let grain = ((x * 31 + y * 17) % 7) as i32 - 3;
            let light = if shadow && x > w / 2 { 0.55 } else { 1.0 };
            for c in &mut px.0 {
                *c = ((*c as i32 + grain).clamp(0, 255) as f32 * light) as u8;
            }
        }
        out
    }
    pub const TILTED: Corners = [(0.18, 0.12), (0.85, 0.17), (0.80, 0.90), (0.10, 0.84)];

    fn far(a: &Corners, b: &Corners) -> f32 {
        a.iter()
            .zip(b)
            .map(|(p, q)| dist(*p, *q))
            .fold(0.0, f32::max)
    }

    fn detect(small: &RgbImage) -> Option<Corners> {
        sheets(small).first().copied()
    }
    fn small(img: &RgbImage) -> RgbImage {
        shrink(&DynamicImage::ImageRgb8(img.clone()), WORK_SIDE)
    }
    fn look(img: RgbImage) -> Option<Corners> {
        propose(&DynamicImage::ImageRgb8(img), None)
    }

    /// A page with lines of words, `degrees` clockwise.
    pub fn page(degrees: f32) -> RgbImage {
        let (w, h) = (1240.0f32, 1754.0f32);
        let (sin, cos) = degrees.to_radians().sin_cos();
        RgbImage::from_fn(w as u32, h as u32, |x, y| {
            let (dx, dy) = (x as f32 - w / 2.0, y as f32 - h / 2.0);
            let (px, py) = (dx * cos + dy * sin + w / 2.0, dy * cos - dx * sin + h / 2.0);
            let (col, row) = (px as i32 / 14, py as i32 / 40);
            let ink = (140.0..1100.0).contains(&px)
                && (160.0..1500.0).contains(&py)
                && (py as i32) % 40 < 16
                && (col * 7 + row * 3) % 6 != 0
                && (px as i32) % 14 < 9;
            Rgb(if ink { [30; 3] } else { [252; 3] })
        })
    }

    #[test]
    fn finds_a_tilted_sheet() {
        for (table, shadow) in [(90, false), (40, false), (150, false), (70, true)] {
            let c = detect(&small(&photo(TILTED, table, shadow)))
                .unwrap_or_else(|| panic!("nothing found, table {table}"));
            assert!(
                far(&c, &TILTED) < 0.022,
                "table {table} shadow {shadow}: {c:?}"
            );
        }
    }

    #[test]
    fn finds_a_rotated_sheet_and_a_sheet_reaching_the_border() {
        // held sideways by 30°
        let r: Corners = [(0.45, 0.12), (0.92, 0.40), (0.55, 0.88), (0.08, 0.60)];
        let c = detect(&small(&photo(r, 60, false))).unwrap();
        assert!(far(&c, &r) < 0.025 || far(&c, &order(r)) < 0.025, "{c:?}");
        let edge: Corners = [(0.0, 0.0), (0.9, 0.0), (0.9, 0.95), (0.0, 0.95)];
        let c = detect(&small(&photo(edge, 60, false))).unwrap();
        assert!(far(&c, &edge) < 0.03, "{c:?}");
    }

    #[test]
    fn finds_nothing_where_there_is_no_sheet() {
        let plain = RgbImage::from_fn(800, 600, |x, y| Rgb([(100 + (x + y) % 5) as u8; 3]));
        assert_eq!(detect(&small(&plain)), None);
        // light from one side, no edges
        let gradient = RgbImage::from_fn(800, 600, |x, _| Rgb([(60 + x / 5) as u8; 3]));
        assert_eq!(detect(&small(&gradient)), None);
        assert_eq!(detect(&small(&RgbImage::new(10, 10))), None);
    }

    #[test]
    fn a_photographed_sheet_is_proposed() {
        for (table, shadow) in [(90, false), (40, false), (70, true)] {
            let c = look(photo(TILTED, table, shadow)).unwrap();
            assert!(far(&c, &TILTED) < 0.03, "table {table}: {c:?}");
        }
        // text on the sheet speaks for it, text beside it against it
        let img = DynamicImage::ImageRgb8(photo(TILTED, 90, false));
        let mark = |at| Mark {
            text: "Rechnung",
            conf: 0.9,
            at,
        };
        let on: Vec<Mark> = (0..20)
            .map(|i| mark((0.4, 0.3 + i as f32 * 0.02)))
            .collect();
        assert!(propose(&img, Some(&on)).is_some());
        let beside: Vec<Mark> = (0..20).map(|i| mark((0.95, i as f32 * 0.05))).collect();
        assert_eq!(propose(&img, Some(&beside)), None);
    }

    #[test]
    fn a_page_that_fits_is_left_alone() {
        assert_eq!(look(page(0.0)), None);
        assert_eq!(look(page(0.4)), None);
        // a frame, a shaded box and a dark picture on the page are no sheets
        for (fill, rim) in [(252, 20), (225, 225), (40, 40)] {
            let mut p = page(0.0);
            for y in 300..1300 {
                for x in 200..1050 {
                    let edge = !(306..1294).contains(&y) || !(206..1044).contains(&x);
                    p.put_pixel(x, y, Rgb([if edge { rim } else { fill }; 3]));
                }
            }
            assert_eq!(look(p), None, "fill {fill} rim {rim}");
        }
        assert_eq!(look(RgbImage::from_pixel(900, 1200, Rgb([255; 3]))), None);
        assert_eq!(look(RgbImage::new(900, 1200)), None);
        assert_eq!(look(RgbImage::new(3, 2)), None);
        assert_eq!(look(RgbImage::new(2000, 1)), None);
    }

    #[test]
    fn a_letterhead_is_part_of_the_page() {
        let mut p = page(0.0);
        for y in 0..150 {
            for x in 0..p.width() {
                p.put_pixel(x, y, Rgb([11, 79, 138]));
            }
        }
        assert_eq!(look(p.clone()), None);
        // and so is a footer
        for y in 1650..1754 {
            for x in 0..p.width() {
                p.put_pixel(x, y, Rgb([11, 79, 138]));
            }
        }
        assert_eq!(look(p), None);
        // a white panel on a coloured page: the title above it tells
        let mut p = RgbImage::from_pixel(1000, 1414, Rgb([232, 178, 58]));
        imageops::replace(
            &mut p,
            &RgbImage::from_pixel(840, 900, Rgb([255; 3])),
            80,
            170,
        );
        let mark = |conf, x| Mark {
            text: "Sommerfest",
            conf,
            at: (x, 0.06),
        };
        let img = DynamicImage::ImageRgb8(p);
        assert_eq!(propose(&img, Some(&[mark(0.9, 0.2), mark(0.9, 0.5)])), None);
        // an outline that runs through such a title has no paper along its upper side
        let mut p = RgbImage::from_pixel(1414, 795, Rgb([29, 43, 83]));
        let panel = RgbImage::from_pixel(1294, 565, Rgb([255; 3]));
        imageops::replace(&mut p, &panel, 60, 170);
        let blurred = gaussian_blur_f32(&small(&p), 1.5);
        let from = |top| [(0.045, top), (0.955, top), (0.955, 0.92), (0.045, 0.92)];
        assert!(!is_paper(&blurred, &from(0.09), 2, None));
        assert!(is_paper(&blurred, &from(0.22), 2, None));
        // the grain of a table read as words does not
        assert!(propose(&img, Some(&[mark(0.3, 0.2), mark(0.3, 0.5)])).is_some());
    }

    #[test]
    fn a_cut_has_no_more_pixels_than_the_picture() {
        let img = DynamicImage::ImageRgb8(RgbImage::new(400, 300));
        let out = cut(
            &img,
            &[(-0.25, -0.25), (1.25, -0.25), (1.25, 1.25), (-0.25, 1.25)],
        );
        assert!(out.width() * out.height() <= 400 * 300);
        assert!((out.width() as f32 / out.height() as f32 - 4.0 / 3.0).abs() < 0.02);
    }

    #[test]
    fn a_sheet_reaching_out_of_the_photo_is_found_by_its_sides() {
        // cut off by the photo at the top and the bottom, on wood nearly as bright as the paper
        let mut img = RgbImage::from_pixel(900, 1200, Rgb([222, 180, 120]));
        for (x, y, p) in img.enumerate_pixels_mut() {
            let left = 80.0 + y as f32 * 0.02;
            if x as f32 > left && (x as f32) < left + 720.0 {
                let ink = y % 30 < 6 && (x / 7) % 4 != 0 && x > 170 && x < 730;
                *p = Rgb(if ink { [60, 60, 80] } else { [200, 198, 192] });
            }
        }
        let small = small(&img);
        let c = by_edges(&small, &gaussian_blur_f32(&small, 1.5)).unwrap();
        let want = [(0.089, 0.0), (0.889, 0.0), (0.915, 1.0), (0.115, 1.0)];
        assert!(far(&c, &want) < 0.02, "{c:?}");
    }

    #[test]
    fn a_crooked_letterhead_is_straightened_not_cut_off() {
        let band = |p: &mut RgbImage, from: u32, to: u32| {
            for y in from..to {
                for x in 0..p.width() {
                    p.put_pixel(x, y, Rgb([11, 79, 138]));
                }
            }
        };
        let mut img = page(0.0);
        band(&mut img, 0, 150);
        band(&mut img, 1650, 1754);
        // the scanner drew it in by two degrees and left white beside it
        let slope = 2f32.to_radians().tan();
        let img = RgbImage::from_fn(1240, 1754, |x, y| {
            let from = y as f32 - x as f32 * slope + 20.0;
            match from {
                f if (0.0..1754.0).contains(&f) => *img.get_pixel(x, f as u32),
                _ => Rgb([252; 3]),
            }
        });
        let c = look(img).expect("it is crooked");
        assert!(c[0].1 < 0.05 && c[2].1 > 0.95, "{c:?}");
    }

    #[test]
    fn only_what_is_around_the_part_is_looked_at() {
        let mut img = RgbImage::from_pixel(1000, 1000, Rgb([200; 3]));
        for x in 0..1000 {
            img.put_pixel(x, 50, Rgb([0; 3]));
            img.put_pixel(x, 500, Rgb([0; 3]));
        }
        let c = [(0.2, 0.2), (0.8, 0.2), (0.8, 0.8), (0.2, 0.8)];
        let g = around(&DynamicImage::ImageRgb8(img), &c);
        let at = |x, y| g.get_pixel(x, y).0[0];
        assert_eq!((at(500, 50), at(100, 500), at(500, 500)), (0, 0, 200));
        // on a dark ground, light type is made dark
        let dark = DynamicImage::ImageRgb8(RgbImage::from_pixel(100, 100, Rgb([20; 3])));
        assert_eq!(around(&dark, &c).get_pixel(5, 5).0[0], 235);
        assert!(has_text(
            [("Sommerfest", 0.9), ("im", 0.9), ("Garten", 0.9)].into_iter()
        ));
        assert!(!has_text(
            [("Sommerfest", 0.9), ("im", 0.9), ("~|", 0.9)].into_iter()
        ));
        assert!(!has_text(
            [("Sommerfest", 0.4), ("Garten", 0.9)].into_iter()
        ));
    }

    #[test]
    fn what_was_cut_fits() {
        for img in [photo(TILTED, 60, false), page(3.0)] {
            let c = look(img.clone()).unwrap();
            let done = cut(&DynamicImage::ImageRgb8(img), &c);
            assert_eq!(propose(&done, None), None);
        }
    }

    #[test]
    fn crooked_text_is_straightened() {
        for deg in [-6.0, -1.5, 1.5, 4.0] {
            let c = look(page(deg)).unwrap_or_else(|| panic!("{deg}° not seen"));
            assert!(usable(&c), "{c:?}");
            // measured along the top edge of the part to keep
            let (dx, dy) = ((c[1].0 - c[0].0) * 1240.0, (c[1].1 - c[0].1) * 1754.0);
            let found = dy.atan2(dx).to_degrees();
            assert!((found - deg).abs() < 0.25, "{deg}° taken for {found}°");
        }
        // too little text to tell
        let img = DynamicImage::ImageRgb8(page(4.0));
        assert_eq!(propose(&img, Some(&[])), None);
    }

    #[test]
    fn black_bars_are_cut_off() {
        let mut img = RgbImage::from_pixel(1600, 1754, Rgb([8; 3]));
        imageops::replace(&mut img, &page(0.0), 0, 0);
        let c = look(img).unwrap();
        let want = [(0.0, 0.0), (0.775, 0.0), (0.775, 1.0), (0.0, 1.0)];
        assert!(far(&c, &want) < 0.02, "{c:?}");
    }

    #[test]
    fn corners_turn_with_the_page() {
        assert_eq!(turn(&WHOLE, 1), WHOLE);
        let c = [(0.1, 0.2), (0.7, 0.2), (0.7, 0.9), (0.1, 0.9)];
        let near = |a: Corners, b: Corners| assert!(far(&a, &b) < 1e-5, "{a:?} {b:?}");
        near(
            turn(&c, 1),
            [(0.1, 0.1), (0.8, 0.1), (0.8, 0.7), (0.1, 0.7)],
        );
        near(turn(&turn(&c, 1), -1), c);
        near(turn(&c, 270), turn(&c, 2));
        // the top left corner is at the top right after one turn
        assert_eq!(unturn((1.0, 0.0), 1), (0.0, 0.0));
        assert_eq!(unturn((1.0, 1.0), 2), (0.0, 0.0));
        assert_eq!(unturn((0.0, 1.0), 3), (0.0, 0.0));
        assert!(usable(&WHOLE) && !usable(&[(0.0, 0.0); 4]));
        assert!(!usable(&[(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)]));
        assert!(!usable(&[
            (0.0, 0.0),
            (f32::NAN, 0.0),
            (1.0, 1.0),
            (0.0, 1.0)
        ]));
    }
}
