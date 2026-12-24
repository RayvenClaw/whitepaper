//! Where in a photo is the sheet of paper? The rim of a photo mostly shows what the sheet lies on. So whatever has
//! a colour that is found at the rim should be outside of the sheet, and everything else inside of it. That tells a
//! whole sheet from one panel of a folded one, whose outline is just as good, and white paper from a white table.
//!
//! The server uses this file, too (src/main.rs), so that both find the same.
use image::{RgbImage, imageops};

/// Top left, top right, bottom right, bottom left.
pub type Quad = [(f32, f32); 4];

/// Longest side of the picture that is looked at.
const SIDE: u32 = 250;
/// Paper that is cut off is worse than a bit of table that is left.
const DEAR: f32 = 2.5;
/// Nothing is more certain than that.
const MOST: f32 = 3.0;

const LIGHT: usize = 16;
const TINT: usize = 20;

struct Scene {
    w: usize,
    h: usize,
    /// For each row the sums up to each place: how much better it is to have that place inside than outside.
    sums: Vec<f32>,
    /// How much each place is like the rim, less than 0: like the sheet.
    like: Vec<f32>,
    /// What there is to win if everything is on its right side, and if everything is outside.
    all: f32,
    outside: f32,
    /// Where most of what does not look like the rim is.
    most: Quad,
    /// The picture without its writing, and the same at twice the size.
    plain: RgbImage,
    fine: RgbImage,
}

/// What is on both sides of the edges of a shape.
#[derive(Clone, Copy, Debug, Default)]
struct Sides {
    /// The share of each side along which something else begins; `None` for the border of the photo.
    apart: [Option<f32>; 4],
    /// The share of all of them where it is lighter inside.
    lighter: f32,
}

impl Scene {
    fn of(photo: &RgbImage) -> Option<Scene> {
        let (w, h) = photo.dimensions();
        if w.min(h) < 50 {
            return None;
        }
        // without its writing: the brightest nearby, at twice the size and then made smaller
        let m = w.max(h);
        let f = |v: u32, side: u32| (v * side / m).max(1);
        let big = match m > 2 * SIDE {
            true => imageops::thumbnail(photo, f(w, 2 * SIDE), f(h, 2 * SIDE)),
            false => photo.clone(),
        };
        let fine = close(&close(&big, 3, u8::max), 3, u8::min);
        let small = imageops::thumbnail(&fine, f(w, SIDE), f(h, SIDE));
        let (w, h) = (small.width() as usize, small.height() as usize);
        let bins: Vec<usize> = small.pixels().map(|p| bin(p.0)).collect();
        let edge = (w.max(h) * 3 / 100).max(2);
        let rim = |x: usize, y: usize| x < edge || y < edge || x + edge >= w || y + edge >= h;
        let middle =
            |x: usize, y: usize| (w / 4..w - w / 4).contains(&x) && (h / 4..h - h / 4).contains(&y);
        let (rim, middle) = (share(&bins, w, rim), share(&bins, w, middle));
        let (mut sums, mut all, mut outside) = (vec![0f32; (w + 1) * h], 0.0, 0.0);
        let (mut across, mut down) = (vec![0f32; w], vec![0f32; h]);
        let mut likes = Vec::with_capacity(w * h);
        for y in 0..h {
            let mut sum = 0.0;
            for x in 0..w {
                let b = bins[y * w + x];
                // more than 0: rather table
                let like = ((rim[b] + 5e-4) / (middle[b] + 3e-3))
                    .ln()
                    .clamp(-MOST, MOST);
                let out = if like > 0.0 { like } else { DEAR * like };
                across[x] += (-like).max(0.0);
                down[y] += (-like).max(0.0);
                likes.push(like);
                all += like.abs();
                outside += out;
                sum += -like - out;
                sums[y * (w + 1) + x + 1] = sum;
            }
        }
        Some(Scene {
            w,
            h,
            sums,
            like: likes,
            all: all.max(1e-3),
            outside,
            most: {
                let ((l, r), (t, b)) = (bulk(&across), bulk(&down));
                [(l, t), (r, t), (r, b), (l, b)]
            },
            plain: small,
            fine,
        })
    }

    /// How much there is to tell the sheet from the table by: 0 to 1.
    fn telling(&self) -> f32 {
        self.all / (self.w * self.h) as f32 / (DEAR * MOST)
    }

    /// From where to where a shape is, in each row.
    fn spans(&self, q: &Quad) -> impl Iterator<Item = (usize, usize)> {
        let (fw, fh) = (self.w as f32, self.h as f32);
        (0..self.h).map(move |y| {
            let at = (y as f32 + 0.5) / fh;
            let (mut l, mut r) = (f32::MAX, f32::MIN);
            for i in 0..4 {
                let (a, b) = (q[i], q[(i + 1) % 4]);
                if (a.1 <= at) != (b.1 <= at) {
                    let x = a.0 + (b.0 - a.0) * (at - a.1) / (b.1 - a.1);
                    (l, r) = (l.min(x), r.max(x));
                }
            }
            let c = |x: f32| (x * fw).round().clamp(0.0, fw) as usize;
            if l < r { (c(l), c(r)) } else { (0, 0) }
        })
    }

    /// How well a shape, in fractions of the photo, parts the sheet from the table: 1 at most, below 0 if it is
    /// the wrong way round.
    fn fits(&self, q: &Quad) -> f32 {
        let rows = self.sums.chunks_exact(self.w + 1);
        let inside: f32 = self
            .spans(q)
            .zip(rows)
            .map(|((l, r), row)| row[r] - row[l])
            .sum();
        (self.outside + inside) / self.all
    }

    /// The same for the outline only: what is well inside of the sheet, such as its writing, does not count.
    fn outline(&self, q: &Quad) -> f32 {
        let mid = |f: fn(&(f32, f32)) -> f32| q.iter().map(f).sum::<f32>() / 4.0;
        let (x, y) = (mid(|p| p.0), mid(|p| p.1));
        let inner = q.map(|p| (x + (p.0 - x) * 0.8, y + (p.1 - y) * 0.8));
        let (mut won, mut all) = (0.0, 1e-3);
        let rows = self.like.chunks_exact(self.w);
        for (((l, r), (il, ir)), row) in self.spans(q).zip(self.spans(&inner)).zip(rows) {
            for (x, like) in row
                .iter()
                .enumerate()
                .filter(|(x, _)| !(il..ir).contains(x))
            {
                all += like.abs();
                won += match (l..r).contains(&x) {
                    true => -like,
                    false if *like > 0.0 => *like,
                    false => DEAR * like,
                };
            }
        }
        won / all
    }

    /// Bent paper is not straight, so the edge may be a little beside the line.
    fn sides(&self, q: &Quad) -> Sides {
        const N: usize = 40;
        const NEAR: i32 = 9;
        let (fw, fh) = (self.w as f32, self.h as f32);
        let p = q.map(|p| (p.0 * fw, p.1 * fh));
        let at = |x: f32, y: f32| -> Option<[f32; 3]> {
            (x >= 0.0 && y >= 0.0 && x < fw && y < fh)
                .then(|| self.plain.get_pixel(x as u32, y as u32).0.map(f32::from))
        };
        let light = |c: [f32; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
        let (mut lighter, mut n) = (0, 0);
        let apart = std::array::from_fn(|i| {
            // what is beyond the border of the photo cannot be seen
            let border = |p: (f32, f32)| match i {
                0 => p.1 < 0.015,
                1 => p.0 > 0.985,
                2 => p.1 > 0.985,
                _ => p.0 < 0.015,
            };
            if border(q[i]) && border(q[(i + 1) % 4]) {
                return None;
            }
            let (a, b) = (p[i], p[(i + 1) % 4]);
            let len = (b.0 - a.0).hypot(b.1 - a.1).max(1.0);
            // to the right of the way around: into the sheet
            let into = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
            let (mut seen, mut steps) = (0, 0);
            for s in 0..N {
                let t = 0.03 + 0.94 * s as f32 / (N - 1) as f32;
                let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                let mut best: Option<(f32, f32)> = None;
                for o in -NEAR..=NEAR {
                    let side =
                        |d: i32| at(x + into.0 * (o + d) as f32, y + into.1 * (o + d) as f32);
                    let (Some(inner), Some(outer)) = (side(3), side(-3)) else {
                        continue;
                    };
                    let far = (0..3)
                        .map(|c| (inner[c] - outer[c]).abs())
                        .fold(0.0, f32::max);
                    let up = light(inner) - light(outer);
                    if best.is_none_or(|b| far > b.0) {
                        best = Some((far, up));
                    }
                }
                if let Some((far, up)) = best {
                    seen += 1;
                    if far > 14.0 {
                        steps += 1;
                        n += 1;
                        lighter += (up > 6.0) as usize;
                    }
                }
            }
            (seen > N / 2).then(|| steps as f32 / seen as f32)
        });
        Sides {
            apart,
            lighter: lighter as f32 / n.max(1) as f32,
        }
    }

    /// The best shape near this one, moving its corners and sides.
    fn improve(&self, mut q: Quad, ok: impl Fn(&Quad) -> bool) -> (Quad, f32) {
        let mut best = self.fits(&q);
        for step in [0.08f32, 0.04, 0.02, 0.01, 0.005] {
            loop {
                let before = best;
                for i in 0..8 {
                    for (dx, dy) in [
                        (1.0, 0.0),
                        (-1.0, 0.0),
                        (0.0, 1.0),
                        (0.0, -1.0),
                        (0.7, 0.7),
                        (-0.7, 0.7),
                        (0.7, -0.7),
                        (-0.7, -0.7),
                    ] {
                        let mut t = q;
                        // a corner, or both ends of a side
                        for c in if i < 4 {
                            vec![i]
                        } else {
                            vec![i - 4, (i - 3) % 4]
                        } {
                            t[c].0 = (t[c].0 + dx * step).clamp(0.0, 1.0);
                            t[c].1 = (t[c].1 + dy * step).clamp(0.0, 1.0);
                        }
                        let v = self.fits(&t);
                        if v > best + 1e-5 && ok(&t) {
                            (q, best) = (t, v);
                        }
                    }
                }
                if best <= before + 1e-4 {
                    break;
                }
            }
        }
        (q, best)
    }
}

/// A part of a photo, as fractions of it: left, top, right, bottom.
type Part = [f32; 4];

/// From here on it is a sheet, and nothing speaks against it.
pub const LIKELY: f32 = 0.75;
/// And its outline is right, too. Things that lie on it, or a second sheet below it, make that less sure.
#[allow(dead_code)]
pub const SURE: f32 = 0.9;

/// A shape, and how sure it is that it is a sheet: 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub corners: Quad,
    pub sure: f32,
}

/// The sheet in a photo; `None` if there is none for sure, or if it is the whole photo. `ok` says which shapes
/// are possible at all.
pub fn sheet(photo: &RgbImage, ok: impl Fn(&Quad) -> bool + Copy) -> Option<Quad> {
    look(photo, None, 7, ok)
        .filter(|f| f.sure >= LIKELY)
        .map(|f| f.corners)
}

/// A quick look at one of many pictures of the same scene. `before`: where the sheet was a moment ago.
// the server has no camera
#[allow(dead_code)]
pub fn glance(
    small: &RgbImage,
    before: Option<&Quad>,
    ok: impl Fn(&Quad) -> bool + Copy,
) -> Option<Found> {
    look(small, before, 2, ok)
}

fn look(
    photo: &RgbImage,
    before: Option<&Quad>,
    rounds: usize,
    ok: impl Fn(&Quad) -> bool + Copy,
) -> Option<Found> {
    // enough for every nearer look, and quick to cut a part from
    let (w, h) = photo.dimensions();
    let m = w.max(h);
    let small = (m > 1500).then(|| imageops::thumbnail(photo, w * 1500 / m, h * 1500 / m));
    let photo = small.as_ref().unwrap_or(photo);
    let all = Scene::of(photo)?;
    let first = all.best(before, ok);
    let found = nearer(photo, first, all.most, rounds, ok);
    // From nearby, one panel of a folded sheet looks like a sheet on something else. Seen as a whole it does not:
    // then there is too much around it that is not found at the rim of the photo.
    let fit = all.fits(&found.corners);
    if fit <= all.fits(&first.corners) - 1.0 {
        return Some(first);
    }
    // Often several shapes are nearly as good, above all if the sheet is bent. Then it is still the one it was.
    let still = before.filter(|q| found.sure >= LIKELY && all.fits(q) > fit - 0.01);
    Some(Found {
        corners: *still.unwrap_or(&found.corners),
        ..found
    })
}

fn size(p: &Part) -> f32 {
    (p[2] - p[0]) * (p[3] - p[1])
}

/// The box around a shape and a little more.
fn part_of(q: &Quad, more: f32) -> Part {
    let ends = |f: fn(&(f32, f32)) -> f32| {
        let v = q.map(|p| f(&p));
        let l = v.iter().copied().fold(f32::MAX, f32::min);
        let r = v.iter().copied().fold(f32::MIN, f32::max);
        ((l - more * (r - l)).max(0.0), (r + more * (r - l)).min(1.0))
    };
    let ((l, r), (t, b)) = (ends(|p| p.0), ends(|p| p.1));
    [l, t, r, b]
}

/// Looks at what was found from nearer and nearer: a small sheet is seen better that way. `most`: where to go
/// if nothing was found yet.
fn nearer(
    photo: &RgbImage,
    mut found: Found,
    mut most: Quad,
    rounds: usize,
    ok: impl Fn(&Quad) -> bool + Copy,
) -> Found {
    let (w, h) = (photo.width() as f32, photo.height() as f32);
    let mut part: Part = [0.0, 0.0, 1.0, 1.0];
    for _ in 0..rounds {
        let good = found.sure >= LIKELY;
        let mut next = part_of(&found.corners, if good { 0.12 } else { 0.04 });
        if !good && size(&part_of(&most, 0.1)) < size(&next) {
            next = part_of(&most, 0.1);
        }
        // nearer than that is no nearer
        let much = if good { 0.8 } else { 0.95 };
        if size(&next) > much * size(&part) || size(&next) < 0.02 {
            break;
        }
        part = next;
        let (dx, dy) = (part[2] - part[0], part[3] - part[1]);
        let view = imageops::crop_imm(
            photo,
            (part[0] * w) as u32,
            (part[1] * h) as u32,
            (dx * w) as u32,
            (dy * h) as u32,
        )
        .to_image();
        let Some(scene) = Scene::of(&view) else { break };
        let seen = scene.best(None, ok);
        if good && seen.sure < LIKELY {
            break;
        }
        let back = |q: &Quad| q.map(|p| (p.0 * dx + part[0], p.1 * dy + part[1]));
        found = Found {
            corners: back(&seen.corners),
            sure: seen.sure,
        };
        most = back(&scene.most);
    }
    found
}

impl Scene {
    /// The best shape there is.
    fn best(&self, before: Option<&Quad>, ok: impl Fn(&Quad) -> bool + Copy) -> Found {
        let middle = |x: f32, y: f32| [(x, y), (1.0 - x, y), (1.0 - x, 1.0 - y), (x, 1.0 - y)];
        let mut starts = vec![middle(0.05, 0.05), middle(0.25, 0.25)];
        starts.extend([Some(&self.most), before].into_iter().flatten());
        let mut best = (starts[0], f32::MIN);
        for q in starts.iter().filter(|q| ok(q)) {
            let found = self.improve(*q, ok);
            if found.1 > best.1 {
                best = found;
            }
        }
        let (q, fit) = best;
        // each of these has to be so much at least for a sheet
        let s = self.sides(&q);
        let free: Vec<f32> = s.apart.iter().flatten().copied().collect();
        let mean = free.iter().sum::<f32>() / free.len().max(1) as f32;
        let least = free.iter().copied().fold(1.0, f32::min);
        // from the left border to the right one: the page between its letterhead and its footer
        let banded = s.apart[1].is_none() && s.apart[3].is_none();
        // With sides at the border there is less table to be seen. Then the others have to be all the clearer.
        let (tell, light) = match free.len() {
            4 => (0.17, 0.3),
            _ => (0.12, 0.6),
        };
        let enough = [
            fit / 0.8,
            self.telling() / tell,
            s.lighter / light,
            if banded { 0.0 } else { 1.0 },
            least / 0.6,
            mean / 0.85,
        ];
        let worst = enough.into_iter().fold(1.0, f32::min).max(0.0);
        if worst < 1.0 {
            return Found {
                corners: q,
                sure: 0.99 * LIKELY * worst,
            };
        }
        let exact = self.inside(&self.snap(&q));
        Found {
            corners: match ok(&exact) && self.fits(&exact) > fit - 0.03 {
                true => exact,
                false => q,
            },
            // Measured: 0.94 and more where the corners are right, less where they are not quite. Writing in the
            // colour of the table makes the first worse, bent edges the second; one of them is enough.
            sure: match fit.max(self.outline(&q) + 0.02).min(mean) {
                m if m < 0.94 => LIKELY + (SURE - LIKELY) * ((m - 0.8) / 0.14).max(0.0),
                m => SURE + (1.0 - SURE) * ((m - 0.94) / 0.06).min(1.0),
            },
        }
    }

    /// A hair smaller: a rim of table looks worse than a hair less paper. What is at the border stays there.
    fn inside(&self, q: &Quad) -> Quad {
        let (fw, fh) = (self.fine.width() as f32, self.fine.height() as f32);
        let mid = |f: fn(&(f32, f32)) -> f32| q.iter().map(f).sum::<f32>() / 4.0;
        let (x, y) = (mid(|p| p.0), mid(|p| p.1));
        let to = |v: f32, mid: f32, size: f32| match v {
            v if !(0.005..=0.995).contains(&v) => v,
            v => v + (mid - v).signum() * 2.0 / size,
        };
        q.map(|p| (to(p.0, x, fw), to(p.1, y, fh)))
    }

    /// The same shape with its sides on the edge of the paper, as far as they are straight.
    fn snap(&self, q: &Quad) -> Quad {
        const N: usize = 60;
        let (fw, fh) = (self.fine.width() as f32, self.fine.height() as f32);
        let p = q.map(|p| (p.0 * fw, p.1 * fh));
        let near = (0.03 * fw.max(fh)) as i32;
        let at = |x: f32, y: f32| -> Option<[f32; 3]> {
            (x >= 0.0 && y >= 0.0 && x < fw && y < fh)
                .then(|| self.fine.get_pixel(x as u32, y as u32).0.map(f32::from))
        };
        // each side as a point on it and its direction
        let lines: [((f32, f32), (f32, f32)); 4] = std::array::from_fn(|i| {
            let (a, b) = (p[i], p[(i + 1) % 4]);
            let len = (b.0 - a.0).hypot(b.1 - a.1).max(1.0);
            let along = ((b.0 - a.0) / len, (b.1 - a.1) / len);
            let into = (-along.1, along.0);
            // where along the side the edge is, and how far into the sheet from the line
            let mut edge: Vec<(f32, f32)> = vec![];
            for s in 0..N {
                let t = len * (0.04 + 0.92 * s as f32 / (N - 1) as f32);
                let (x, y) = (a.0 + along.0 * t, a.1 + along.1 * t);
                let mean = |from: i32, to: i32| -> Option<[f32; 3]> {
                    let mut sum = [0f32; 3];
                    for d in from..to {
                        let c = at(x + into.0 * d as f32, y + into.1 * d as f32)?;
                        (0..3).for_each(|i| sum[i] += c[i] / (to - from) as f32);
                    }
                    Some(sum)
                };
                let step = |o: i32| {
                    let (inner, outer) = (mean(o, o + 4)?, mean(o - 4, o)?);
                    Some(
                        (0..3)
                            .map(|c| (inner[c] - outer[c]).abs())
                            .fold(0.0, f32::max),
                    )
                };
                let best = (-near..=near)
                    .filter_map(|o| step(o).map(|s| (s, o)))
                    .max_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((s, o)) = best
                    && s > 12.0
                {
                    edge.push((t, o as f32));
                }
            }
            // the straight line most of them lie on
            let mut best = (0, 0.0, 0.0);
            for (n, u) in edge.iter().enumerate() {
                for v in edge[n + 1..].iter().filter(|v| v.0 - u.0 > 0.3 * len) {
                    let lean = (v.1 - u.1) / (v.0 - u.0);
                    let from = u.1 - lean * u.0;
                    let on = edge
                        .iter()
                        .filter(|e| (e.1 - from - lean * e.0).abs() < 1.6)
                        .count();
                    if on > best.0 {
                        best = (on, from, lean);
                    }
                }
            }
            if best.0 * 2 < N {
                return (a, along);
            }
            let start = (a.0 + into.0 * best.1, a.1 + into.1 * best.1);
            (
                start,
                (along.0 + into.0 * best.2, along.1 + into.1 * best.2),
            )
        });
        std::array::from_fn(|i| {
            let ((p, d), (r, e)) = (lines[(i + 3) % 4], lines[i]);
            let det = d.0 * e.1 - d.1 * e.0;
            if det.abs() < 0.1 {
                return q[i];
            }
            let t = ((r.0 - p.0) * e.1 - (r.1 - p.1) * e.0) / det;
            let c = (p.0 + d.0 * t, p.1 + d.1 * t);
            ((c.0 / fw).clamp(0.0, 1.0), (c.1 / fh).clamp(0.0, 1.0))
        })
    }
}

/// From where to where the middle 80 % are, and a little more, as fractions.
fn bulk(v: &[f32]) -> (f32, f32) {
    let all: f32 = v.iter().sum::<f32>().max(1e-6);
    let mut sum = 0.0;
    let (mut from, mut to) = (0, v.len());
    for (i, x) in v.iter().enumerate() {
        if sum < 0.1 * all {
            from = i;
        }
        sum += x;
        if sum < 0.9 * all {
            to = i + 1;
        }
    }
    let n = v.len() as f32;
    let (l, r) = (from as f32 / n, to as f32 / n);
    let more = 0.15 * (r - l);
    ((l - more).max(0.0), (r + more).min(1.0))
}

/// The number of a colour: how light it is, and its tint.
fn bin(p: [u8; 3]) -> usize {
    let [r, g, b] = p.map(f32::from);
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let t = |v: f32| ((v / 5.0 + TINT as f32 / 2.0).max(0.0) as usize).min(TINT - 1);
    let l = (y as usize * LIGHT / 256).min(LIGHT - 1);
    (l * TINT + t((b - y) * 0.564)) * TINT + t((r - y) * 0.713)
}

/// How often each colour, or one next to it, is there in a part of the picture.
fn share(bins: &[usize], w: usize, part: impl Fn(usize, usize) -> bool) -> Vec<f32> {
    let mut v = vec![0f32; LIGHT * TINT * TINT];
    let mut n = 0f32;
    for (i, b) in bins.iter().enumerate() {
        if part(i % w, i / w) {
            v[*b] += 1.0;
            n += 1.0;
        }
    }
    for (step, size) in [(1, TINT), (TINT, TINT), (TINT * TINT, LIGHT)] {
        let from = v.clone();
        for (i, o) in v.iter_mut().enumerate() {
            let at = i / step % size;
            let l = if at > 0 { from[i - step] } else { 0.0 };
            let r = if at + 1 < size { from[i + step] } else { 0.0 };
            *o = 0.25 * l + 0.5 * from[i] + 0.25 * r;
        }
    }
    v.iter_mut().for_each(|v| *v /= n.max(1.0));
    v
}

/// The most or the least of each channel, up to `r` away in both directions.
fn close(img: &RgbImage, r: i64, f: fn(u8, u8) -> u8) -> RgbImage {
    let (w, h) = (img.width() as i64, img.height() as i64);
    let pass = |from: &RgbImage, dx: i64, dy: i64| {
        let raw = from.as_raw();
        let mut out = from.clone();
        for y in 0..h {
            for x in 0..w {
                let to = ((y * w + x) * 3) as usize;
                for d in -r..=r {
                    let (x, y) = (x + dx * d, y + dy * d);
                    if x >= 0 && y >= 0 && x < w && y < h {
                        let at = ((y * w + x) * 3) as usize;
                        for c in 0..3 {
                            out.as_mut()[to + c] = f(out.as_raw()[to + c], raw[at + c]);
                        }
                    }
                }
            }
        }
        out
    };
    pass(&pass(img, 1, 0), 0, 1)
}
