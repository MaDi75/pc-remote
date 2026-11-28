// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Короткая запись экрана в GIF (без внешних кодеков — всё на чистом Rust).

use std::time::{Duration, Instant};

use image::codecs::gif::{GifEncoder, Repeat};
use image::{imageops, Delay, Frame};

use crate::files;
use crate::screen;

/// Кадров в секунду в готовом GIF.
const FPS: u32 = 4;
/// Ширина кадра не больше этой — чтобы GIF не раздувался.
const MAX_W: u32 = 480;

/// Записать `secs` секунд экрана в GIF. `which` — монитор (None = все склеенные).
pub fn gif(secs: u32, which: Option<usize>) -> Result<Vec<u8>, String> {
    let frames_n = (secs * FPS).clamp(4, 60);
    let interval = Duration::from_millis((1000 / FPS) as u64);
    let mut frames = Vec::with_capacity(frames_n as usize);
    for _ in 0..frames_n {
        let start = Instant::now();
        let img = screen::capture(which)?;
        let (w, h) = (img.width(), img.height());
        let small = if w > MAX_W {
            let nh = (h as f32 * MAX_W as f32 / w as f32).max(1.0) as u32;
            imageops::resize(&img, MAX_W, nh, imageops::FilterType::Triangle)
        } else {
            img
        };
        frames.push(small);
        if let Some(rem) = interval.checked_sub(start.elapsed()) {
            std::thread::sleep(rem);
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, 30);
        enc.set_repeat(Repeat::Infinite).map_err(|e| e.to_string())?;
        for f in frames {
            let delay = Delay::from_numer_denom_ms(1000 / FPS, 1);
            enc.encode_frame(Frame::from_parts(f, 0, 0, delay)).map_err(|e| e.to_string())?;
        }
    }
    if out.len() as u64 > files::SEND_LIMIT {
        return Err(format!("Запись получилась {} — больше 50 МБ. Сделай короче.", files::size(out.len() as u64)));
    }
    Ok(out)
}
