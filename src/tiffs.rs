//! The pages of a TIFF file, one after the other: a fax or a scan of an office scanner can have hundreds, and unpacked they
//! would not fit into the memory together.
use anyhow::{Context, Result, bail, ensure};
use image::{DynamicImage, GrayImage, RgbImage};
use std::io::Cursor;
use tiff::{
    ColorType,
    decoder::{Decoder, DecodingResult as Pixels},
};

/// All pages of one file together, in bytes as they come out.
const MAX_BYTES: u64 = 4 << 30;

pub struct Pages<'a> {
    file: Decoder<Cursor<&'a [u8]>>,
    /// Whether the decoder stands at a page that was not read yet.
    ready: bool,
    total: u64,
    /// Checks the size before anything is unpacked.
    allowed: fn(u64, u64) -> Result<()>,
}

impl<'a> Pages<'a> {
    pub fn open(bytes: &'a [u8], allowed: fn(u64, u64) -> Result<()>) -> Result<Self> {
        Ok(Pages {
            file: Decoder::new(Cursor::new(bytes))?,
            ready: true,
            total: 0,
            allowed,
        })
    }

    /// How many there are, without looking at any of them.
    pub fn count_only(mut self) -> usize {
        let mut n = 1;
        while self.file.more_images() && self.file.next_image().is_ok() {
            n += 1;
        }
        n
    }

    fn read(&mut self) -> Result<DynamicImage> {
        let (w, h) = self.file.dimensions()?;
        (self.allowed)(w as u64, h as u64)?;
        let kind = self.file.colortype()?;
        let img = picture(self.file.read_image()?, kind, w, h)?;
        self.total += img.as_bytes().len() as u64;
        ensure!(
            self.total <= MAX_BYTES,
            "the pages of this TIFF file are too large together"
        );
        Ok(img)
    }
}

impl Iterator for Pages<'_> {
    type Item = Result<DynamicImage>;
    fn next(&mut self) -> Option<Self::Item> {
        if !self.ready || self.total > MAX_BYTES {
            return None;
        }
        let page = self.read();
        // a page that cannot be read does not end the file, unless the way to the next one is lost as well
        self.ready = self.file.more_images() && self.file.next_image().is_ok();
        Some(page)
    }
}

/// `n` samples of 1, 2, 4 or 8 bits for each row, whose rows begin with a new byte.
fn samples(data: &[u8], bits: u8, w: u32, h: u32) -> Result<Vec<u8>> {
    let row = (w as usize * bits as usize).div_ceil(8);
    ensure!(
        matches!(bits, 1 | 2 | 4 | 8) && data.len() >= row * h as usize,
        "unsupported TIFF page format"
    );
    let mask = (0xffu16 >> (8 - bits)) as u8;
    let mut out = Vec::with_capacity(w as usize * h as usize);
    for r in data.chunks_exact(row).take(h as usize) {
        out.extend((0..w as usize).map(|x| {
            let at = x * bits as usize;
            (r[at / 8] >> (8 - bits as usize - at % 8)) & mask
        }));
    }
    Ok(out)
}

fn picture(px: Pixels, kind: ColorType, w: u32, h: u32) -> Result<DynamicImage> {
    let px = match px {
        Pixels::U8(v) => v,
        // finer than the eye, and than anything that comes after this
        Pixels::U16(v) => v.into_iter().map(|x| (x >> 8) as u8).collect(),
        _ => bail!("unsupported TIFF page format"),
    };
    let gray = |v| GrayImage::from_raw(w, h, v).map(DynamicImage::ImageLuma8);
    let rgb = |v| RgbImage::from_raw(w, h, v).map(DynamicImage::ImageRgb8);
    let clamp = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    let img = match kind {
        ColorType::Gray(8 | 16) => gray(px),
        ColorType::Gray(bits) => {
            let full = (0xffu16 >> (8 - bits.min(8))) as u8;
            let v = samples(&px, bits, w, h)?;
            gray(v.into_iter().map(|x| x * (255 / full)).collect())
        }
        ColorType::GrayA(8 | 16) => {
            image::GrayAlphaImage::from_raw(w, h, px).map(DynamicImage::ImageLumaA8)
        }
        ColorType::RGB(8 | 16) => rgb(px),
        ColorType::RGBA(8 | 16) => {
            image::RgbaImage::from_raw(w, h, px).map(DynamicImage::ImageRgba8)
        }
        ColorType::CMYK(8 | 16) => {
            let part = |ink: u8, k: u8| ((255 - ink as u16) * (255 - k as u16) / 255) as u8;
            let v = px.as_chunks::<4>().0.iter();
            rgb(v
                .flat_map(|[c, m, y, k]| [part(*c, *k), part(*m, *k), part(*y, *k)])
                .collect())
        }
        ColorType::YCbCr(8) => {
            let v = px.as_chunks::<3>().0.iter();
            rgb(v
                .flat_map(|[y, b, r]| {
                    let (y, b, r) = (*y as f32, *b as f32 - 128.0, *r as f32 - 128.0);
                    [
                        clamp(y + 1.402 * r),
                        clamp(y - 0.344_14 * b - 0.714_14 * r),
                        clamp(y + 1.772 * b),
                    ]
                })
                .collect())
        }
        _ => None,
    };
    img.context("unsupported TIFF page format")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A TIFF file with pages of `w` x 2 pixels that are not packed: bits per sample, samples, what 0 means, pixels.
    type Page<'a> = (u16, u16, u16, &'a [u8]);
    fn tiff(w: u16, pages: &[Page]) -> Vec<u8> {
        let mut f = b"II*\0\0\0\0\0".to_vec();
        let mut link = 4;
        for (bits, samples, meaning, px) in pages {
            let mut put = |b: &[u8]| {
                if f.len() % 2 == 1 {
                    f.push(0);
                }
                let at = f.len() as u32;
                f.extend(b);
                at
            };
            let data = put(px);
            let depth = put(&bits.to_le_bytes().repeat(*samples as usize));
            let tags: Vec<(u16, u16, u32, u32)> = vec![
                (256, 3, 1, w as u32),
                (257, 3, 1, 2),
                if *samples > 2 {
                    (258, 3, *samples as u32, depth)
                } else {
                    (258, 3, 1, *bits as u32)
                },
                (259, 3, 1, 1),
                (262, 3, 1, *meaning as u32),
                (273, 4, 1, data),
                (277, 3, 1, *samples as u32),
                (278, 3, 1, 2),
                (279, 4, 1, px.len() as u32),
            ];
            let mut dir = (tags.len() as u16).to_le_bytes().to_vec();
            for (tag, kind, n, v) in tags {
                dir.extend(tag.to_le_bytes());
                dir.extend(kind.to_le_bytes());
                dir.extend(n.to_le_bytes());
                dir.extend(v.to_le_bytes());
            }
            let at = put(&dir);
            f[link..link + 4].copy_from_slice(&at.to_le_bytes());
            link = f.len();
            f.extend([0; 4]);
        }
        f
    }

    fn read(f: &[u8]) -> Vec<Result<Vec<u8>, String>> {
        let ok = |w: u64, h: u64| {
            ensure!(w * h < 1000, "too large");
            Ok(())
        };
        Pages::open(f, ok)
            .unwrap()
            .map(|p| p.map(|i| i.to_rgb8().into_raw()).map_err(|e| e.to_string()))
            .collect()
    }

    #[test]
    fn every_page_is_read_whatever_it_is_made_of() {
        let (k, o) = ([0u8; 3], [255u8; 3]);
        // ten pixels a row: the bits of the last two are in a byte of their own
        let bits: [u8; 4] = [0b1010_0000, 0b0100_0000, 0, 0];
        let want = |a: [u8; 3], b: [u8; 3]| {
            [vec![a, b, a, b, b, b, b, b, b, a], vec![b; 10]]
                .concat()
                .concat()
        };
        let nibbles = [0x0f, 0x30, 0, 0, 0, 0, 0, 0, 0, 0];
        let f = tiff(
            10,
            &[
                (1, 1, 1, &bits),
                (1, 1, 0, &bits),
                (4, 1, 1, &nibbles),
                (8, 3, 2, &[7; 60]),
                (8, 1, 1, &[9; 20]),
            ],
        );
        let all: Vec<Vec<u8>> = read(&f).into_iter().map(|p| p.unwrap()).collect();
        assert_eq!(all.len(), 5);
        assert_eq!(Pages::open(&f, |_, _| Ok(())).unwrap().count_only(), 5);
        assert_eq!(all[0], want(o, k), "0 is black");
        assert_eq!(all[1], want(k, o), "0 is white");
        assert_eq!(all[2][..12], [0, 0, 0, 255, 255, 255, 51, 51, 51, 0, 0, 0]);
        assert_eq!((all[3][0], all[4][0]), (7, 9));
    }

    #[test]
    fn a_page_that_cannot_be_read_does_not_hide_the_next() {
        // five bits for a sample are nothing anybody uses
        let f = tiff(
            10,
            &[
                (8, 1, 1, &[1; 20]),
                (5, 1, 1, &[1; 20]),
                (8, 1, 1, &[3; 20]),
            ],
        );
        let all = read(&f);
        assert_eq!(all.len(), 3);
        assert!(all[0].is_ok() && all[1].is_err() && all[2].as_ref().is_ok_and(|p| p[0] == 3));
        let large = tiff(1000, &[(8, 1, 1, &[1; 2000])]);
        assert_eq!(read(&large), [Err("too large".into())]);
    }
}
