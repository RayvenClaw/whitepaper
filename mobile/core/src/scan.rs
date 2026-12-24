//! Scanning paper: find the sheet in a photo, flatten it, clean it up, and make one PDF of the pages.
use crate::{
    creases,
    store::{About, Store},
    util,
};
use anyhow::{Context, Result, bail};
use image::{
    DynamicImage, GrayImage, ImageDecoder, ImageReader, Luma, Rgb, RgbImage,
    codecs::jpeg::JpegEncoder,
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
    morphology::{Mask, dilate, grayscale_dilate},
    point::Point,
};
use rusqlite::params;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Longest side of a stored photo: about 250 dpi on A4, enough for text recognition.
const MAX_SIDE: u32 = 3000;
pub(crate) const WORK_SIDE: u32 = 500;

/// Corners of the sheet as fractions of the photo: top left, top right, bottom right, bottom left.
pub type Corners = [(f32, f32); 4];
pub const WHOLE: Corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// Colours kept, shadows evened out, paper white.
    Color,
    Gray,
    BlackWhite,
    /// The photo as it is.
    Photo,
}
impl Look {
    pub fn name(self) -> &'static str {
        match self {
            Look::Color => "color",
            Look::Gray => "gray",
            Look::BlackWhite => "bw",
            Look::Photo => "photo",
        }
    }
    pub fn from_name(s: &str) -> Look {
        match s {
            "gray" => Look::Gray,
            "bw" => Look::BlackWhite,
            "photo" => Look::Photo,
            _ => Look::Color,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub id: i64,
    pub photo: PathBuf,
    pub corners: Corners,
    /// Clockwise quarter turns.
    pub turns: u8,
    pub look: Look,
    /// Without its creases, unless it stays the photo it is.
    pub smooth: bool,
}

// ---- pictures ----

/// Decode a picture upright, as its camera data says.
pub fn load(path: &Path) -> Result<RgbImage> {
    let mut d = ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()
        .context("this is not a picture the app can read")?;
    let o = d.orientation()?;
    let mut img = DynamicImage::from_decoder(d).context("the picture is damaged")?;
    img.apply_orientation(o);
    if !img.color().has_alpha() {
        return Ok(img.into_rgb8());
    }
    // JPEG has no transparency: clear areas become paper, not black
    let a = img.into_rgba8();
    Ok(RgbImage::from_fn(a.width(), a.height(), |x, y| {
        let p = a.get_pixel(x, y).0;
        let mix = |c: u8| ((c as u32 * p[3] as u32 + 255 * (255 - p[3] as u32)) / 255) as u8;
        Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    }))
}

fn fit(img: RgbImage, side: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let m = w.max(h);
    if m <= side {
        return img;
    }
    let f = |v: u32| ((v as u64 * side as u64 / m as u64) as u32).max(1);
    // Triangle averages over the covered pixels when shrinking: smooth, and quick enough on a phone
    imageops::resize(&img, f(w), f(h), FilterType::Triangle)
}

fn jpeg(img: &DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut b = vec![];
    img.write_with_encoder(JpegEncoder::new_with_quality(&mut b, quality))?;
    Ok(b)
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// How far apart two sheets are at the corner where they differ most.
pub(crate) fn far(a: &Corners, b: &Corners) -> f32 {
    a.iter()
        .zip(b)
        .map(|(p, q)| dist(*p, *q))
        .fold(0.0, f32::max)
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

/// Every corner turns the same way and none is sharper than 40° or flatter than 140°.
pub fn plausible(q: &[(f32, f32); 4]) -> bool {
    (0..4).all(|i| {
        let (p, a, b) = (q[i], q[(i + 3) % 4], q[(i + 1) % 4]);
        let (u, v) = ((a.0 - p.0, a.1 - p.1), (b.0 - p.0, b.1 - p.1));
        let cross = v.0 * u.1 - v.1 * u.0;
        let cos = (u.0 * v.0 + u.1 * v.1) / (dist(p, a) * dist(p, b)).max(1e-6);
        cross > 0.0 && cos.abs() < 0.766
    })
}

/// Corners the user set: in order around the sheet, not crossed and not all on one line.
pub fn usable(c: &Corners) -> bool {
    (0..4).all(|i| {
        let (p, a, b) = (c[i], c[(i + 3) % 4], c[(i + 1) % 4]);
        (b.0 - p.0) * (a.1 - p.1) - (b.1 - p.1) * (a.0 - p.0) > 0.0005
    })
}

/// A sheet, and how sure it is that it is one: 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Found {
    pub corners: Corners,
    pub sure: f32,
}
/// Less than this is a guess: a box printed on the page, or a wrong corner.
pub(crate) const LIKELY: f32 = 0.75;

/// Four points in pixels.
type Quad = [(f32, f32); 4];

/// Find the sheet of paper. `None` if nothing in the photo looks like one.
pub fn detect(photo: &RgbImage) -> Option<Corners> {
    let small = fit(photo.clone(), WORK_SIDE);
    // white paper and light wood are equally bright, but wood has little blue: the weakest channel tells
    // them apart
    let weakest = GrayImage::from_fn(small.width(), small.height(), |x, y| {
        let p = small.get_pixel(x, y).0;
        Luma([p[0].min(p[1]).min(p[2])])
    });
    find(&[&imageops::grayscale(&small), &weakest])
        // a page that fills the picture is better left whole than cut to a table on it
        .filter(|f| f.sure >= LIKELY)
        .map(|f| f.corners)
}

/// One grey picture of the scene and the edges in it.
struct View {
    gray: GrayImage,
    edges: GrayImage,
    /// The same with the gaps closed where an edge is faint.
    thick: GrayImage,
}

/// The same in small grey pictures of one scene, their longest side about `WORK_SIDE`.
pub(crate) fn find(small: &[&GrayImage]) -> Option<Found> {
    let (w, h) = small.first()?.dimensions();
    if w < 50 || h < 50 {
        return None;
    }
    let views: Vec<View> = small
        .iter()
        .map(|g| {
            let gray = gaussian_blur_f32(g, 1.5);
            let edges = canny(&gray, 15.0, 45.0);
            let thick = dilate(&edges, Norm::LInf, 2);
            View { gray, edges, thick }
        })
        .collect();
    let sure = |q: &Quad, shape: f32| views.iter().map(|v| sure(v, q, shape)).fold(0.0, f32::max);
    let mut all: Vec<(f32, Quad, f32)> = views.iter().flat_map(outlines).collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut seen = all.into_iter().map(|(_, q, shape)| (q, sure(&q, shape)));
    let first = seen.next();
    let (q, sure) = first
        .into_iter()
        .chain(seen)
        .find(|f| f.1 >= LIKELY)
        .or_else(|| {
            let q = by_sides(&views)?;
            Some((q, sure(&q, 1.0))).filter(|f| f.1 >= LIKELY)
        })
        .or(first)?;
    // a little inside: a rim of table looks worse than a hair less paper
    let c = middle(&q);
    let q = q.map(|p| {
        let k = 1.0 - 6.0 / dist(p, c).max(25.0);
        (c.0 + (p.0 - c.0) * k, c.1 + (p.1 - c.1) * k)
    });
    let f = |v: f32, m: u32| (v / (m - 1) as f32).clamp(0.0, 1.0);
    Some(Found {
        corners: q.map(|p| (f(p.0, w), f(p.1, h))),
        sure,
    })
}

fn middle(q: &Quad) -> (f32, f32) {
    (
        q.iter().map(|p| p.0).sum::<f32>() / 4.0,
        q.iter().map(|p| p.1).sum::<f32>() / 4.0,
    )
}

/// Areas with four corners: how much each looks like a sheet, where it is, and how well it is filled.
fn outlines(view: &View) -> Vec<(f32, Quad, f32)> {
    let (gray, thick) = (&view.gray, &view.thick);
    let (w, h) = gray.dimensions();
    // a light sheet on a darker table is one bright region, even with a broken outline
    let bright = threshold(gray, otsu_level(gray), ThresholdType::Binary);

    let area_of = |h: &[Point<i32>]| contour_area(h);
    let all = (w * h) as f64;
    let mut shapes: Vec<Vec<Point<i32>>> = vec![];
    let mut cells: Vec<Vec<Point<i32>>> = vec![];
    for mask in [thick, &bright] {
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

    let mut found = vec![];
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
        let support = support(thick, &q);
        if support < 0.6 {
            continue;
        }
        found.push((area * support * support, q, shape));
    }
    found
}

/// A sheet that nearly fills the picture often has no closed outline: writing runs into the edge, or a
/// corner curls. Look for each of its sides by itself: a straight edge near the border with something
/// darker beyond it. A side that is not found is the border of the picture.
fn by_sides(views: &[View]) -> Option<Quad> {
    let (w, h) = views.first()?.gray.dimensions();
    let near: Vec<GrayImage> = views
        .iter()
        .map(|v| dilate(&v.edges, Norm::LInf, 1))
        .collect();
    let hit = |x: f32, y: f32| {
        let (x, y) = (x as u32, y as u32);
        x < w && y < h && near.iter().any(|e| e.get_pixel(x, y).0[0] > 0)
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
                let n = (0..60)
                    .filter(|s| {
                        let t = (*s as f32 + 0.5) / 60.0;
                        hit(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
                    })
                    .count();
                if n >= 33 {
                    all.push((n, a, b));
                }
            }
        }
        all.sort_by_key(|l| std::cmp::Reverse(l.0));
        all.into_iter()
            .take(60)
            .find(|(_, a, b)| views.iter().any(|v| step(&v.gray, *a, *b) >= 10))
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
    plausible(&q).then_some(q)
}

/// How much brighter the ground is on the inner side of a line that goes clockwise around a sheet, as the
/// middle of many places. The brightest nearby is the ground: writing next to the edge does not count.
fn step(gray: &GrayImage, a: (f32, f32), b: (f32, f32)) -> i32 {
    let (w, h) = (gray.width() as f32, gray.height() as f32);
    let len = dist(a, b).max(1.0);
    let into = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
    let mut all: Vec<i32> = (0..50)
        .filter_map(|s| {
            let t = 0.05 + 0.9 * s as f32 / 49.0;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let ground = |from: i32, to: i32| {
                (from..to)
                    .step_by(2)
                    .filter_map(|d| {
                        let (x, y) = (x + into.0 * d as f32, y + into.1 * d as f32);
                        (x >= 0.0 && y >= 0.0 && x < w && y < h)
                            .then(|| gray.get_pixel(x as u32, y as u32).0[0] as i32)
                    })
                    .max()
            };
            Some(ground(5, 17)? - ground(-17, -4)?)
        })
        .collect();
    if all.len() < 25 {
        return 0;
    }
    all.sort_unstable();
    all[all.len() / 2]
}

/// How sure it is that this is a sheet: from corner to corner each side lies on an edge, or it is lighter
/// inside than outside, which also shows pale paper on pale wood; and the shape is filled. Sides that are
/// the border of the picture say nothing; at least two have to be inside of it.
fn sure(view: &View, q: &Quad, shape: f32) -> f32 {
    const N: usize = 40;
    let gray = &view.gray;
    let (w, h) = (gray.width() as f32, gray.height() as f32);
    let c = middle(q);
    let at = |x: f32, y: f32| {
        (x >= 0.0 && y >= 0.0 && x < w && y < h)
            .then(|| gray.get_pixel(x as u32, y as u32).0[0] as i32)
    };
    let (mut lighter, mut n) = (0, 0);
    let sides: [Option<f32>; 4] = std::array::from_fn(|i| {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let border = |p: (f32, f32)| match i {
            0 => p.1 <= 4.0,
            1 => p.0 >= w - 5.0,
            2 => p.1 >= h - 5.0,
            _ => p.0 <= 4.0,
        };
        if border(a) && border(b) {
            return None;
        }
        let len = dist(a, b).max(1.0);
        // away from the middle of the sheet
        let mut out = ((b.1 - a.1) / len, (a.0 - b.0) / len);
        if (a.0 - c.0) * out.0 + (a.1 - c.1) * out.1 < 0.0 {
            out = (-out.0, -out.1);
        }
        let mut good = 0;
        for s in 0..N {
            // the very corners are often bent or round
            let t = 0.02 + 0.96 * s as f32 / (N - 1) as f32;
            let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            // the lightest nearby is the ground: a line or writing beside the edge does not count
            let ground = |from: i32, to: i32| {
                (from..=to)
                    .step_by(3)
                    .filter_map(|d| at(x + out.0 * d as f32, y + out.1 * d as f32))
                    .max()
            };
            let step = match (ground(-10, -4), ground(5, 14)) {
                (Some(inside), Some(outside)) => {
                    n += 1;
                    inside > outside + 6
                }
                _ => false,
            };
            lighter += step as usize;
            good += (step || on_edge(&view.thick, x as i32, y as i32)) as usize;
        }
        Some(good as f32 / N as f32)
    });
    let free: Vec<f32> = sides.iter().flatten().copied().collect();
    // from edge to edge at the top and the bottom only: a letterhead and its footer
    let banded = sides[1].is_none() && sides[3].is_none();
    if free.len() < 2 || banded {
        return 0.0;
    }
    let weakest = free.iter().copied().fold(1.0, f32::min);
    let mean = free.iter().sum::<f32>() / free.len() as f32;
    let filled = 1.0 - (1.0 - shape).abs();
    // a frame or a table printed on a page has edges, too, but the same paper on both sides
    let paper = lighter as f32 / n.max(1) as f32;
    ((mean + weakest) / 2.0 * filled * (0.7 + 0.3 * paper)).clamp(0.0, 1.0)
}

/// Whether there is an edge at this place or right beside it.
fn on_edge(edges: &GrayImage, x: i32, y: i32) -> bool {
    (-1..=1).any(|dx| {
        (-1..=1).any(|dy| {
            let (x, y) = (x + dx, y + dy);
            x >= 0
                && y >= 0
                && x < edges.width() as i32
                && y < edges.height() as i32
                && edges.get_pixel(x as u32, y as u32).0[0] > 0
        })
    })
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
            // half: the border says nothing about the sheet, but does not speak against it
            hit += if on_edge(edges, x, y) {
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
fn flatten(img: &RgbImage, c: &Corners) -> RgbImage {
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

/// How bright the paper is at each place: text removed by taking the brightest nearby, then smoothed.
fn paper(channel: &GrayImage) -> GrayImage {
    let (w, h) = channel.dimensions();
    let m = w.max(h).max(1);
    let f = |v: u32| (v * 160 / m).clamp(1, v.max(1));
    let small = imageops::resize(channel, f(w), f(h), FilterType::Triangle);
    let light = grayscale_dilate(&small, &Mask::square(4));
    let smooth = gaussian_blur_f32(&light, 4.0);
    imageops::resize(&smooth, w, h, FilterType::Triangle)
}

/// Divide by the paper's brightness and stretch: `black` and darker becomes black, `white` and lighter white.
fn even_out(channel: &GrayImage, black: f32, white: f32) -> GrayImage {
    let bg = paper(channel);
    let mut out = channel.clone();
    for (o, b) in out.iter_mut().zip(bg.iter()) {
        // very dark areas are content (a photo, a black bar), not paper in shadow
        let r = *o as f32 / (*b).max(50) as f32;
        *o = (((r - black) / (white - black)).clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    out
}

fn develop(img: RgbImage, look: Look) -> DynamicImage {
    match look {
        Look::Photo => DynamicImage::ImageRgb8(img),
        Look::Gray => DynamicImage::ImageLuma8(even_out(&imageops::grayscale(&img), 0.08, 0.92)),
        Look::BlackWhite => {
            DynamicImage::ImageLuma8(even_out(&imageops::grayscale(&img), 0.5, 0.8))
        }
        Look::Color => {
            // each channel by itself also removes the tint of the lamp
            let ch: Vec<GrayImage> = (0..3)
                .map(|i| {
                    let c = GrayImage::from_fn(img.width(), img.height(), |x, y| {
                        Luma([img.get_pixel(x, y).0[i]])
                    });
                    even_out(&c, 0.08, 0.92)
                })
                .collect();
            DynamicImage::ImageRgb8(RgbImage::from_fn(img.width(), img.height(), |x, y| {
                Rgb([
                    ch[0].get_pixel(x, y).0[0],
                    ch[1].get_pixel(x, y).0[0],
                    ch[2].get_pixel(x, y).0[0],
                ])
            }))
        }
    }
}

/// The page as it will be saved, its longest side at most `side`.
pub fn render(page: &Page, side: u32) -> Result<DynamicImage> {
    let photo = fit(load(&page.photo)?, side.saturating_mul(3) / 2);
    let flat = if page.smooth && page.look != Look::Photo {
        creases::smooth(&photo, &page.corners)
    } else if page.corners == WHOLE {
        photo
    } else {
        flatten(&photo, &page.corners)
    };
    let out = develop(fit(flat, side), page.look);
    Ok(match page.turns % 4 {
        1 => out.rotate90(),
        2 => out.rotate180(),
        3 => out.rotate270(),
        _ => out,
    })
}

/// What belongs to a photo: photo.jpg -> photo.jpg.corners
pub(crate) fn beside(photo: &Path, what: &str) -> PathBuf {
    let mut p = photo.as_os_str().to_owned();
    p.push(".");
    p.push(what);
    p.into()
}

// ---- the scan being made; kept on disk so that Android may end the app at any time ----

impl Store {
    pub(crate) fn scan_dir(&self) -> PathBuf {
        self.dir.join("scan")
    }

    pub fn scan_pages(&self) -> Result<Vec<Page>> {
        let dir = self.scan_dir();
        self.db
            .prepare(
                "SELECT id, photo, corners, turns, look, smooth FROM scan_pages ORDER BY pos, id",
            )?
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get(3)?,
                    r.get::<_, String>(4)?,
                    r.get(5)?,
                ))
            })?
            .map(|r| {
                let (id, photo, corners, turns, look, smooth) = r?;
                Ok(Page {
                    id,
                    photo: dir.join(photo),
                    corners: serde_json::from_str(&corners)?,
                    turns,
                    look: Look::from_name(&look),
                    smooth,
                })
            })
            .collect()
    }

    /// Add a photo as the last page, or as the picture of the page `replace`. `seen`: where the scanner
    /// saw the sheet just before.
    pub fn add_scan_photo(
        &mut self,
        photo: &Path,
        replace: Option<i64>,
        seen: Option<Corners>,
    ) -> Result<i64> {
        let img = fit(load(photo)?, self.scan_quality().0.max(MAX_SIDE));
        // the photo is sharper, so it knows better; unless it takes something else for the sheet
        let corners = match (detect(&img), seen) {
            (Some(c), Some(s)) if far(&c, &s) > 0.08 => s,
            (c, s) => c.or(s).unwrap_or(WHOLE),
        };
        let name = format!("{}.jpg", util::unique());
        let data = jpeg(&DynamicImage::ImageRgb8(img), 90)?;
        util::store_file(&mut data.as_slice(), &self.scan_dir().join(&name))?;
        let corners = serde_json::to_string(&corners)?;
        let old = match replace {
            Some(id) => self.scan_pages()?.into_iter().find(|p| p.id == id),
            None => None,
        };
        if let Some(old) = old {
            self.db.execute(
                "UPDATE scan_pages SET photo = ?, corners = ?, turns = 0 WHERE id = ?",
                params![name, corners, old.id],
            )?;
            let _ = std::fs::remove_file(old.photo);
            return Ok(old.id);
        }
        let look = self.get("scan_look").unwrap_or_else(|| "color".into());
        self.db.execute(
            "INSERT INTO scan_pages (pos, photo, corners, look, smooth) VALUES ((SELECT coalesce(max(pos), 0) + 1 FROM scan_pages), ?, ?, ?, ?)",
            params![name, corners, look, self.flag("scan_smooth", false)],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// Name a file for the camera to write into, and remember it: Android may end the app meanwhile.
    /// The scanner writes further pages beside it, see `captured`.
    pub fn start_capture(&self, replace: Option<i64>) -> Result<PathBuf> {
        self.drop_capture()?;
        std::fs::create_dir_all(self.scan_dir())?;
        let name = format!("capture-{}.jpg", util::unique());
        self.set("capture", &name)?;
        match replace {
            Some(id) => self.set("capture_for", &id.to_string())?,
            None => self.unset("capture_for")?,
        }
        Ok(self.scan_dir().join(name))
    }

    /// How large pages are saved, and how well.
    fn scan_quality(&self) -> (u32, u8) {
        match self.get("scan_quality").as_deref() {
            Some("small") => (1800, 70),
            Some("fine") => (4500, 92),
            _ => (MAX_SIDE, 85),
        }
    }

    /// Read the QR code the camera was opened for. `None` if there is no photo.
    pub fn finish_receipt(&self) -> Result<Option<String>> {
        let Some(name) = self.get("capture") else {
            return Ok(None);
        };
        let path = self.scan_dir().join(name);
        let res = if path.metadata().is_ok_and(|m| m.len() > 0) {
            crate::desk::read_code(&path).map(Some)
        } else {
            Ok(None)
        };
        self.drop_capture()?;
        res
    }

    /// Take over the next photo the camera wrote. `None` if there is none (any more), e.g. because the
    /// user went back. Call it until then: each photo takes a moment, and its page can be shown.
    pub fn finish_capture(&mut self) -> Result<Option<i64>> {
        let photos = self.captured();
        let Some(path) = photos.first() else {
            self.drop_capture()?;
            return Ok(None);
        };
        let replace = self.get("capture_for").and_then(|v| v.parse().ok());
        let seen = std::fs::read(beside(path, "corners"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Corners>(&b).ok())
            .filter(usable);
        let res = self.add_scan_photo(path, replace, seen);
        // also one that cannot be read, or it would be tried for ever
        let gone = std::fs::remove_file(path);
        let _ = std::fs::remove_file(beside(path, "corners"));
        if photos.len() == 1 || gone.is_err() {
            self.drop_capture()?;
        }
        res.map(Some)
    }

    /// The photos written for the present capture, in their order: capture-x.jpg, capture-x.2.jpg, …
    fn captured(&self) -> Vec<PathBuf> {
        let Some(name) = self.get("capture") else {
            return vec![];
        };
        let first = self.scan_dir().join(name);
        let stem = first.with_extension("");
        let mut l: Vec<(u32, PathBuf)> = self
            .capture_files()
            .into_iter()
            .filter(|p| p.metadata().is_ok_and(|m| m.len() > 0))
            .filter_map(|p| {
                if p == first {
                    return Some((1, p));
                }
                let n = p.file_name()?.to_str()?;
                let n = n.strip_prefix(stem.file_name()?.to_str()?)?;
                let n = n.strip_prefix('.')?.strip_suffix(".jpg")?.parse().ok()?;
                Some((n, p))
            })
            .collect();
        l.sort();
        l.into_iter().map(|p| p.1).collect()
    }

    /// All there is of the present capture, also what was not written completely.
    fn capture_files(&self) -> Vec<PathBuf> {
        let stem = self.get("capture").map(|n| n.replace(".jpg", "."));
        let (Some(stem), Ok(dir)) = (stem, std::fs::read_dir(self.scan_dir())) else {
            return vec![];
        };
        dir.flatten()
            .filter(|f| f.file_name().to_string_lossy().starts_with(&stem))
            .map(|f| f.path())
            .collect()
    }

    pub fn drop_capture(&self) -> Result<()> {
        for f in self.capture_files() {
            let _ = std::fs::remove_file(f);
        }
        self.unset("capture")?;
        self.unset("capture_receipt")
    }

    pub fn set_scan_page(&self, p: &Page) -> Result<()> {
        self.db.execute(
            "UPDATE scan_pages SET corners = ?, turns = ?, look = ?, smooth = ? WHERE id = ?",
            params![
                serde_json::to_string(&p.corners)?,
                p.turns % 4,
                p.look.name(),
                p.smooth,
                p.id
            ],
        )?;
        // the next page probably wants the same
        self.set("scan_look", p.look.name())?;
        self.set("scan_smooth", if p.smooth { "1" } else { "0" })
    }

    /// Move a page one place forward (`-1`) or back (`1`).
    pub fn move_scan_page(&mut self, id: i64, by: i64) -> Result<()> {
        let mut ids: Vec<i64> = self.scan_pages()?.iter().map(|p| p.id).collect();
        let Some(at) = ids.iter().position(|i| *i == id) else {
            return Ok(());
        };
        let to = (at as i64 + by).clamp(0, ids.len() as i64 - 1) as usize;
        let moved = ids.remove(at);
        ids.insert(to, moved);
        let tx = self.tx()?;
        for (n, i) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE scan_pages SET pos = ? WHERE id = ?",
                params![n as i64, i],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_scan_page(&self, id: i64) -> Result<()> {
        let page = self.scan_pages()?.into_iter().find(|p| p.id == id);
        self.db
            .execute("DELETE FROM scan_pages WHERE id = ?", [id])?;
        if let Some(p) = page {
            let _ = std::fs::remove_file(p.photo);
        }
        Ok(())
    }

    /// Make one PDF of all pages, put it into the upload queue, and empty the scan.
    pub fn save_scan(&mut self, title: &str, about: &About) -> Result<i64> {
        let pages = self.scan_pages()?;
        if pages.is_empty() {
            bail!("the scan has no pages");
        }
        let tmp = self
            .scan_dir()
            .join(format!("capture-{}.pdf", util::unique()));
        let made = (|| -> Result<i64> {
            // page by page to disk: a phone cannot hold many pictures at once
            let (side, quality) = self.scan_quality();
            let mut pdf = PdfWriter::new(std::fs::File::create(&tmp)?)?;
            pdf.quality = quality;
            for p in &pages {
                pdf.page(&render(p, side)?)?;
            }
            pdf.finish()?;
            let title = title.trim();
            let name = util::safe_name(
                &format!("{}.pdf", if title.is_empty() { "Scan" } else { title }),
                "Scan.pdf",
            );
            self.enqueue_about(
                &mut std::fs::File::open(&tmp)?,
                &name,
                "application/pdf",
                Some(title),
                about,
            )
        })();
        let _ = std::fs::remove_file(&tmp);
        let id = made?;
        for p in pages {
            self.remove_scan_page(p.id)?;
        }
        Ok(id)
    }
}

/// A PDF with one JPEG per page, each fitted to A4 (upright or on its side), like the web UI makes.
pub struct PdfWriter<W: Write> {
    out: W,
    at: u64,
    offsets: Vec<u64>,
    pages: usize,
    /// Of the JPEGs, up to 100.
    pub quality: u8,
}

impl<W: Write> PdfWriter<W> {
    pub fn new(out: W) -> Result<Self> {
        let mut w = PdfWriter {
            out,
            at: 0,
            // 1 catalog and 2 page tree are written last, when the number of pages is known
            offsets: vec![0, 0],
            pages: 0,
            quality: 85,
        };
        w.put(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(w)
    }
    fn put(&mut self, b: &[u8]) -> Result<()> {
        self.out.write_all(b)?;
        self.at += b.len() as u64;
        Ok(())
    }
    fn obj(&mut self, n: usize, body: &[&[u8]]) -> Result<()> {
        if self.offsets.len() < n {
            self.offsets.resize(n, 0);
        }
        self.offsets[n - 1] = self.at;
        self.put(format!("{n} 0 obj\n").as_bytes())?;
        for b in body {
            self.put(b)?;
        }
        self.put(b"\nendobj\n")
    }

    pub fn page(&mut self, img: &DynamicImage) -> Result<()> {
        let (w, h) = (img.width(), img.height());
        let space = if img.color().has_color() {
            "DeviceRGB"
        } else {
            "DeviceGray"
        };
        let data = jpeg(img, self.quality)?;
        let (bw, bh) = if w > h {
            (841.89, 595.28)
        } else {
            (595.28, 841.89)
        };
        let s = f64::min(bw / w as f64, bh / h as f64);
        let (pw, ph) = (w as f64 * s, h as f64 * s);
        let n = 3 + self.pages * 3;
        let content = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im0 Do Q");
        self.obj(n, &[format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Contents {} 0 R /Resources << /XObject << /Im0 {} 0 R >> >> >>",
            n + 1, n + 2
        ).as_bytes()])?;
        self.obj(
            n + 1,
            &[format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .as_bytes()],
        )?;
        self.obj(n + 2, &[
            format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /{space} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n", data.len()).as_bytes(),
            &data,
            b"\nendstream",
        ])?;
        self.pages += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<W> {
        let kids: Vec<String> = (0..self.pages)
            .map(|i| format!("{} 0 R", 3 + i * 3))
            .collect();
        self.obj(1, &[b"<< /Type /Catalog /Pages 2 0 R >>"])?;
        self.obj(
            2,
            &[format!(
                "<< /Type /Pages /Count {} /Kids [{}] >>",
                self.pages,
                kids.join(" ")
            )
            .as_bytes()],
        )?;
        let (xref, size) = (self.at, self.offsets.len() + 1);
        let mut t = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for o in &self.offsets {
            t += &format!("{o:010} 00000 n \n");
        }
        t += &format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        self.put(t.as_bytes())?;
        self.out.flush()?;
        Ok(self.out)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::store::tests::TempDir;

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

    #[test]
    fn finds_a_tilted_sheet() {
        for (table, shadow) in [(90, false), (40, false), (150, false), (70, true)] {
            let c = detect(&photo(TILTED, table, shadow))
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
        let c = detect(&photo(r, 60, false)).unwrap();
        assert!(far(&c, &r) < 0.025 || far(&c, &order(r)) < 0.025, "{c:?}");
        let edge: Corners = [(0.0, 0.0), (0.9, 0.0), (0.9, 0.95), (0.0, 0.95)];
        let c = detect(&photo(edge, 60, false)).unwrap();
        assert!(far(&c, &edge) < 0.03, "{c:?}");
    }

    #[test]
    fn finds_a_sheet_that_nearly_fills_the_photo_with_writing_up_to_its_edges() {
        let at: Corners = [(0.05, 0.04), (0.95, 0.06), (0.96, 0.96), (0.03, 0.95)];
        let mut img = photo(at, 120, false);
        let (w, h) = img.dimensions();
        // strokes that run over the left and the right edge break the outline into pieces
        for y in (120..1500).step_by(46) {
            for x in (20..w - 20).filter(|x| *x < 190 || *x > w - 190) {
                for d in 0..5 {
                    let y = y + d + (x / 6) % 9;
                    if y < h && (x / 23) % 3 != 0 {
                        img.put_pixel(x, y, Rgb([55, 55, 70]));
                    }
                }
            }
        }
        let c = detect(&img).unwrap();
        assert!(far(&c, &at) < 0.035, "{c:?}");
    }

    #[test]
    fn a_page_that_fills_the_photo_is_not_cut_to_what_is_printed_on_it() {
        let page = |f: &dyn Fn(u32, u32) -> Option<[u8; 3]>| {
            RgbImage::from_fn(1200, 1600, |x, y| {
                let text = y % 44 > 30 && (150..1050).contains(&x) && (x / 11) % 5 != 0;
                let text = text && (100..1500).contains(&y);
                Rgb(match f(x, y) {
                    _ if text => [50, 50, 50],
                    Some(c) => c,
                    None => [250, 250, 250],
                })
            })
        };
        let within = |x: u32, y: u32, d: u32| {
            (110 + d..1090 - d).contains(&x) && (90 + d..1510 - d).contains(&y)
        };
        let frame = page(&|x, y| (within(x, y, 0) && !within(x, y, 5)).then_some([30; 3]));
        assert_eq!(detect(&frame), None);
        let table = page(&|x, y| {
            let line = (x - 110.min(x)) % 196 < 4 || (y - 90.min(y)) % 142 < 4;
            (within(x, y, 0) && line).then_some([60; 3])
        });
        assert_eq!(detect(&table), None);
        // a tinted box between two paragraphs, and a letterhead from edge to edge
        let tinted = page(&|x, y| {
            let b = (120..1080).contains(&x) && (500..1000).contains(&y);
            b.then_some([221, 228, 238])
        });
        assert_eq!(detect(&tinted), None);
        let head = page(&|_, y| (y < 260).then_some([8, 70, 130]));
        assert_eq!(detect(&head), None);
    }

    #[test]
    fn tells_white_paper_from_light_wood_by_its_colour() {
        let mut img = photo(TILTED, 200, false);
        // as bright as the paper in the shade, but yellow
        for p in img.pixels_mut() {
            if p.0[0] < 215 && p.0[0] > 180 {
                p.0 = [236, 226, 170];
            }
        }
        let c = detect(&img).unwrap();
        assert!(far(&c, &TILTED) < 0.025, "{c:?}");
    }

    #[test]
    fn finds_nothing_where_there_is_no_sheet() {
        let plain = RgbImage::from_fn(800, 600, |x, y| Rgb([(100 + (x + y) % 5) as u8; 3]));
        assert_eq!(detect(&plain), None);
        // light from one side, no edges
        let gradient = RgbImage::from_fn(800, 600, |x, _| Rgb([(60 + x / 5) as u8; 3]));
        assert_eq!(detect(&gradient), None);
        assert_eq!(detect(&RgbImage::new(10, 10)), None);
    }

    fn page(dir: &TempDir, look: Look) -> Page {
        let p = dir.0.join("photo.jpg");
        std::fs::write(&p, jpeg(&photo(TILTED, 70, true).into(), 90).unwrap()).unwrap();
        Page {
            id: 1,
            corners: detect(&load(&p).unwrap()).unwrap(),
            photo: p,
            turns: 0,
            look,
            smooth: false,
        }
    }

    #[test]
    fn evens_out_shadows() {
        let d = TempDir::new();
        let looks = [Look::BlackWhite, Look::Gray, Look::Color];
        for (look, smooth) in looks.into_iter().flat_map(|l| [(l, false), (l, true)]) {
            let page = Page {
                smooth,
                ..page(&d, look)
            };
            let img = render(&page, 1200).unwrap().into_luma8();
            let (w, h) = img.dimensions();
            assert!((h as f32 / w as f32 - 1.36).abs() < 0.15, "{w}x{h}");
            // paper is white and text dark in both halves
            for (from, to) in [(0.08, 0.45), (0.55, 0.92)] {
                let mut v: Vec<u8> = vec![];
                for y in (h / 5)..(h * 4 / 5) {
                    for x in (w as f32 * from) as u32..(w as f32 * to) as u32 {
                        v.push(img.get_pixel(x, y).0[0]);
                    }
                }
                v.sort();
                let (dark, light) = (v[v.len() / 20], v[v.len() * 7 / 10]);
                assert!(
                    light > 240 && dark < 90,
                    "{look:?} {from}: dark {dark} light {light}"
                );
            }
        }
    }

    #[test]
    fn turns_clockwise() {
        let d = TempDir::new();
        let mut p = page(&d, Look::BlackWhite);
        let up = render(&p, 600).unwrap();
        p.turns = 1;
        let right = render(&p, 600).unwrap();
        assert_eq!((right.width(), right.height()), (up.height(), up.width()));
        // the block from the top left is now at the top right
        let dark = |i: &DynamicImage, x: f32, y: f32| {
            let g = i.to_luma8();
            g.get_pixel(
                (x * g.width() as f32) as u32,
                (y * g.height() as f32) as u32,
            )
            .0[0]
                < 128
        };
        assert!(dark(&up, 0.16, 0.053) && !dark(&up, 0.84, 0.053));
        assert!(dark(&right, 0.947, 0.16) && !dark(&right, 0.947, 0.84));
    }

    #[test]
    fn a_scan_survives_the_app_being_closed_and_becomes_one_pdf() {
        let d = TempDir::new();
        let img = jpeg(&photo(TILTED, 70, false).into(), 90).unwrap();
        {
            let mut s = Store::open(&d.0).unwrap();
            // the user went back without a photo
            s.start_capture(None).unwrap();
            assert_eq!(s.finish_capture().unwrap(), None);
            for _ in 0..2 {
                std::fs::write(s.start_capture(None).unwrap(), &img).unwrap();
                s.finish_capture().unwrap().unwrap();
            }
            std::fs::write(s.start_capture(None).unwrap(), &img).unwrap();
            // ended here, while the camera was open
        }
        let mut s = Store::open(&d.0).unwrap();
        s.sweep().unwrap();
        let third = s.finish_capture().unwrap().unwrap();
        let pages = s.scan_pages().unwrap();
        assert_eq!(pages.len(), 3);
        assert!(pages.iter().all(|p| p.corners != WHOLE));
        // the next page probably wants to be smoothed as well
        s.set_scan_page(&Page {
            smooth: true,
            ..pages[2].clone()
        })
        .unwrap();
        let smooth =
            |s: &Store| -> Vec<bool> { s.scan_pages().unwrap().iter().map(|p| p.smooth).collect() };
        assert_eq!(smooth(&s), [false, false, true]);
        std::fs::write(s.start_capture(None).unwrap(), &img).unwrap();
        let fourth = s.finish_capture().unwrap().unwrap();
        assert_eq!(smooth(&s), [false, false, true, true]);
        s.remove_scan_page(fourth).unwrap();
        s.move_scan_page(third, -5).unwrap();
        assert_eq!(s.scan_pages().unwrap()[0].id, third);
        // replacing keeps the place
        std::fs::write(s.start_capture(Some(third)).unwrap(), &img).unwrap();
        assert_eq!(s.finish_capture().unwrap(), Some(third));
        assert_eq!(s.scan_pages().unwrap()[0].id, third);
        s.remove_scan_page(third).unwrap();
        let id = s
            .save_scan(
                "Miete 12/2026",
                &About {
                    tags: vec![4],
                    ..Default::default()
                },
            )
            .unwrap();
        let u = s.upload(id).unwrap().unwrap();
        assert_eq!(
            (u.name.as_str(), u.title.as_deref()),
            ("Miete 12-2026.pdf", Some("Miete 12/2026"))
        );
        assert!(s.scan_pages().unwrap().is_empty());
        assert_eq!(std::fs::read_dir(d.0.join("scan")).unwrap().count(), 0);
        let view = crate::render::Viewer::open(&u.path, &u.mime).unwrap();
        assert_eq!(view.pages(), 2);
        assert!(s.save_scan("x", &About::default()).is_err());
    }

    #[test]
    fn several_pages_from_the_scanner_come_in_their_order() {
        let d = TempDir::new();
        let s = Store::open(&d.0).unwrap();
        let first = s.start_capture(None).unwrap();
        let stem = first
            .to_str()
            .unwrap()
            .strip_suffix(".jpg")
            .unwrap()
            .to_string();
        let img = jpeg(&photo(TILTED, 70, false).into(), 90).unwrap();
        std::fs::write(&first, &img).unwrap();
        std::fs::write(format!("{stem}.jpg.corners"), "[[0,0],[1,0],[1,1],[0,1]]").unwrap();
        // nothing can be found in the second one, but the scanner had seen something
        let bare = jpeg(&RgbImage::from_pixel(800, 600, Rgb([90; 3])).into(), 90).unwrap();
        let seen = [[0.2, 0.1], [0.8, 0.1], [0.8, 0.9], [0.2, 0.9]];
        std::fs::write(format!("{stem}.2.jpg"), &bare).unwrap();
        std::fs::write(
            format!("{stem}.2.jpg.corners"),
            serde_json::to_vec(&seen).unwrap(),
        )
        .unwrap();
        std::fs::write(format!("{stem}.3.jpg"), b"not a picture").unwrap();
        std::fs::write(format!("{stem}.10.jpg"), &bare).unwrap();
        // the app ended while this one was being written
        std::fs::write(format!("{stem}.11.jpg.part"), &img[..500]).unwrap();
        drop(s);
        let mut s = Store::open(&d.0).unwrap();
        s.sweep().unwrap();
        let ids = [
            s.finish_capture().unwrap().unwrap(),
            s.finish_capture().unwrap().unwrap(),
        ];
        assert!(s.finish_capture().is_err(), "said, and then done with");
        let last = s.finish_capture().unwrap().unwrap();
        assert_eq!(s.finish_capture().unwrap(), None);
        let pages = s.scan_pages().unwrap();
        assert_eq!(
            pages.iter().map(|p| p.id).collect::<Vec<_>>(),
            [ids[0], ids[1], last]
        );
        // where they differ too much, what was held still in front of the camera counts
        assert_eq!(pages[0].corners, WHOLE);
        assert_eq!(pages[1].corners[0], (0.2, 0.1));
        assert_eq!(pages[2].corners, WHOLE);
        assert_eq!(std::fs::read_dir(d.0.join("scan")).unwrap().count(), 3);
        assert!(s.get("capture").is_none());
    }

    #[test]
    fn camera_orientation_is_applied() {
        let d = TempDir::new();
        let img = RgbImage::from_fn(200, 100, |x, _| Rgb([if x < 100 { 0 } else { 255 }; 3]));
        let j = jpeg(&img.into(), 95).unwrap();
        // EXIF with orientation 6: turn a quarter clockwise to see it upright
        let exif = b"\xFF\xE1\x00\x22Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let p = d.0.join("o.jpg");
        std::fs::write(&p, [&j[..2], exif, &j[2..]].concat()).unwrap();
        let i = load(&p).unwrap();
        assert_eq!(i.dimensions(), (100, 200));
        assert!(i.get_pixel(50, 20).0[0] < 50 && i.get_pixel(50, 180).0[0] > 200);
    }
}
