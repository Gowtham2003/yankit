//! QR codes in images: what they say is searched and shown with the image.

use std::io::Cursor;
use std::sync::Arc;

use image::{ImageReader, Limits};
use yankit_proto::DaemonEvent;

use crate::daemon::Daemon;
use crate::daemon::now_ms;

/// Images that an older version of this has read are read again.
const VERSION: i64 = 1;
const MAX_SIDE: u32 = 16_384;
/// More are not useful, and a made-up image could have thousands.
const MAX_CODES: usize = 20;

pub(crate) fn decode_image(data: &[u8]) -> Result<image::DynamicImage, String> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    reader.decode().map_err(|e| e.to_string())
}

/// The texts of the QR codes in an image, each once.
fn read(data: &[u8]) -> Result<Vec<String>, String> {
    // On white, or transparent parts would be black.
    let mut image = decode_image(data)?.into_luma_alpha8();
    for p in image.pixels_mut() {
        let (l, a) = (u16::from(p.0[0]), u16::from(p.0[1]));
        p.0[0] = ((l * a + 255 * (255 - a)) / 255) as u8;
    }
    let (w, h) = (image.width() as usize, image.height() as usize);
    let find = |invert: bool| {
        let light = |x: usize, y: usize| image.get_pixel(x as u32, y as u32).0[0];
        let mut p = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| if invert { 255 - light(x, y) } else { light(x, y) });
        let mut texts: Vec<String> = Vec::new();
        for grid in p.detect_grids() {
            if let Ok((_, text)) = grid.decode()
                && !text.trim().is_empty()
                && !texts.contains(&text)
                && texts.len() < MAX_CODES
            {
                texts.push(text);
            }
        }
        texts
    };
    let texts = find(false);
    // Light on dark, as some programs show them in dark mode.
    Ok(if texts.is_empty() { find(true) } else { texts })
}

impl Daemon {
    /// Read the QR codes in new images, and in those of older versions.
    pub async fn run_qr(self: Arc<Self>) {
        let mut events = self.subscribe();
        let never = tokio::sync::Notify::new();
        loop {
            self.read_codes().await;
            if !crate::ocr::new_images(&mut events, &never).await {
                return;
            }
        }
    }

    async fn read_codes(&self) {
        loop {
            let st = self.settings();
            if !st.cfg.qr.enabled {
                return;
            }
            let Ok(Some(id)) = self.db(|s| s.next_unscanned_image(VERSION)).await else { return };
            let image = self.db(move |s| Ok(s.load_all(id)?.into_iter().find(|(m, _)| m.starts_with("image/")))).await;
            let started = std::time::Instant::now();
            let codes = match image {
                // A panic in the decoder ends only its own task.
                Ok(Some((_, data))) => tokio::task::spawn_blocking(move || read(&data)).await.unwrap_or_else(|e| Err(e.to_string())),
                Ok(None) => Ok(Vec::new()),
                Err(_) => return,
            };
            let mut codes = codes.unwrap_or_else(|e| {
                tracing::debug!(id, "cannot look for QR codes in an image: {e}");
                Vec::new()
            });
            codes.retain(|c| !crate::ocr::is_ignored(&st.ignore, c));
            let found = !codes.is_empty();
            match self.db(move |s| s.set_codes(id, &codes, VERSION, now_ms())).await {
                Ok(Some(entry)) if found => self.emit(DaemonEvent::EntryUpdated { entry }),
                Ok(_) => {}
                Err(e) => {
                    tracing::error!(id, "cannot store the QR codes in an image: {}", e.message);
                    return;
                }
            }
            tokio::time::sleep(started.elapsed()).await; // half of one processor at most
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, GrayImage, ImageFormat, Luma, Rgba, RgbaImage};

    fn code(text: &str, module: u32, dark: u8, light: u8) -> GrayImage {
        let c = qrcode::QrCode::new(text).unwrap();
        let (n, colors) = (c.width() as u32, c.to_colors());
        GrayImage::from_fn((n + 8) * module, (n + 8) * module, |x, y| {
            let (x, y) = ((x / module).wrapping_sub(4), (y / module).wrapping_sub(4));
            let on = x < n && y < n && colors[(y * n + x) as usize] == qrcode::Color::Dark;
            Luma([if on { dark } else { light }])
        })
    }

    fn bytes(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.into().write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn reads_codes() {
        let link = "https://kde.org/?q=வணக்கம்";
        for (module, dark, light) in [(3, 0, 255), (6, 40, 200), (4, 255, 0), (12, 0, 255)] {
            let png = bytes(code(link, module, dark, light), ImageFormat::Png);
            assert_eq!(read(&png).unwrap(), [link], "{module} {dark} {light}");
        }
        assert_eq!(read(&bytes(code("WIFI:S:x;;", 5, 0, 255), ImageFormat::Jpeg)).unwrap(), ["WIFI:S:x;;"]);

        // A screenshot with two, one of them twice.
        let mut screen = GrayImage::from_fn(1920, 1080, |x, y| Luma([200 + ((x / 40 + y / 40) % 2 * 20) as u8]));
        for (x, y, t) in [(100, 100, "one"), (900, 300, "two"), (1400, 600, "one")] {
            image::imageops::replace(&mut screen, &code(t, 6, 0, 255), x, y);
        }
        let mut found = read(&bytes(screen, ImageFormat::Png)).unwrap();
        found.sort();
        assert_eq!(found, ["one", "two"]);

        // Black on nothing.
        let c = code("clear", 5, 0, 255);
        let clear = RgbaImage::from_fn(c.width(), c.height(), |x, y| Rgba([0, 0, 0, 255 - c.get_pixel(x, y).0[0]]));
        assert_eq!(read(&bytes(clear, ImageFormat::Png)).unwrap(), ["clear"]);
    }

    #[test]
    fn other_images() {
        assert!(read(&bytes(GrayImage::new(1, 1), ImageFormat::Png)).unwrap().is_empty());
        assert!(read(include_bytes!("../tests/data/windows.png")).unwrap().is_empty());
        assert!(read(b"no image").is_err());
        let png = bytes(code("x", 4, 0, 255), ImageFormat::Png);
        assert!(read(&png[..png.len() / 2]).is_err());
    }

    /// `cargo test --release -p yankitd qr_speed -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn qr_speed() {
        for (w, h) in [(800, 600), (1920, 1080), (3840, 2160)] {
            let noise = GrayImage::from_fn(w, h, |x, y| Luma([(x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).to_le_bytes()[2]]));
            for (what, image) in [("plain", GrayImage::from_pixel(w, h, Luma([240]))), ("noise", noise)] {
                let png = bytes(image, ImageFormat::Png);
                let t = std::time::Instant::now();
                let _ = read(&png);
                println!("{w}x{h} {what}: {:?}", t.elapsed());
            }
        }
    }
}
