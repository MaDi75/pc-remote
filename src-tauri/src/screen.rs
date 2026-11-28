// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Снимки экрана: один монитор или все сразу, сжатие для Telegram.

use image::{codecs::jpeg::JpegEncoder, imageops, DynamicImage, ImageEncoder, RgbaImage};
use xcap::Monitor;

fn sorted() -> Result<Vec<Monitor>, String> {
    let mut m = Monitor::all().map_err(|e| format!("Не удалось получить список мониторов: {e}"))?;
    // Слева направо, как они стоят на столе.
    m.sort_by_key(|m| (m.x().unwrap_or(0), m.y().unwrap_or(0)));
    if m.is_empty() {
        return Err("Мониторы не найдены (экран выключен или сеанс заблокирован?)".into());
    }
    Ok(m)
}

pub fn monitor_count() -> usize {
    sorted().map(|m| m.len()).unwrap_or(0)
}

/// Снимок монитора `index` или всех мониторов, склеенных как на рабочем столе (`None`).
pub fn capture(index: Option<usize>) -> Result<RgbaImage, String> {
    let mons = sorted()?;
    let err = |e: xcap::XCapError| format!("Не удалось сделать снимок: {e}");
    if let Some(i) = index {
        let m = mons.get(i).ok_or("Такого монитора нет")?;
        return m.capture_image().map_err(err);
    }
    if mons.len() == 1 {
        return mons[0].capture_image().map_err(err);
    }
    let mut shots = Vec::new();
    for m in &mons {
        shots.push((m.x().unwrap_or(0), m.y().unwrap_or(0), m.capture_image().map_err(err)?));
    }
    let min_x = shots.iter().map(|s| s.0).min().unwrap_or(0);
    let min_y = shots.iter().map(|s| s.1).min().unwrap_or(0);
    let w = shots.iter().map(|s| (s.0 - min_x) as u32 + s.2.width()).max().unwrap_or(1);
    let h = shots.iter().map(|s| (s.1 - min_y) as u32 + s.2.height()).max().unwrap_or(1);
    let mut canvas = RgbaImage::from_pixel(w, h, image::Rgba([16, 16, 16, 255]));
    for (x, y, img) in &shots {
        imageops::replace(&mut canvas, img, (x - min_x) as i64, (y - min_y) as i64);
    }
    Ok(canvas)
}

/// JPEG для отправки фото: длинная сторона не больше `max_side`, сумма сторон ≤ 10000 (лимит Telegram).
pub fn to_jpeg(img: &RgbaImage, max_side: u32, quality: u8) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let limit = max_side.min(9000);
    let scale = (limit as f64 / w.max(h) as f64).min(9800.0 / (w + h) as f64).min(1.0);
    let rgb = if scale < 1.0 {
        let (nw, nh) = (((w as f64 * scale) as u32).max(1), ((h as f64 * scale) as u32).max(1));
        DynamicImage::ImageRgba8(imageops::resize(img, nw, nh, imageops::FilterType::Triangle)).to_rgb8()
    } else {
        DynamicImage::ImageRgba8(img.clone()).to_rgb8()
    };
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

pub fn to_png(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let rgb = DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    let mut out = Vec::new();
    image::codecs::png::PngEncoder::new(&mut out)
        .write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn capture_and_encode() {
        let img = super::capture(None).expect("снимок");
        let jpg = super::to_jpeg(&img, 2560, 88).expect("jpeg");
        assert!(jpg.len() > 10_000 && jpg.len() < 10 * 1024 * 1024, "размер {}", jpg.len());
        println!("{}x{} → {} КБ, мониторов {}", img.width(), img.height(), jpg.len() / 1024, super::monitor_count());
    }
}
