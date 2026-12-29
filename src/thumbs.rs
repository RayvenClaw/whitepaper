//! How thumbnails are stored: as WebP with loss, by libwebp. Paper is never quite even, and keeping every grain of a scan
//! makes the file several times as large.
use crate::state::AppState;
use anyhow::{Context, Result};
use image::{DynamicImage, RgbImage, codecs::webp::WebPEncoder};
use std::{path::PathBuf, time::Duration};

const QUALITY: f32 = 80.0;

pub fn file(img: &DynamicImage) -> Result<Vec<u8>> {
    let img = img.to_rgb8();
    if drawn(&img) {
        let mut out = vec![];
        img.write_with_encoder(WebPEncoder::new_lossless(&mut out))?;
        return Ok(out);
    }
    encode(&img).context("cannot write the thumbnail")
}

/// Whether there are only a few colours, as in the page that is drawn for a text file. Such a picture is packed without loss
/// in a fraction of the time, and is smaller, too.
fn drawn(img: &RgbImage) -> bool {
    let mut seen: Vec<image::Rgb<u8>> = vec![];
    let mut last = None;
    for p in img.pixels() {
        if last != Some(p) && !seen.contains(p) {
            if seen.len() == 4 {
                return false;
            }
            seen.push(*p);
        }
        last = Some(p);
    }
    true
}

fn encode(img: &RgbImage) -> Option<Vec<u8>> {
    let (w, h) = (
        i32::try_from(img.width()).ok()?,
        i32::try_from(img.height()).ok()?,
    );
    let row = w.checked_mul(3)?;
    let mut out: *mut u8 = std::ptr::null_mut();
    // SAFETY: an `RgbImage` is `h` rows of `row` bytes without gaps, which is all libwebp reads. It sets `out` to memory of its
    // own that holds the bytes it returns the number of; they are copied before it is freed, once, by its own function. That
    // takes null as well, which `out` still is if it failed.
    unsafe {
        let n = libwebp_sys::WebPEncodeRGB(img.as_ptr(), w, h, row, QUALITY, &mut out);
        let done = (n > 0 && !out.is_null()).then(|| std::slice::from_raw_parts(out, n).to_vec());
        libwebp_sys::WebPFree(out.cast());
        done
    }
}

/// Thumbnails were stored without loss before. Makes those smaller that are there, without haste.
pub async fn shrink(st: &AppState) -> Result<()> {
    let mut saved = 0u64;
    let mut dir = tokio::fs::read_dir(st.cfg.thumbs_dir()).await?;
    while let Some(entry) = dir.next_entry().await? {
        let path = entry.path();
        let smaller =
            tokio::task::spawn_blocking(move || -> Result<Option<(PathBuf, Vec<u8>, u64)>> {
                let old = std::fs::read(&path)?;
                // the four letters say which of the two kinds of WebP it is
                if old.get(12..16) != Some(b"VP8L") || old.len() < 30_000 {
                    return Ok(None);
                }
                let new = file(&image::load_from_memory_with_format(
                    &old,
                    image::ImageFormat::WebP,
                )?)?;
                let less = old.len().saturating_sub(new.len()) as u64;
                Ok((less > 0).then_some((path, new, less)))
            })
            .await?;
        // one that is damaged, or was deleted meanwhile, stays as it is
        if let Ok(Some((path, new, less))) = smaller {
            crate::files::replace(path, new).await?;
            saved += less;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    if saved > 0 {
        tracing::info!("the thumbnails take {} MB less now", saved >> 20);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Cursor, path::Path, sync::Arc};

    #[test]
    fn what_is_drawn_stays_as_it_is() {
        let lines = |ink: u8| {
            RgbImage::from_fn(500, 700, |x, y| {
                let line = y % 18 < 7 && (40..440).contains(&x);
                image::Rgb([if line { ink } else { 255 }; 3])
            })
        };
        let img = lines(185);
        let small = file(&img.clone().into()).unwrap();
        assert_eq!(&small[12..16], b"VP8L");
        assert!(small.len() < encode(&img).unwrap().len());
        assert_eq!(image::load_from_memory(&small).unwrap().to_rgb8(), img);
        // a scan is not
        let mut scan = lines(30);
        for (x, y, p) in scan.enumerate_pixels_mut() {
            p.0[0] -= ((x * 7919 + y * 104_729) % 17) as u8;
        }
        assert_eq!(&file(&scan.into()).unwrap()[12..15], b"VP8");
    }

    #[tokio::test]
    async fn old_thumbnails_become_smaller() {
        // a page with grain, as every scan has it
        let img = image::RgbImage::from_fn(500, 700, |x, y| {
            let v = 235 + ((x * 7919 + y * 104_729) % 17) as u8;
            let ink = y % 20 < 4 && x % 9 < 5;
            image::Rgb([if ink { 30 } else { v }; 3])
        });
        let img = DynamicImage::ImageRgb8(img);
        let mut old = vec![];
        img.write_to(&mut Cursor::new(&mut old), image::ImageFormat::WebP)
            .unwrap();
        let new = file(&img).unwrap();
        assert!(new.len() < old.len(), "{} of {}", new.len(), old.len());
        let back = image::load_from_memory(&new).unwrap().to_rgb8();
        assert_eq!(back.dimensions(), (500, 700));

        let dir = std::env::temp_dir().join(format!("wp-thumbs-{}", uuid::Uuid::new_v4()));
        let mut cfg = crate::config::Config::from_env().unwrap();
        (cfg.data_dir, cfg.media_root) = (dir.join("data"), dir.join("media"));
        std::fs::create_dir_all(cfg.thumbs_dir()).unwrap();
        let st = AppState {
            pool: crate::db::connect(&cfg.db_path()).await.unwrap(),
            cfg: Arc::new(cfg),
            wake: Default::default(),
            import: Default::default(),
        };
        let (a, b) = (
            st.cfg.thumbs_dir().join("0000001.webp"),
            st.cfg.thumbs_dir().join("0000002.webp"),
        );
        let size = |p: &Path| std::fs::metadata(p).unwrap().len() as usize;
        std::fs::write(&a, &old).unwrap();
        std::fs::write(&b, "damaged").unwrap();
        shrink(&st).await.unwrap();
        assert_eq!((size(&a), size(&b)), (new.len(), 7));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_libwebp_cannot_write_is_an_error() {
        assert!(file(&DynamicImage::new_rgb8(0, 0)).is_err());
        // its limit is 16383
        assert!(file(&DynamicImage::new_rgb8(17_000, 1)).is_err());
        assert!(file(&DynamicImage::new_rgb8(1, 1)).is_ok());
    }
}
