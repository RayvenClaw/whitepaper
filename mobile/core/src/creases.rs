//! Taking the creases out of a sheet that was folded or crumpled: its bent edges and lines of writing become
//! straight, and the light and shadow of its folds go. What comes out is still a photo, but one of a flat sheet;
//! how it is to look is decided afterwards.
//!
//! No letter is made up: places are moved, and made brighter or darker, nothing else.
//!
//! The server uses this file, too (src/main.rs), so that a page becomes the same wherever it is cleaned up.
use image::{Rgb, RgbImage, imageops};
use imageproc::geometric_transformations::Projection;

/// Corners of the sheet as fractions of the photo: top left, top right, bottom right, bottom left.
type Corners = [(f32, f32); 4];
const WHOLE: Corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];

/// Longest side of the picture in which everything is looked for: a pen's strokes are 2 to 5 wide there.
const LONG: u32 = 1800;

/// The sheet between the corners, as if it had never been folded.
pub fn smooth(photo: &RgbImage, corners: &Corners) -> RgbImage {
    even(straighten(photo, corners))
}

type Rgbf = [f32; 3];

fn luma(p: Rgbf) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

// ---- small pictures ---------------------------------------------------------------------------------------

/// A value for each place.
#[derive(Clone)]
struct Plane<T> {
    v: Vec<T>,
    w: usize,
    h: usize,
}

impl<T: Copy + Default> Plane<T> {
    fn new(w: usize, h: usize) -> Self {
        Plane {
            v: vec![T::default(); w * h],
            w,
            h,
        }
    }
    fn turned(&self) -> Self {
        let mut out = Self::new(self.h, self.w);
        // in blocks: a column is far apart in memory
        for by in (0..self.h).step_by(32) {
            for bx in (0..self.w).step_by(32) {
                for y in by..(by + 32).min(self.h) {
                    for x in bx..(bx + 32).min(self.w) {
                        out.v[x * self.h + y] = self.v[y * self.w + x];
                    }
                }
            }
        }
        out
    }
    /// `f` over all rows up to `r` away from each.
    fn along_columns(&self, r: usize, f: impl Fn(T, T) -> T) -> Self {
        let mut out = self.clone();
        for y in 0..self.h {
            let to = &mut out.v[y * self.w..(y + 1) * self.w];
            for o in y.saturating_sub(r)..(y + r + 1).min(self.h) {
                let from = &self.v[o * self.w..(o + 1) * self.w];
                for (t, v) in to.iter_mut().zip(from) {
                    *t = f(*t, *v);
                }
            }
        }
        out
    }
    fn around(&self, r: usize, f: impl Fn(T, T) -> T + Copy) -> Self {
        self.along_columns(r, f)
            .turned()
            .along_columns(r, f)
            .turned()
    }
}

impl Plane<u8> {
    /// Fills what is dark and narrower than `2 * r + 1`; the edges of everything else stay where they are.
    fn close(&self, r: usize) -> Self {
        self.around(r, u8::max).around(r, u8::min)
    }
}

impl Plane<f32> {
    /// The value at a place between the points.
    fn between(&self, p: (f32, f32)) -> f32 {
        let x = p.0.clamp(0.0, (self.w - 1) as f32);
        let y = p.1.clamp(0.0, (self.h - 1) as f32);
        let (l, t) = (x as usize, y as usize);
        let (r, b) = ((l + 1).min(self.w - 1), (t + 1).min(self.h - 1));
        let (fx, fy) = (x - l as f32, y - t as f32);
        let row = |y: usize| {
            let (a, b) = (self.v[y * self.w + l], self.v[y * self.w + r]);
            a + (b - a) * fx
        };
        row(t) + (row(b) - row(t)) * fy
    }
    /// A little softer.
    fn soft(&self) -> Self {
        // each place counts twice, the ones beside it once
        let mut out = self.around(1, |a, b| a + b);
        let of = |i: usize, n: usize| if i == 0 || i + 1 == n { 3.0 } else { 4.0 };
        for (i, v) in out.v.iter_mut().enumerate() {
            *v /= of(i % self.w, self.w) * of(i / self.w, self.h);
        }
        out
    }
    /// The mean of a square, twice: nearly a bell.
    fn blur(&self, r: usize) -> Self {
        let rows = |p: &Self| {
            let mut out = p.clone();
            for y in 0..p.h {
                let (from, to) = (&p.v[y * p.w..(y + 1) * p.w], y * p.w);
                let mut sum: f64 = from[..r.min(p.w)].iter().map(|v| *v as f64).sum();
                let mut n = r.min(p.w);
                for x in 0..p.w {
                    if x + r < p.w {
                        sum += from[x + r] as f64;
                        n += 1;
                    }
                    if x > r {
                        sum -= from[x - r - 1] as f64;
                        n -= 1;
                    }
                    out.v[to + x] = (sum / n as f64) as f32;
                }
            }
            out
        };
        let once = |p: &Self| rows(&rows(p).turned()).turned();
        once(&once(self))
    }
}

fn percentile(v: &mut [f32], share: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let n = ((v.len() - 1) as f32 * share) as usize;
    *v.select_nth_unstable_by(n, f32::total_cmp).1
}

fn shrink(img: &RgbImage, side: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let m = w.max(h);
    if m <= side {
        return img.clone();
    }
    let f = |v: u32| ((v as u64 * side as u64 / m as u64) as u32).max(1);
    imageops::thumbnail(img, f(w), f(h))
}

// ---- the light --------------------------------------------------------------------------------------------

/// Areas of one brightness and colour, their edges given to the nearest of them.
struct Areas {
    of: Plane<u32>,
    n: usize,
    /// Not the edges.
    flat: Vec<bool>,
}

const NONE: u32 = u32::MAX;

impl Areas {
    fn of(c: &Plane<Rgbf>) -> Areas {
        let (w, h) = (c.w, c.h);
        // blurred edges have small steps, so also look a little farther
        let steady = |i: usize, x: usize, n: usize, step: usize| {
            [(1, 0.03, 0.6), (4, 0.05, 1.0)]
                .iter()
                .all(|&(d, share, least): &(usize, f32, f32)| {
                    let (l, r) = (d / 2, d - d / 2);
                    if x < l || x + r >= n {
                        return true;
                    }
                    let (a, b) = (c.v[i - l * step], c.v[i + r * step]);
                    (0..3).all(|k| (a[k] - b[k]).abs() < share * a[k].min(b[k]) + least)
                })
        };
        let flat: Vec<bool> = (0..w * h)
            .map(|i| steady(i, i % w, w, 1) && steady(i, i / w, h, w))
            .collect();
        let mut of = Plane {
            v: vec![NONE; w * h],
            w,
            h,
        };
        let mut n = 0u32;
        let mut todo: Vec<u32> = vec![];
        for from in 0..w * h {
            if !flat[from] || of.v[from] != NONE {
                continue;
            }
            of.v[from] = n;
            todo.clear();
            todo.push(from as u32);
            let mut at = 0;
            while let Some(&i) = todo.get(at) {
                at += 1;
                each_side(i as usize, w, h, |j| {
                    if flat[j] && of.v[j] == NONE {
                        of.v[j] = n;
                        todo.push(j as u32);
                    }
                });
            }
            // too small to say anything
            if todo.len() < 12 {
                for i in &todo {
                    of.v[*i as usize] = NONE;
                }
                // not looked at again: a later place would find the same
                continue;
            }
            n += 1;
        }
        // the rest from the nearest
        let mut todo: Vec<u32> = (0..w * h)
            .filter(|i| of.v[*i] != NONE)
            .map(|i| i as u32)
            .collect();
        let mut at = 0;
        while let Some(&i) = todo.get(at) {
            at += 1;
            let l = of.v[i as usize];
            each_side(i as usize, w, h, |j| {
                if of.v[j] == NONE {
                    of.v[j] = l;
                    todo.push(j as u32);
                }
            });
        }
        Areas {
            of,
            n: n as usize,
            flat,
        }
    }
}

fn each_side(i: usize, w: usize, h: usize, mut f: impl FnMut(usize)) {
    let (x, y) = (i % w, i / w);
    if x > 0 {
        f(i - 1);
    }
    if x + 1 < w {
        f(i + 1);
    }
    if y > 0 {
        f(i - w);
    }
    if y + 1 < h {
        f(i + w);
    }
}

/// The same picture as if the light fell on a flat sheet.
fn even(img: RgbImage) -> RgbImage {
    let small = shrink(&img, LONG);
    let (w, h) = (small.width() as usize, small.height() as usize);
    if w < 64 || h < 64 {
        return img;
    }
    let k = w.max(h) as f32 / LONG as f32;
    let r = |v: f32| ((v * k).round() as usize).max(1);
    let channel: [Plane<u8>; 3] = std::array::from_fn(|c| Plane {
        v: small.as_raw().iter().skip(c).step_by(3).copied().collect(),
        w,
        h,
    });
    // The paper without its writing. Between letters no paper is to be seen, only between lines, so where
    // something is written the window is wide; elsewhere a narrow one follows the folds closely.
    let fine: [Plane<u8>; 3] = std::array::from_fn(|c| channel[c].close(r(4.0)));
    let wide: [Plane<u8>; 3] = std::array::from_fn(|c| fine[c].close(r(10.0)));
    let bright = |p: &[Plane<u8>; 3]| Plane::<f32> {
        v: (0..w * h)
            .map(|i| luma(std::array::from_fn(|c| p[c].v[i].max(1) as f32)))
            .collect(),
        w,
        h,
    };
    let (now, narrow, broad) = (bright(&channel), bright(&fine), bright(&wide));
    // Print stands out of its ground, to the dark side; if to the light side, there is no paper to be seen.
    let ground = now.blur(r(8.0));
    let stands_out = |(n, g): (&f32, &f32)| ((n - g) as f64).powi(3);
    if now.v.iter().zip(&ground.v).map(stands_out).sum::<f64>() > 0.0 {
        return img;
    }
    let stroke: Vec<bool> = (0..w * h)
        .map(|i| narrow.v[i] - now.v[i] > 0.1 * broad.v[i])
        .collect();
    let written = Plane {
        v: stroke.iter().map(|s| *s as u8).collect(),
        w,
        h,
    }
    .around(r(9.0), u8::max);
    // The valley of a fold is broader than a stroke and paler than the ink of this page.
    let darkest = now.around(r(3.0), f32::min);
    let mut inks: Vec<f32> = (0..w * h)
        .step_by(5)
        .filter(|i| stroke[*i])
        .map(|i| darkest.v[i] / broad.v[i])
        .collect();
    let pale = (percentile(&mut inks, 0.5) + 0.15).clamp(0.55, 0.9);
    let mut valley: Vec<bool> = (0..w * h)
        .map(|i| narrow.v[i] < 0.95 * broad.v[i] && darkest.v[i] > pale * broad.v[i])
        .collect();
    // and longer than a letter that is out of focus
    for (part, size) in parts(&valley, w, h) {
        if size.w().max(size.h()) < r(45.0) as i32 {
            for i in part {
                valley[i as usize] = false;
            }
        }
    }
    let thin: [Plane<u8>; 3] = std::array::from_fn(|c| Plane {
        v: (0..w * h)
            .map(|i| match written.v[i] > 0 && !valley[i] {
                true => wide[c].v[i],
                false => fine[c].v[i],
            })
            .collect(),
        w,
        h,
    });
    let thick: [Plane<u8>; 3] = std::array::from_fn(|c| wide[c].close(r(18.0)));
    let join = |p: &[Plane<u8>; 3]| Plane::<Rgbf> {
        v: (0..w * h)
            .map(|i| std::array::from_fn(|c| p[c].v[i].max(1) as f32))
            .collect(),
        w,
        h,
    };
    let smooth = |p: Plane<Rgbf>| -> Plane<Rgbf> {
        let one: [Plane<f32>; 3] = std::array::from_fn(|c| {
            Plane {
                v: p.v.iter().map(|v| v[c]).collect(),
                w,
                h,
            }
            .soft()
        });
        Plane {
            v: (0..w * h)
                .map(|i| std::array::from_fn(|c| one[c].v[i]))
                .collect(),
            w,
            h,
        }
    };
    let (thin, thick) = (smooth(join(&thin)), join(&thick));
    let areas = Areas::of(&thin);
    if areas.n == 0 {
        return img;
    }
    let raw = join(&channel);
    let paper = which_are_paper(&areas, &thin, &raw, k);

    // what is printed says nothing about the light
    let mut known: Vec<bool> = (0..w * h)
        .map(|i| paper[areas.of.v[i] as usize] && luma(thin.v[i]) > 0.72 * luma(thick.v[i]))
        .collect();
    // nor does its rim
    let near = Plane {
        v: known.iter().map(|k| *k as u8).collect(),
        w,
        h,
    }
    .around(r(2.0), u8::min);
    for (k, n) in known.iter_mut().zip(&near.v) {
        *k = *n > 0;
    }
    if known.iter().filter(|k| **k).count() * 4 < w * h {
        return img;
    }
    let light = fill(&thin, &known);

    // the colour most of the paper has
    let typical: Rgbf = std::array::from_fn(|c| {
        let mut v: Vec<f32> = (0..w * h)
            .step_by(7)
            .filter(|i| known[*i])
            .map(|i| light.v[i][c])
            .collect();
        percentile(&mut v, 0.6)
    });
    relit(img, &light, typical)
}

/// Which areas are paper, lit in whatever way, and which are printed.
///
/// `k` is the size of the picture as a share of `LONG`.
fn which_are_paper(areas: &Areas, thin: &Plane<Rgbf>, raw: &Plane<Rgbf>, k: f32) -> Vec<bool> {
    let (w, h, n) = (thin.w, thin.h, areas.n);
    let off = ((3.0 * k).round() as usize).max(1);
    // a square of about 8 mm on A4
    let least = 2500.0 * k * k;
    let mut size = vec![0f32; n];
    let mut written = vec![0f32; n];
    let mut rough = vec![0f32; n];
    let mut light = vec![0f32; n];
    for i in 0..w * h {
        let a = areas.of.v[i] as usize;
        size[a] += 1.0;
        let l = luma(thin.v[i]);
        light[a] += l;
        if areas.flat[i] {
            // white writing on black has edges here: what is dark there is the ground, not the writing
            written[a] += (luma(raw.v[i]) < 0.72 * l) as u8 as f32;
        } else {
            rough[a] += 1.0;
        }
    }
    for a in 0..n {
        written[a] /= (size[a] - rough[a]).max(1.0);
        rough[a] /= size[a];
        light[a] /= size[a];
    }
    // what lies on both sides of the edges between two areas, a little away from the edge
    let mut edges: std::collections::HashMap<(u32, u32), Vec<(f32, f32)>> = Default::default();
    let mut rim = vec![0f32; n];
    let mut look = |i: usize, j: usize, before: Option<usize>, after: Option<usize>| {
        let (a, b) = (areas.of.v[i], areas.of.v[j]);
        if a == b {
            return;
        }
        rim[a as usize] += 1.0;
        rim[b as usize] += 1.0;
        let (Some(p), Some(q)) = (before, after) else {
            return;
        };
        let (p, q) = (thin.v[p], thin.v[q]);
        let (lp, lq) = (luma(p), luma(q));
        let tint = (0..3)
            .map(|c| (p[c] / lp / (q[c] / lq)).ln().abs())
            .fold(0.0, f32::max);
        let step = (lq / lp).ln();
        if a < b {
            edges.entry((a, b)).or_default().push((step, tint));
        } else {
            edges.entry((b, a)).or_default().push((-step, tint));
        }
    };
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if x + 1 < w {
                look(
                    i,
                    i + 1,
                    (x >= off).then(|| i - off),
                    (x + 1 + off < w).then(|| i + 1 + off),
                );
            }
            if y + 1 < h {
                look(
                    i,
                    i + w,
                    (y >= off).then(|| i - off * w),
                    (y + 1 + off < h).then(|| i + w * (1 + off)),
                );
            }
        }
    }
    let mut beside: Vec<Vec<(u32, bool)>> = vec![vec![]; n];
    for (a, b) in edges.keys() {
        beside[*a as usize].push((*b, true));
        beside[*b as usize].push((*a, false));
    }
    // the largest area, rather a bright one, is paper for sure
    let first = (0..n)
        .max_by(|a, b| (size[*a] * light[*a]).total_cmp(&(size[*b] * light[*b])))
        .unwrap_or(0);
    // Pictures are full of edges, paper has them only along its folds. In a small photo everything is nearer to an
    // edge, writing too.
    let calm = (0.22 / k.max(0.3)).min(0.45);
    let edgy = Plane {
        v: areas.flat.iter().map(|f| !f as u8 as f32).collect(),
        w,
        h,
    }
    .blur(((12.0 * k) as usize).max(3));
    let mut busy = vec![0f32; n];
    // how much of the left, upper, right and lower edge of the page belongs to each
    let mut border = vec![[0f32; 4]; n];
    for i in 0..w * h {
        let of = &mut border[areas.of.v[i] as usize];
        of[0] += (i % w == 0) as u8 as f32;
        of[1] += (i < w) as u8 as f32;
        of[2] += (i % w == w - 1) as u8 as f32;
        of[3] += (i >= w * (h - 1)) as u8 as f32;
        busy[areas.of.v[i] as usize] += edgy.v[i];
    }
    let mut paper = vec![false; n];
    paper[first] = true;
    // how much darker than paper that is known for sure
    let mut depth = vec![0f32; n];
    loop {
        let mut more = false;
        for a in 0..n {
            if paper[a] || size[a] < least || busy[a] > calm * size[a] {
                continue;
            }
            // from the paper next to it into this area
            let mut all: Vec<(f32, f32)> = vec![];
            let (mut most, mut from) = (0, 0.0);
            for (b, a_first) in &beside[a] {
                if !paper[*b as usize] {
                    continue;
                }
                let key = if *a_first {
                    (a as u32, *b)
                } else {
                    (*b, a as u32)
                };
                let turn = if *a_first { -1.0 } else { 1.0 };
                if edges[&key].len() > most {
                    (most, from) = (edges[&key].len(), depth[*b as usize]);
                }
                all.extend(edges[&key].iter().map(|(s, t)| (s * turn, *t)));
            }
            if all.len() < 10 {
                continue;
            }
            let mut step: Vec<f32> = all.iter().map(|s| s.0).collect();
            let mut tint: Vec<f32> = all.iter().map(|s| s.1).collect();
            let mid = percentile(&mut step, 0.5);
            let spread = percentile(&mut step, 0.85) - percentile(&mut step, 0.15);
            let tint = percentile(&mut tint, 0.5);
            let dark = (-mid).max(0.0);
            let text = (0.02..0.45).contains(&written[a]) && dark < 1.6 && tint < 0.05 + 0.3 * dark;
            // The same step all around: somebody printed it. Unless it leads from edge to edge without another
            // colour: that is a sheet folded in three. Or it is large, has writing on it and reaches several edges.
            let even = dark > 0.06 && spread < 0.35 * dark;
            let [l, t, r, b] = border[a];
            let (tall, wide) = (0.06 * h as f32, 0.06 * w as f32);
            let across = l.min(r) > tall || t.min(b) > wide;
            let edges = [l > tall, t > wide, r > tall, b > wide];
            let panel = text
                && size[a] > 0.12 * (w * h) as f32
                && edges.iter().filter(|e| **e).count() >= 2;
            let closed = all.len() as f32 > 0.5 * (rim[a] + l + t + r + b);
            if even && !panel && (closed && !across || tint > 0.045) {
                continue;
            }
            let shade = from + dark < 0.6 && tint < 0.05 + 0.1 * dark;
            if spread < 0.45 && (text || shade) {
                paper[a] = true;
                depth[a] = if text { 0.0 } else { from + dark };
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    paper
}

/// Where nothing is known, from ever farther away: from the same picture at half the size, and so on.
fn fill(from: &Plane<Rgbf>, known: &[bool]) -> Plane<Rgbf> {
    let start = Plane {
        v: from
            .v
            .iter()
            .zip(known)
            .map(|(p, k)| if *k { (*p, 1.0) } else { ([0.0; 3], 0.0) })
            .collect(),
        w: from.w,
        h: from.h,
    };
    fn filled(p: &Plane<(Rgbf, f32)>) -> Plane<Rgbf> {
        let (w, h) = (p.w, p.h);
        let mut out = Plane {
            v: p.v.iter().map(|p| p.0).collect(),
            w,
            h,
        };
        if w.max(h) < 2 || p.v.iter().all(|p| p.1 > 0.99) {
            return out;
        }
        let mut half = Plane::<(Rgbf, f32)>::new(w.div_ceil(2), h.div_ceil(2));
        for (i, (c, n)) in half.v.iter_mut().enumerate() {
            let (x, y) = (i % half.w * 2, i / half.w * 2);
            let mut of = 0.0;
            for j in [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)] {
                if j.0 < w && j.1 < h {
                    let (d, m) = p.v[j.1 * w + j.0];
                    *n += m;
                    of += 1.0;
                    for k in 0..3 {
                        c[k] += d[k] * m;
                    }
                }
            }
            *c = c.map(|v| v / n.max(1e-6));
            *n /= of;
        }
        let half = filled(&half);
        for (i, o) in out.v.iter_mut().enumerate() {
            let share = (p.v[i].1 * 2.0).min(1.0);
            if share < 1.0 {
                let at = |v: usize, n: usize| {
                    let v = (v as f32 / 2.0 - 0.25).clamp(0.0, (n - 1) as f32);
                    (v as usize, (v as usize + 1).min(n - 1), v.fract())
                };
                let ((l, r, fx), (t, b, fy)) = (at(i % w, half.w), at(i / w, half.h));
                let c = |x: usize, y: usize| half.v[y * half.w + x];
                let (lt, rt, lb, rb) = (c(l, t), c(r, t), c(l, b), c(r, b));
                for k in 0..3 {
                    let u = lt[k] + (rt[k] - lt[k]) * fx;
                    let d = lb[k] + (rb[k] - lb[k]) * fx;
                    o[k] = o[k] * share + (u + (d - u) * fy) * (1.0 - share);
                }
            }
        }
        out
    }
    filled(&start)
}

/// Every place as bright as if the paper there had the colour `to`.
fn relit(mut img: RgbImage, light: &Plane<Rgbf>, to: Rgbf) -> RgbImage {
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
    let (xs, ys) = (along(img.width(), light.w), along(img.height(), light.h));
    // the darkest and the brightest light close to each place
    let close = |f: fn(f32, f32) -> f32| {
        light.around(2, move |a, b| std::array::from_fn(|c| f(a[c], b[c])))
    };
    let (least, most) = (close(f32::min), close(f32::max));
    let px: &mut [u8] = &mut img;
    let mut i = 0;
    for (t, b, fy) in ys {
        let near = if fy < 0.5 { t } else { b } * light.w;
        let (t, b) = (&light.v[t * light.w..], &light.v[b * light.w..]);
        for &(l, r, fx) in &xs {
            let near = near + if fx < 0.5 { l } else { r };
            let (least, most) = (least.v[near], most.v[near]);
            let p: Rgbf = std::array::from_fn(|c| px[i + c] as f32);
            // The edge of a facet is sharper in the photo than in the map of the light. What is there neither
            // darker nor brighter than the paper on both sides is paper.
            let edge =
                luma(most) > 1.05 * luma(least) && (luma(least)..=luma(most)).contains(&luma(p));
            for c in 0..3 {
                let mix = |v: &[Rgbf]| v[l][c] + (v[r][c] - v[l][c]) * fx;
                let (u, d) = (mix(t), mix(b));
                let light = match edge {
                    true => p[c].clamp(least[c], most[c]),
                    false => u + (d - u) * fy,
                };
                px[i + c] = (p[c] * to[c] / light.max(1.0)).min(255.0) as u8;
            }
            i += 3;
        }
    }
    img
}

// ---- the shape --------------------------------------------------------------------------------------------

type Point = (f32, f32);

/// So much beyond the straight sides of a cut the edge of the paper is looked for, as a share of its longest side.
const BEYOND: f32 = 0.045;

fn dist(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// From a rectangle to where it is in the photo.
struct Sheet {
    to_photo: Projection,
    /// The size of the sheet in pixels of the photo.
    size: (f32, f32),
}

impl Sheet {
    fn new(img: &RgbImage, c: &Corners) -> Option<Sheet> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        let q = c.map(|p| (p.0 * (w - 1.0), p.1 * (h - 1.0)));
        // from the middle of the first pixel to that of the last
        let ow = (dist(q[0], q[1]).max(dist(q[3], q[2])).round() + 1.0).max(8.0);
        let oh = (dist(q[0], q[3]).max(dist(q[1], q[2])).round() + 1.0).max(8.0);
        // never more pixels than there were
        let k = ((w * h).max(64.0) / (ow * oh)).sqrt().min(1.0);
        let (ow, oh) = ((ow * k).floor().max(8.0), (oh * k).floor().max(8.0));
        let from = [
            (0.0, 0.0),
            (ow - 1.0, 0.0),
            (ow - 1.0, oh - 1.0),
            (0.0, oh - 1.0),
        ];
        Some(Sheet {
            to_photo: Projection::from_control_points(from, q)?,
            size: (ow, oh),
        })
    }
}

/// The colour between the pixels; `None` outside.
fn between(img: &RgbImage, p: Point) -> Option<Rgbf> {
    let (w, h) = img.dimensions();
    if !(-0.5..=w as f32 - 0.5).contains(&p.0) || !(-0.5..=h as f32 - 0.5).contains(&p.1) {
        return None;
    }
    let (x, y) = (
        p.0.clamp(0.0, (w - 1) as f32),
        p.1.clamp(0.0, (h - 1) as f32),
    );
    let (l, t) = (x as u32, y as u32);
    let (r, b) = ((l + 1).min(w - 1), (t + 1).min(h - 1));
    let (fx, fy) = (x - l as f32, y - t as f32);
    let at = |x, y| img.get_pixel(x, y).0;
    let (a, c, d, e) = (at(l, t), at(r, t), at(l, b), at(r, b));
    Some(std::array::from_fn(|i| {
        let u = a[i] as f32 + (c[i] as f32 - a[i] as f32) * fx;
        let v = d[i] as f32 + (e[i] as f32 - d[i] as f32) * fx;
        u + (v - u) * fy
    }))
}

/// The sheet between the corners as if it lay flat: its bent edges and its lines of writing become straight.
fn straighten(photo: &RgbImage, corners: &Corners) -> RgbImage {
    let Some(sheet) = Sheet::new(photo, corners) else {
        return photo.clone();
    };
    let whole = *corners == WHOLE;
    let view = View::of(photo, &sheet, !whole);
    let bent = view.as_ref().and_then(Bent::of);
    let (k, rim) = view.as_ref().map_or((1.0, 0.0), |v| (v.k, v.rim));
    if whole && bent.as_ref().is_none_or(Bent::is_flat) {
        return photo.clone();
    }
    // where each place of the flat sheet is in the photo, on a grid; between its points it is nearly straight
    let (ow, oh) = (sheet.size.0 as usize, sheet.size.1 as usize);
    let (gw, gh) = (ow / EVERY + 2, oh / EVERY + 2);
    let grid: Vec<Point> = (0..gw * gh)
        .map(|i| {
            let to = ((i % gw * EVERY) as f32, (i / gw * EVERY) as f32);
            let from = bent.as_ref().map_or(to, |b| {
                let p = b.before((to.0 * k + rim, to.1 * k + rim));
                ((p.0 - rim) / k, (p.1 - rim) / k)
            });
            sheet.to_photo * from
        })
        .collect();
    let mut out = RgbImage::new(ow as u32, oh as u32);
    let px: &mut [u8] = &mut out;
    let part = |i: usize| (i % EVERY) as f32 / EVERY as f32;
    for y in 0..oh {
        let row = &grid[y / EVERY * gw..][..2 * gw];
        for x in 0..ow {
            let l = x / EVERY;
            let at = |x: usize| mix(row[x], row[x + gw], part(y));
            let c = sharp(photo, mix(at(l), at(l + 1), part(x)));
            px[(y * ow + x) * 3..][..3].copy_from_slice(&c);
        }
    }
    out
}

/// The place a share `f` of the way from one to another.
fn mix(a: Point, b: Point, f: f32) -> Point {
    (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
}

/// A small picture of the sheet between its corners, in which its bends are looked for.
struct View {
    img: RgbImage,
    /// What is not beyond the photo.
    seen: Vec<bool>,
    /// The size of the sheet in it, and how much there is of what lies around the sheet.
    size: (f32, f32),
    rim: f32,
    /// How large it is compared with the photo.
    k: f32,
}

impl View {
    fn of(photo: &RgbImage, sheet: &Sheet, cut: bool) -> Option<View> {
        let long = sheet.size.0.max(sheet.size.1);
        if sheet.size.0.min(sheet.size.1) < 64.0 {
            return None;
        }
        let k = (LONG as f32 / long).min(1.0);
        let size = (sheet.size.0 * k, sheet.size.1 * k);
        // the edges of the sheet are looked for only where somebody said that they are
        let rim = match cut {
            true => (BEYOND * size.0.max(size.1)).round(),
            false => 0.0,
        };
        // taken from a picture not much larger, or grain and thin lines would make patterns
        let near = (photo.width().max(photo.height()) as f32 * k * 1.2) as u32;
        let from = shrink(photo, near);
        let by = from.width() as f32 / photo.width() as f32;
        let (w, h) = (size.0 + 2.0 * rim, size.1 + 2.0 * rim);
        let mut seen = vec![true; w as usize * h as usize];
        let img = RgbImage::from_fn(w as u32, h as u32, |x, y| {
            let p = sheet.to_photo * ((x as f32 - rim) / k, (y as f32 - rim) / k);
            let c = between(&from, (p.0 * by, p.1 * by));
            seen[y as usize * w as usize + x as usize] = c.is_some();
            Rgb(c.unwrap_or_default().map(|v| v as u8))
        });
        Some(View {
            img,
            seen,
            size,
            rim,
            k,
        })
    }
}

/// The colour between the pixels, from 16 of them: writing stays sharper than from 4.
fn sharp(img: &RgbImage, p: Point) -> [u8; 3] {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let x = p.0.clamp(0.0, (w - 1) as f32);
    let y = p.1.clamp(0.0, (h - 1) as f32);
    let (l, t) = (x as i32, y as i32);
    let weights = |f: f32| {
        let (g, h) = (f * f, f * f * f);
        [
            -0.5 * f + g - 0.5 * h,
            1.0 - 2.5 * g + 1.5 * h,
            0.5 * f + 2.0 * g - 1.5 * h,
            -0.5 * g + 0.5 * h,
        ]
    };
    let (wx, wy) = (weights(x - l as f32), weights(y - t as f32));
    let raw = img.as_raw();
    let mut sum = [0f32; 3];
    for (j, wy) in wy.iter().enumerate() {
        let row = (t + j as i32 - 1).clamp(0, h - 1) * w;
        for (i, wx) in wx.iter().enumerate() {
            let at = ((row + (l + i as i32 - 1).clamp(0, w - 1)) * 3) as usize;
            for c in 0..3 {
                sum[c] += raw[at + c] as f32 * wx * wy;
            }
        }
    }
    sum.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8)
}

/// Pixels between the places of a grid.
const EVERY: usize = 8;

/// Where each place of the flat sheet is in the view of the bent one, on a grid.
struct Bent(Plane<Point>);

impl Bent {
    /// `None` if there is nothing to go by.
    fn of(view: &View) -> Option<Bent> {
        let (w, h) = (view.img.width() as usize, view.img.height() as usize);
        // clockwise from the top
        let edges: Vec<Vec<Point>> = (0..4)
            .map(|side| edge(view, side).unwrap_or_default())
            .collect();
        let gray = Plane::<f32> {
            v: (view.img.pixels())
                .map(|p| luma(p.0.map(|v| v.max(1) as f32)))
                .collect(),
            w,
            h,
        };
        let mut found = Straight::of(&gray);
        let mut bent = Bent::from(view, &edges, &found)?;
        // Where the sheet is steep, letters of one line are not seen as such. Now that it is nearly flat they are.
        let flat = Plane {
            v: (0..w * h)
                .map(|i| gray.between(bent.before(((i % w) as f32, (i / w) as f32))))
                .collect(),
            w,
            h,
        };
        found = Straight::of(&flat);
        for (p, _) in found.level.iter_mut().chain(&mut found.upright).flatten() {
            *p = bent.before(*p);
        }
        if let Some(b) = Bent::from(view, &edges, &found) {
            bent = b;
        }
        Some(bent)
    }

    /// The smoothest way to make straight what was. `None` if there is nothing to go by.
    fn from(view: &View, edges: &[Vec<Point>], found: &Straight) -> Option<Bent> {
        let (w, h) = (view.img.width() as usize, view.img.height() as usize);
        let (rim, size) = (view.rim, view.size);
        let lines = found.level.len() + found.upright.len();
        if lines == 0 && edges.iter().all(Vec::is_empty) {
            return None;
        }
        let (mut across, mut down) = (Solver::new(w, h), Solver::new(w, h));
        for (side, l) in edges.iter().enumerate() {
            for p in l {
                match side {
                    0 => down.pin(*p, rim - p.1, 3.0),
                    1 => across.pin(*p, rim + size.0 - p.0, 3.0),
                    2 => down.pin(*p, rim + size.1 - p.1, 3.0),
                    _ => across.pin(*p, rim - p.0, 3.0),
                }
            }
        }
        for l in &found.level {
            down.line(l, |p| p.1);
        }
        for l in &found.upright {
            across.line(l, |p| p.0);
        }
        // a page that lies askew is turned, not slanted
        if let Some(lean) = found.lean.filter(|_| rim == 0.0) {
            for i in 0..100 {
                let (x, y) = ((i % 10) as f32 / 9.0, (i / 10) as f32 / 9.0);
                let p = (x * w as f32, y * h as f32);
                match found.on_side {
                    true => down.pin(p, lean * (p.0 - 0.5 * w as f32), 1.0),
                    false => across.pin(p, lean * (p.1 - 0.5 * h as f32), 1.0),
                }
            }
        }
        // if the sheet came to lie on itself, it has to be stiffer
        [1.0, 8.0, 64.0, 512.0].iter().find_map(|stiff| {
            let bent = Bent::by(&across.solve(*stiff), &down.solve(*stiff), (w, h));
            bent.is_sound(view).then_some(bent)
        })
    }

    /// The way back from where each place is moved to.
    fn by(x: &Field, y: &Field, (w, h): (usize, usize)) -> Bent {
        let (w, h) = (w / EVERY + 2, h / EVERY + 2);
        let back = (0..w * h).map(|i| {
            let to = ((i % w * EVERY) as f32, (i / w * EVERY) as f32);
            let mut p = to;
            for _ in 0..12 {
                let q = (to.0 - x.at(p), to.1 - y.at(p));
                let off = dist(p, q);
                p = q;
                if off < 0.02 {
                    break;
                }
            }
            p
        });
        Bent(Plane {
            v: back.collect(),
            w,
            h,
        })
    }

    /// On the sheet, every place is beside the one it was beside, neither far apart nor on top of each other.
    fn is_sound(&self, view: &View) -> bool {
        let Plane { v, w, h } = &self.0;
        let fine = 0.4 * EVERY as f32..2.5 * EVERY as f32;
        let on = |i: usize, size: f32| {
            let at = (i * EVERY) as f32 - view.rim;
            at >= 0.0 && at + EVERY as f32 <= size
        };
        (0..w * h)
            .filter(|i| on(i % w, view.size.0) && on(i / w, view.size.1))
            .all(|i| fine.contains(&(v[i + 1].0 - v[i].0)) && fine.contains(&(v[i + w].1 - v[i].1)))
    }

    /// Nobody would see a difference: less than 0.2 mm on A4.
    fn is_flat(&self) -> bool {
        self.0.v.iter().enumerate().all(|(i, p)| {
            let to = ((i % self.0.w * EVERY) as f32, (i / self.0.w * EVERY) as f32);
            dist(*p, to) < 1.2
        })
    }

    /// Where a place of the flat sheet is in the bent one.
    fn before(&self, to: Point) -> Point {
        let Plane { v, w, h } = &self.0;
        let (x, y) = (to.0 / EVERY as f32, to.1 / EVERY as f32);
        let l = (x.max(0.0) as usize).min(w - 2);
        let t = (y.max(0.0) as usize).min(h - 2);
        let row = |y: usize| mix(v[y * w + l], v[y * w + l + 1], x - l as f32);
        mix(row(t), row(t + 1), y - t as f32)
    }
}

/// What was straight before the sheet was bent.
struct Straight {
    level: Vec<Line>,
    upright: Vec<Line>,
    /// The page lies on its side: its writing is upright.
    on_side: bool,
    /// How much the lines of writing lean, if there are enough of them.
    lean: Option<f32>,
}

impl Straight {
    fn of(gray: &Plane<f32>) -> Straight {
        let Some(ink) = ink(gray) else {
            return Straight {
                level: vec![],
                upright: vec![],
                on_side: false,
                lean: None,
            };
        };
        let aside = ink.turned();
        let (mut level, mut upright) = (rules(&ink), rules(&aside));
        let (l, u) = (lines(&ink), lines(&aside));
        let letters = |l: &[Line]| l.iter().map(Vec::len).sum::<usize>();
        let on_side = letters(&u) * 2 > letters(&l) * 3;
        let written = if on_side { u } else { l };
        let mut lean: Vec<f32> = written
            .iter()
            .map(|l| {
                let (a, b) = (l[0].0, l[l.len() - 1].0);
                (b.1 - a.1) / (b.0 - a.0).max(1.0)
            })
            .collect();
        let lean = (lean.len() >= 5).then(|| percentile(&mut lean, 0.5));
        match on_side {
            true => upright.extend(written),
            false => level.extend(written),
        }
        for (p, _) in upright.iter_mut().flatten() {
            *p = (p.1, p.0);
        }
        Straight {
            level,
            upright,
            on_side,
            lean,
        }
    }
}

/// The edge of the paper near one of its sides (0 top, 1 right, 2 bottom, 3 left), every few pixels.
fn edge(view: &View, side: usize) -> Option<Vec<Point>> {
    let View {
        img: small,
        seen,
        size,
        rim,
        ..
    } = view;
    let (size, rim) = (*size, *rim);
    if rim == 0.0 {
        return None;
    }
    let (w, h) = (small.width() as i32, small.height() as i32);
    let level = side.is_multiple_of(2);
    let len = if level { size.0 } else { size.1 };
    // `s` along the side, `d` into the sheet
    let place = |s: f32, d: f32| match side {
        0 => (rim + s, rim + d),
        1 => (rim + size.0 - d, rim + s),
        2 => (rim + s, rim + size.1 - d),
        _ => (rim + d, rim + s),
    };
    let at = |s: f32, d: f32| -> Option<Rgbf> {
        let p = place(s, d);
        let (x, y) = (p.0.round() as i32, p.1.round() as i32);
        (x >= 0 && y >= 0 && x < w && y < h && seen[(y * w + x) as usize])
            .then(|| small.get_pixel(x as u32, y as u32).0.map(f32::from))
    };
    let reach = rim as i32 - 6;
    let step = 4.0;
    let n = (len / step) as usize;
    let wide = (2 * reach + 1) as usize;
    // how much each place looks like the edge: paper on the inner side, something else on the outer
    let mut looks = vec![0f32; n * wide];
    let mut known = vec![false; n];
    let brightest = |s: f32, from: i32, to: i32| {
        (from..to)
            .filter_map(|d| at(s, d as f32))
            .max_by(|a, b| luma(*a).total_cmp(&luma(*b)))
    };
    for i in 0..n {
        let s = (i as f32 + 0.5) * step;
        let Some(paper) = brightest(s, reach, 3 * reach) else {
            continue;
        };
        for j in 0..wide {
            let d = j as i32 - reach;
            let mean = |from: i32, to: i32| {
                let l: Vec<Rgbf> = (from..to).filter_map(|o| at(s, (d + o) as f32)).collect();
                (l.len() as i32 == to - from).then(|| {
                    let n = l.len() as f32;
                    std::array::from_fn::<f32, 3, _>(|c| l.iter().map(|p| p[c]).sum::<f32>() / n)
                })
            };
            let (Some(inner), Some(outer)) = (mean(1, 5), mean(-5, -1)) else {
                continue;
            };
            known[i] = true;
            let off = |a: Rgbf, b: Rgbf| {
                (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max) / luma(paper).max(40.0)
            };
            let step = off(inner, outer);
            looks[i * wide + j] = if off(outer, paper) > off(inner, paper) {
                (step / 0.2).min(1.0)
            } else {
                0.0
            };
        }
    }
    if known.iter().filter(|k| **k).count() * 10 < n * 7 {
        return None;
    }
    // the best way along the side
    let turn = 0.12;
    let mut cost = vec![0f32; n * wide];
    let mut came = vec![0i32; n * wide];
    for i in 0..n {
        for j in 0..wide {
            // the corners are known
            let from_end = i.min(n - 1 - i) as f32 * step / len;
            let off = (j as f32 - reach as f32).abs() / len;
            let free = 0.012 + 0.35 * from_end;
            let far = if off > free { 1.0 } else { 0.1 * off / free };
            let own = 1.0 - looks[i * wide + j] + far;
            let (best, by) = if i == 0 {
                (0.0, 0)
            } else {
                (-3i32..=3)
                    .filter(|o| (0..wide as i32).contains(&(j as i32 + o)))
                    .map(|o| {
                        (
                            cost[(i - 1) * wide + (j as i32 + o) as usize] + turn * (o * o) as f32,
                            o,
                        )
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .unwrap_or((0.0, 0))
            };
            cost[i * wide + j] = best + own;
            came[i * wide + j] = by;
        }
    }
    let mut j =
        (0..wide).min_by(|a, b| cost[(n - 1) * wide + a].total_cmp(&cost[(n - 1) * wide + b]))?;
    let mut path = vec![0usize; n];
    for i in (0..n).rev() {
        path[i] = j;
        j = (j as i32 + came[i * wide + j]) as usize;
    }
    let sure = (0..n).map(|i| looks[i * wide + path[i]]).sum::<f32>() / n as f32;
    if sure < 0.55 {
        return None;
    }
    Some(
        (0..n)
            .filter(|i| looks[i * wide + path[*i]] > 0.3)
            // a hair inside, so that nothing of the table is left
            .map(|i| place((i as f32 + 0.5) * step, path[i] as f32 - reach as f32 + 3.0))
            .collect(),
    )
}

/// Points on the lower and on the upper edge of the letters of each line of writing, with their weights.
type Line = Vec<(Point, f32)>;

/// The box around something, such as a letter or a few that touch.
#[derive(Clone, Copy)]
struct Span {
    l: i32,
    t: i32,
    r: i32,
    b: i32,
}

impl Span {
    fn w(&self) -> i32 {
        self.r - self.l + 1
    }
    fn h(&self) -> i32 {
        self.b - self.t + 1
    }
    fn mid(&self) -> f32 {
        (self.t + self.b) as f32 / 2.0
    }
}

/// The places that touch each other, also at their corners, and the box around them.
fn parts(mask: &[bool], w: usize, h: usize) -> Vec<(Vec<u32>, Span)> {
    let mut open = mask.to_vec();
    let mut out = vec![];
    for from in 0..w * h {
        if !open[from] {
            continue;
        }
        open[from] = false;
        let mut part = vec![from as u32];
        let (l, t, r, b) = (w as i32, h as i32, 0, 0);
        let mut a = Span { l, t, r, b };
        let mut at = 0;
        while let Some(&i) = part.get(at) {
            at += 1;
            let (x, y) = (i as usize % w, i as usize / w);
            (a.l, a.t) = (a.l.min(x as i32), a.t.min(y as i32));
            (a.r, a.b) = (a.r.max(x as i32), a.b.max(y as i32));
            for y in y.saturating_sub(1)..(y + 2).min(h) {
                for x in x.saturating_sub(1)..(x + 2).min(w) {
                    let i = y * w + x;
                    if open[i] {
                        open[i] = false;
                        part.push(i as u32);
                    }
                }
            }
        }
        out.push((part, a));
    }
    out
}

/// Where there is ink, by comparing with the paper around it. Nothing if there is hardly any.
fn ink(gray: &Plane<f32>) -> Option<Plane<u8>> {
    let (w, h) = (gray.w, gray.h);
    let k = w.max(h) as f32 / LONG as f32;
    let wide = gray
        .around((10.0 * k).round() as usize, f32::max)
        .around((10.0 * k).round() as usize, f32::min);
    let share: Vec<f32> = gray.v.iter().zip(&wide.v).map(|(g, w)| g / w).collect();
    // half way between the paper and the ink of this page
    let mut dark: Vec<f32> = share
        .iter()
        .step_by(5)
        .copied()
        .filter(|s| *s < 0.8)
        .collect();
    if dark.len() < 100 {
        return None;
    }
    let level = ((1.0 + percentile(&mut dark, 0.4)) / 2.0).clamp(0.6, 0.85);
    let v = share.iter().map(|s| (*s < level) as u8).collect();
    Some(Plane { v, w, h })
}

/// Printed lines that lead across the page: points along their middle.
fn rules(ink: &Plane<u8>) -> Vec<Line> {
    let (w, h) = (ink.w, ink.h);
    let mut open: Vec<bool> = ink.v.iter().map(|v| *v > 0).collect();
    // letters are thicker than a line, or shorter
    let thin = |i: usize| {
        let (x, y) = (i % w, i / w);
        let up = (1..8)
            .take_while(|d| y >= *d && ink.v[(y - d) * w + x] > 0)
            .count();
        let down = (1..8)
            .take_while(|d| y + d < h && ink.v[(y + d) * w + x] > 0)
            .count();
        (up + down < 7).then(|| y as f32 + (down as f32 - up as f32) / 2.0)
    };
    let mut out = vec![];
    for from in 0..w {
        for y in 0..h {
            if !open[y * w + from] {
                continue;
            }
            // along the line as long as it goes on, over small gaps
            let (mut at, mut x, mut gap) = (y, from, 0);
            let mut line: Line = vec![];
            while x < w && gap < 6 {
                let found = [0i32, -1, 1, -2, 2]
                    .iter()
                    .map(|d| at as i32 + d)
                    .filter(|y| (0..h as i32).contains(y))
                    .map(|y| y as usize * w + x)
                    .find(|i| open[*i]);
                if let Some(m) = found.and_then(thin) {
                    at = m as usize;
                    for d in at.saturating_sub(4)..(at + 5).min(h) {
                        open[d * w + x] = false;
                    }
                    line.push(((x as f32, m), 0.5));
                    gap = 0;
                } else if line.is_empty() {
                    break;
                } else {
                    gap += 1;
                }
                x += 1;
            }
            if line.len() > 90 {
                out.push(line.into_iter().step_by(6).collect());
            }
        }
    }
    out
}

/// The lines of writing: rows of letters beside each other.
fn lines(ink: &Plane<u8>) -> Vec<Line> {
    let mask: Vec<bool> = ink.v.iter().map(|v| *v > 0).collect();
    let mut letters: Vec<Span> = parts(&mask, ink.w, ink.h)
        .into_iter()
        .filter(|(p, a)| p.len() >= 8 && (5..=90).contains(&a.h()) && a.w() <= 14 * a.h())
        .map(|(_, a)| a)
        .collect();
    if letters.len() < 20 {
        return vec![];
    }
    // the neighbour to the right of each letter, if they are each other's nearest
    letters.sort_by_key(|a| a.l);
    let far = |a: &Span, b: &Span| -> Option<f32> {
        let tall = a.h().max(b.h());
        let gap = b.l - a.r;
        let both = a.b.min(b.b) - a.t.max(b.t) + 1;
        (gap > -tall / 3
            && b.l > a.l
            && gap as f32 <= 2.2 * tall as f32
            && both * 10 >= a.h().min(b.h()) * 5
            && a.h().min(b.h()) * 3 >= tall)
            .then(|| gap.max(0) as f32 + 1.5 * (a.mid() - b.mid()).abs())
    };
    let n = letters.len();
    let mut next = vec![None; n];
    let mut before: Vec<Option<(usize, f32)>> = vec![None; n];
    for i in 0..n {
        let a = letters[i];
        let best = (i + 1..n)
            .take_while(|j| letters[*j].l <= a.r + 200)
            .filter_map(|j| far(&a, &letters[j]).map(|d| (j, d)))
            .min_by(|p, q| p.1.total_cmp(&q.1));
        if let Some((j, d)) = best
            && before[j].is_none_or(|(_, e)| d < e)
        {
            if let Some((o, _)) = before[j] {
                next[o] = None;
            }
            before[j] = Some((i, d));
            next[i] = Some(j);
        }
    }
    let mut out = vec![];
    for i in (0..n).filter(|i| before[*i].is_none()) {
        let mut l = vec![letters[i]];
        let mut at = i;
        while let Some(j) = next[at] {
            l.push(letters[j]);
            at = j;
        }
        let mut tall: Vec<f32> = l.iter().map(|a| a.h() as f32).collect();
        let tall = percentile(&mut tall, 0.4);
        let long = (l[l.len() - 1].r - l[0].l) as f32;
        if l.len() < 5 || long < 9.0 * tall {
            continue;
        }
        // small signs say nothing: stops, dashes, dots
        let of = |edge: &dyn Fn(&Span) -> i32| -> Vec<Point> {
            l.iter()
                .filter(|a| a.h() as f32 > 0.6 * tall)
                .map(|a| ((a.l + a.r) as f32 / 2.0, edge(a) as f32))
                .collect()
        };
        for points in [of(&|a| a.b), of(&|a| a.t)] {
            let line = steady(&points, tall);
            if line.len() >= 5 {
                out.push(line);
            }
        }
    }
    out
}

/// Most letters stand on the line; those that reach below it or do not reach it count little.
fn steady(points: &[Point], tall: f32) -> Line {
    let mut out = vec![];
    for (i, p) in points.iter().enumerate() {
        // a straight piece through those nearby: the one most of them lie on
        let near: Vec<Point> = points[i.saturating_sub(7)..(i + 8).min(points.len())]
            .iter()
            .copied()
            .filter(|q| (q.0 - p.0).abs() < 14.0 * tall)
            .collect();
        let mut best = (0.0, 0.0);
        for (a, q) in near.iter().enumerate() {
            for r in &near[a + 1..] {
                if r.0 - q.0 < 2.0 * tall {
                    continue;
                }
                let lean = (r.1 - q.1) / (r.0 - q.0);
                if lean.abs() > 0.4 {
                    continue;
                }
                let on = |s: &Point| q.1 + lean * (s.0 - q.0);
                let votes: f32 = near
                    .iter()
                    .map(|s| 1.0 / (1.0 + ((s.1 - on(s)) / (0.08 * tall).max(0.8)).powi(2)))
                    .sum();
                if votes > best.0 {
                    best = (votes, on(p));
                }
            }
        }
        if best.0 > 0.4 * near.len() as f32 {
            let off = (p.1 - best.1) / (0.12 * tall).max(1.0);
            let weight = 1.0 / (1.0 + off * off).powi(2);
            if weight > 0.1 {
                out.push((*p, weight));
            }
        }
    }
    out
}

/// A smooth sheet of numbers over the picture.
struct Field {
    v: Vec<f64>,
    w: usize,
    step: f32,
}

/// How much a line is held where it is, compared with how much it is made straight.
const HOLD: f64 = 0.003;

/// Pixels between the knots of a field.
const KNOT: f32 = 24.0;

/// The four knots around a place in one direction, and what each counts there.
fn knots(at: f32, step: f32, n: usize) -> (usize, [f64; 4]) {
    let g = (at / step + 1.0).clamp(1.0, (n - 3) as f32);
    let i = (g as usize).min(n - 3);
    let f = (g - i as f32) as f64;
    let e = 1.0 - f;
    (
        i - 1,
        [
            e * e * e / 6.0,
            (3.0 * f * f * f - 6.0 * f * f + 4.0) / 6.0,
            (3.0 * e * e * e - 6.0 * e * e + 4.0) / 6.0,
            f * f * f / 6.0,
        ],
    )
}

impl Field {
    fn at(&self, p: Point) -> f32 {
        let (x, wx) = knots(p.0, self.step, self.w);
        let (y, wy) = knots(p.1, self.step, self.v.len() / self.w);
        let mut sum = 0.0;
        for (j, b) in wy.iter().enumerate() {
            for (i, a) in wx.iter().enumerate() {
                sum += a * b * self.v[(y + j) * self.w + x + i];
            }
        }
        sum as f32
    }
}

/// Finds the smoothest field that puts marked places where they belong.
struct Solver {
    /// The size of the picture.
    w: f32,
    h: f32,
    /// A place, how far to move it, its weight, and the line it lies on: then only relative to that line.
    marks: Vec<(Point, f32, f32, Option<usize>)>,
    lines: usize,
}

impl Solver {
    fn new(w: usize, h: usize) -> Solver {
        Solver {
            w: w as f32,
            h: h as f32,
            marks: vec![],
            lines: 0,
        }
    }
    fn pin(&mut self, p: Point, by: f32, weight: f32) {
        self.marks.push((p, by, weight, None));
    }
    /// All of them come to the same `place`, whichever.
    fn line(&mut self, l: &Line, place: impl Fn(&Point) -> f32) {
        for (p, w) in l {
            self.marks.push((*p, -place(p), *w, Some(self.lines)));
        }
        self.lines += 1;
    }

    /// First roughly, as a bend of the whole sheet takes long to find on a fine grid.
    fn solve(&self, stiff: f64) -> Field {
        // where each line is now, on the whole, and how much there is of it
        let mut now = vec![(0.0, 0.0); self.lines];
        for (_, by, weight, line) in &self.marks {
            if let Some(l) = line {
                now[*l].0 -= (by * weight) as f64;
                now[*l].1 += *weight as f64;
            }
        }
        for (at, much) in &mut now {
            *at /= much.max(1e-9);
        }
        let mut lines: Vec<f64> = now.iter().map(|l| l.0).collect();
        let rough = self.on_grid(4.0 * KNOT, stiff, None, &now, &mut lines);
        self.on_grid(KNOT, stiff, Some(rough), &now, &mut lines)
    }

    fn on_grid(
        &self,
        step: f32,
        stiff: f64,
        from: Option<Field>,
        now: &[(f64, f64)],
        lines: &mut [f64],
    ) -> Field {
        let w = (self.w / step).ceil() as usize + 4;
        let h = (self.h / step).ceil() as usize + 4;
        let knots_n = w * h;
        let rows: Vec<Row> = self
            .marks
            .iter()
            .map(|(p, by, weight, line)| {
                let (x, wx) = knots(p.0, step, w);
                let (y, wy) = knots(p.1, step, h);
                let mut row = [(0, 0.0); 17];
                for j in 0..4 {
                    for i in 0..4 {
                        row[j * 4 + i] = ((y + j) * w + x + i, wx[i] * wy[j]);
                    }
                }
                if let Some(l) = line {
                    row[16] = (knots_n + l, -1.0);
                }
                (row, *by as f64, *weight as f64)
            })
            // A line stays about where it is. Without this all of them would be straightest on top of each other.
            .chain(now.iter().enumerate().map(|(l, (at, much))| {
                let mut row = [(0, 0.0); 17];
                row[16] = (knots_n + l, 1.0);
                (row, *at, HOLD * much)
            }))
            .collect();
        let mut v = vec![0f64; knots_n];
        if let Some(f) = from {
            for (i, v) in v.iter_mut().enumerate() {
                let at = |i: usize, most: f32| ((i as f32 - 1.0) * step).clamp(0.0, most);
                *v = f.at((at(i % w, self.w), at(i / w, self.h))) as f64;
            }
        }
        v.extend(lines.iter());
        // the same stiffness, whatever the grid
        let bend = 12.0 * stiff * (KNOT / step).powi(2) as f64;
        let mut weights: Vec<f64> = rows.iter().map(|r| r.2).collect();
        for round in 0..3 {
            descend((w, h), bend, &rows, &weights, &mut v);
            if round == 2 {
                break;
            }
            // what does not fit was no line
            let scale = [5.0, 2.0][round];
            for (r, weight) in rows[..self.marks.len()].iter().zip(&mut weights) {
                let off = r.0.iter().map(|(i, k)| v[*i] * k).sum::<f64>() - r.1;
                *weight = r.2 / (1.0 + (off / scale).powi(2)).powi(2);
            }
        }
        lines.copy_from_slice(&v[knots_n..]);
        v.truncate(knots_n);
        Field { v, w, step }
    }
}

/// Which knots a mark hangs on, where it is to go, and its weight.
type Row = ([(usize, f64); 17], f64, f64);

/// Conjugate gradients for: the marks, a field without bends, and a little against moving at all.
fn descend((w, h): (usize, usize), bend: f64, rows: &[Row], weights: &[f64], v: &mut [f64]) {
    const STAY: f64 = 1e-4;
    let bends = |v: &[f64], out: &mut [f64]| {
        let mut add = |at: [usize; 3], k: f64| {
            let b = (v[at[0]] - 2.0 * v[at[1]] + v[at[2]]) * k;
            out[at[0]] += b;
            out[at[1]] -= 2.0 * b;
            out[at[2]] += b;
        };
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if x >= 2 {
                    add([i - 2, i - 1, i], bend);
                }
                if y >= 2 {
                    add([i - 2 * w, i - w, i], bend);
                }
            }
        }
        for y in 1..h {
            for x in 1..w {
                let i = y * w + x;
                let b = (v[i] - v[i - 1] - v[i - w] + v[i - w - 1]) * 2.0 * bend;
                out[i] += b;
                out[i - 1] -= b;
                out[i - w] -= b;
                out[i - w - 1] += b;
            }
        }
        for i in 0..w * h {
            out[i] += STAY * v[i];
        }
    };
    let apply = |v: &[f64]| {
        let mut out = vec![0f64; v.len()];
        for (r, k) in rows.iter().zip(weights) {
            let s = r.0.iter().map(|(i, k)| v[*i] * k).sum::<f64>() * k;
            for (i, k) in &r.0 {
                out[*i] += s * k;
            }
        }
        bends(v, &mut out);
        out
    };
    let mut diag = vec![STAY + 20.0 * bend; v.len()];
    for d in &mut diag[w * h..] {
        *d = 1e-9;
    }
    let mut goal = vec![0f64; v.len()];
    for (r, k) in rows.iter().zip(weights) {
        for (i, a) in &r.0 {
            diag[*i] += a * a * k;
            goal[*i] += a * r.1 * k;
        }
    }
    let now = apply(v);
    let mut rest: Vec<f64> = goal.iter().zip(&now).map(|(g, n)| g - n).collect();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let ready = |r: &[f64]| r.iter().zip(&diag).map(|(r, d)| r / d).collect::<Vec<_>>();
    let mut z = ready(&rest);
    let mut way = z.clone();
    let mut size = dot(&rest, &z);
    // a hundredth of a pixel is enough
    let enough = dot(&goal, &ready(&goal)) * 1e-9;
    for _ in 0..200 {
        if size <= enough {
            break;
        }
        let a = apply(&way);
        let k = size / dot(&way, &a).max(1e-300);
        for i in 0..v.len() {
            v[i] += k * way[i];
            rest[i] -= k * a[i];
        }
        z = ready(&rest);
        let new = dot(&rest, &z);
        let k = new / size;
        size = new;
        for (w, z) in way.iter_mut().zip(&z) {
            *w = z + *w * k;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (800, 1130);
    const PAPER: [f32; 3] = [236.0, 233.0, 225.0];

    /// A sheet with lines of "letters", a dark and a pale printed box and a red one. Fractions, so that it can be bent.
    fn sheet(x: f32, y: f32) -> [f32; 3] {
        let (u, v) = (x.rem_euclid(14.0), y.rem_euclid(34.0));
        // some letters reach above the others, some below the line
        let n = (x / 14.0) as i32 * 7 + (y / 34.0) as i32 * 3;
        let (top, foot) = (
            if n % 5 == 0 { 10.0 } else { 16.0 },
            if n % 11 == 0 { 30.0 } else { 26.0 },
        );
        let letter = (70.0..730.0).contains(&x)
            && (204.0..950.0).contains(&y)
            && n % 6 != 0
            && (top..foot).contains(&v)
            && (u < 3.0 || u > 7.0 && u < 10.0 || v < top + 3.0 && u < 10.0);
        let within = |l: f32, t: f32, r: f32, b: f32| (l..r).contains(&x) && (t..b).contains(&y);
        match () {
            _ if letter => [45.0, 45.0, 50.0],
            _ if within(100.0, 60.0, 300.0, 140.0) => [60.0, 60.0, 65.0],
            _ if within(500.0, 60.0, 700.0, 140.0) => [180.0, 40.0, 45.0],
            _ if within(300.0, 990.0, 500.0, 1070.0) => PAPER.map(|v| v * 0.8),
            _ => PAPER,
        }
    }
    /// How far a place of the crumpled sheet is moved: bent as a whole, with a fold across and one down.
    fn bend(x: f32, y: f32) -> (f32, f32) {
        let fold = |v: f32, at: f32, wide: f32| (1.0 - (v - at).abs() / wide).max(0.0);
        (
            7.0 * (y / 190.0).sin(),
            16.0 * (x / 210.0).sin() + 12.0 * fold(x, 520.0, 160.0),
        )
    }
    /// The light on it: the facets between the folds, one of them in the light of another lamp.
    fn light(x: f32, y: f32) -> [f32; 3] {
        match (x + 0.2 * y < 560.0, y - 0.1 * x < 520.0) {
            (true, true) => [1.0; 3],
            (true, false) => [0.72; 3],
            (false, true) => [0.62, 0.58, 0.52],
            (false, false) => [0.85; 3],
        }
    }
    /// Photographed on a dark table with some grain.
    fn photo(bent: bool, lit: bool) -> RgbImage {
        let mut dice = 1u32;
        RgbImage::from_fn(SIZE.0 + 200, SIZE.1 + 200, |px, py| {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = ((dice >> 16) % 5) as f32 - 2.0;
            let mut sum = [0f32; 3];
            for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (x, y) = (px as f32 + dx - 100.0, py as f32 + dy - 100.0);
                let by = if bent { bend(x, y) } else { (0.0, 0.0) };
                let (x, y) = (x - by.0, y - by.1);
                let on = (0.0..SIZE.0 as f32).contains(&x) && (0.0..SIZE.1 as f32).contains(&y);
                let c = if on { sheet(x, y) } else { [70.0, 52.0, 40.0] };
                let l = if lit { light(x, y) } else { [1.0; 3] };
                for i in 0..3 {
                    sum[i] += c[i] * l[i] / 4.0;
                }
            }
            Rgb(sum.map(|v| (v + grain).clamp(0.0, 255.0) as u8))
        })
    }
    fn corners() -> Corners {
        let (w, h) = (SIZE.0 as f32 + 199.0, SIZE.1 as f32 + 199.0);
        [(0, 0), (1, 0), (1, 1), (0, 1)].map(|(x, y)| {
            let (x, y) = (x as f32 * SIZE.0 as f32, y as f32 * SIZE.1 as f32);
            let by = bend(x, y);
            ((x + by.0 + 100.0) / w, (y + by.1 + 100.0) / h)
        })
    }
    /// How far the lines of a page are from level, in pixels, and how many letters are in them.
    fn bent_by(img: &RgbImage) -> (f32, usize) {
        let gray = Plane::<f32> {
            v: img.pixels().map(|p| luma(p.0.map(f32::from))).collect(),
            w: img.width() as usize,
            h: img.height() as usize,
        };
        let lines = Straight::of(&gray).level;
        let mut off: Vec<f32> = lines
            .iter()
            .map(|l| {
                let all = l.iter().map(|m| m.1).sum::<f32>();
                let mid = l.iter().map(|m| m.0.1 * m.1).sum::<f32>() / all;
                (l.iter().map(|m| (m.0.1 - mid).powi(2) * m.1).sum::<f32>() / all).sqrt()
            })
            .collect();
        (
            percentile(&mut off, 0.9),
            lines.iter().map(Vec::len).sum::<usize>(),
        )
    }
    /// The mean of a square around a place, given as fractions of the page.
    fn look(img: &RgbImage, x: f32, y: f32) -> [f32; 3] {
        let (x, y) = (
            (x * img.width() as f32) as u32,
            (y * img.height() as f32) as u32,
        );
        let mut sum = [0f32; 3];
        for dy in 0..5 {
            for dx in 0..5 {
                let p = img.get_pixel(x + dx - 2, y + dy - 2).0;
                (0..3).for_each(|c| sum[c] += p[c] as f32 / 25.0);
            }
        }
        sum
    }

    #[test]
    fn a_crumpled_sheet_becomes_flat() {
        let img = photo(true, true);
        assert!(bent_by(&photo(true, false)).0 > 6.0);
        let flat = smooth(&img, &corners());
        let after = bent_by(&flat);
        assert!(after.0 < 1.5 && after.1 > 800, "{after:?}");
        // one brightness and colour, whatever the facet
        let first = look(&flat, 0.05, 0.4);
        for (x, y) in [
            (0.95, 0.4),
            (0.05, 0.9),
            (0.95, 0.9),
            (0.5, 0.155),
            (0.95, 0.03),
        ] {
            let p = look(&flat, x, y);
            assert!(
                (0..3).all(|c| (p[c] - first[c]).abs() < 9.0),
                "{x} {y}: {p:?} {first:?}"
            );
        }
        // nothing of the table is left, and the page has kept its proportions
        for i in 1..20 {
            let at = i as f32 / 20.0;
            for (x, y) in [(at, 0.006), (at, 0.994), (0.006, at), (0.994, at)] {
                assert!(luma(look(&flat, x, y)) > 150.0, "{x} {y}");
            }
        }
        let (w, h) = (flat.width() as f32, flat.height() as f32);
        assert!((w / h - 800.0 / 1130.0).abs() < 0.03, "{w} {h}");
        // what is printed is where it was
        assert!(luma(look(&flat, 0.25, 0.088)) < 0.45 * luma(first));
        assert!(luma(look(&flat, 0.18, 0.088)) < 0.45 * luma(first));
    }

    /// A photo is finer than the map of the light on it.
    #[test]
    fn no_line_is_left_where_a_fold_was() {
        let k = 2.5;
        let page = RgbImage::from_fn(2000, 2825, |x, y| {
            let (x, y) = (x as f32 / k, y as f32 / k);
            let (c, l) = (sheet(x, y), light(x, y));
            Rgb(std::array::from_fn(|i| (c[i] * l[i]) as u8))
        });
        let flat = even(page);
        let paper = luma(look(&flat, 0.05, 0.4));
        // the empty margins, through which the folds lead
        for left in [60, 1860] {
            let margin = imageops::crop_imm(&flat, left, 600, 80, 1800).to_image();
            let off = |p: &Rgb<u8>| (luma(p.0.map(f32::from)) - paper).abs() > 12.0;
            assert_eq!(margin.pixels().filter(|p| off(p)).count(), 0, "{left}");
        }
    }

    #[test]
    fn what_is_printed_stays() {
        for lit in [false, true] {
            let whole = RgbImage::from_fn(SIZE.0, SIZE.1, |x, y| {
                let c = sheet(x as f32, y as f32);
                let l = if lit {
                    light(x as f32, y as f32)
                } else {
                    [1.0; 3]
                };
                Rgb(std::array::from_fn(|i| (c[i] * l[i]) as u8))
            });
            let flat = smooth(&whole, &WHOLE);
            let paper = look(&flat, 0.05, 0.4);
            let dark = look(&flat, 0.25, 0.088);
            let red = look(&flat, 0.75, 0.088);
            let pale = look(&flat, 0.5, 0.91);
            assert!(luma(dark) < 0.4 * luma(paper), "{lit}: {dark:?} {paper:?}");
            assert!(red[0] > 2.0 * red[1], "{lit}: {red:?}");
            if !lit {
                assert!(luma(pale) < 0.9 * luma(paper), "{pale:?} {paper:?}");
            }
        }
    }

    #[test]
    fn a_flat_page_is_not_touched() {
        let page = RgbImage::from_fn(SIZE.0, SIZE.1, |x, y| {
            Rgb(sheet(x as f32, y as f32).map(|v| v as u8))
        });
        assert!(straighten(&page, &WHOLE) == page);
        let flat = smooth(&page, &WHOLE);
        assert_eq!(flat.dimensions(), page.dimensions());
        let other = (page.iter().zip(flat.iter())).filter(|(a, b)| a.abs_diff(**b) > 6);
        // at most the rim of what is printed
        let other = other.count();
        assert!(other * 1000 < page.len(), "{other}");
    }

    /// Lines would be straightest if all of them lay on top of each other.
    #[test]
    fn a_page_is_not_squeezed() {
        let page = RgbImage::from_fn(SIZE.0, SIZE.1, |x, y| {
            let (x, y) = (x as f32, y as f32);
            Rgb(sheet(x, y - 14.0 * (x / 120.0).sin()).map(|v| v as u8))
        });
        let flat = straighten(&page, &WHOLE);
        assert!(bent_by(&page).0 > 5.0 && bent_by(&flat).0 < 1.5);
        // from the printed boxes at the top to the one at the bottom
        let box_at = |from: f32, to: f32, x: f32| {
            let n = 400;
            let dark: Vec<f32> = (0..n)
                .map(|i| from + (to - from) * i as f32 / n as f32)
                .filter(|y| luma(look(&flat, x, *y)) < 200.0)
                .collect();
            (dark[0] + dark[dark.len() - 1]) / 2.0
        };
        let far = box_at(0.86, 0.97, 0.5) - box_at(0.02, 0.15, 0.25);
        assert!((far - 0.823).abs() < 0.03, "{far}");
    }

    #[test]
    fn a_page_on_its_side_is_straightened_too() {
        let page = RgbImage::from_fn(SIZE.0, SIZE.1, |x, y| {
            let (x, y) = (x as f32, y as f32);
            Rgb(sheet(x, y - 10.0 * (x / 120.0).sin()).map(|v| v as u8))
        });
        let side = imageops::rotate90(&page);
        assert!(bent_by(&imageops::rotate270(&side)).0 > 4.0);
        let flat = imageops::rotate270(&straighten(&side, &WHOLE));
        assert!(bent_by(&flat).0 < 1.5, "{:?}", bent_by(&flat));
    }

    #[test]
    fn light_print_on_black_stays_dark() {
        let page = RgbImage::from_fn(SIZE.0, SIZE.1, |x, y| {
            Rgb(sheet(x as f32, y as f32).map(|v| 255 - v as u8))
        });
        assert!(even(page.clone()) == page);
    }

    #[test]
    fn odd_pictures_do_no_harm() {
        let slim = [(0.4, 0.0), (0.41, 0.0), (0.41, 1.0), (0.4, 1.0)];
        for (w, h) in [(1, 1), (3000, 1), (64, 64), (70, 2500), (300, 200)] {
            for v in [0, 128, 255] {
                let img = RgbImage::from_pixel(w, h, Rgb([v; 3]));
                assert!(smooth(&img, &WHOLE).iter().all(|p| p.abs_diff(v) < 3));
                for c in [slim, [(0.1, 0.1), (0.9, 0.0), (1.1, 1.0), (0.0, 0.9)]] {
                    let out = smooth(&img, &c);
                    assert!(out.width() > 0 && out.height() > 0);
                }
            }
        }
        // grain only
        let mut dice = 1u32;
        let noise = RgbImage::from_fn(400, 500, |_, _| {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            Rgb([(dice >> 16) as u8; 3])
        });
        assert_eq!(smooth(&noise, &WHOLE).dimensions(), (400, 500));
    }
}
