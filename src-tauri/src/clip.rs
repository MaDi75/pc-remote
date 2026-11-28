// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Буфер обмена: прочитать (текст, картинка, файлы) и положить текст или картинку.

use std::path::PathBuf;

pub enum Content {
    Empty,
    Text(String),
    /// PNG, ширина, высота.
    Image(Vec<u8>, u32, u32),
    Files(Vec<PathBuf>),
}

fn board() -> Result<arboard::Clipboard, String> {
    // Буфер может быть ненадолго занят другой программой — пробуем несколько раз.
    let mut last = String::new();
    for _ in 0..5 {
        match arboard::Clipboard::new() {
            Ok(b) => return Ok(b),
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    Err(format!("Буфер обмена занят: {last}"))
}

pub fn get() -> Result<Content, String> {
    let mut b = board()?;
    if let Ok(files) = b.get().file_list() {
        if !files.is_empty() {
            return Ok(Content::Files(files));
        }
    }
    if let Ok(t) = b.get_text() {
        if !t.trim().is_empty() {
            return Ok(Content::Text(t));
        }
    }
    if let Ok(img) = b.get_image() {
        let (w, h) = (img.width as u32, img.height as u32);
        let rgba = image::RgbaImage::from_raw(w, h, img.bytes.into_owned()).ok_or("Картинка в буфере повреждена")?;
        // Прозрачность из буфера Windows часто «ломаная» — отдаём без альфы.
        let rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
        let mut out = std::io::Cursor::new(Vec::new());
        rgb.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        return Ok(Content::Image(out.into_inner(), w, h));
    }
    Ok(Content::Empty)
}

pub fn set_text(text: &str) -> Result<(), String> {
    board()?.set_text(text.to_string()).map_err(|e| format!("Не удалось записать в буфер: {e}"))
}

pub fn set_image_file(path: &std::path::Path) -> Result<(u32, u32), String> {
    let img = image::open(path).map_err(|e| format!("Не удалось открыть картинку: {e}"))?.to_rgba8();
    let (w, h) = img.dimensions();
    board()?
        .set_image(arboard::ImageData { width: w as usize, height: h as usize, bytes: img.into_raw().into() })
        .map_err(|e| format!("Не удалось записать в буфер: {e}"))?;
    Ok((w, h))
}

pub fn clear() -> Result<(), String> {
    board()?.clear().map_err(|e| e.to_string())
}

/// Нажать Ctrl+V в активном окне.
pub fn paste() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_CONTROL};
    std::thread::sleep(std::time::Duration::from_millis(120));
    unsafe {
        keybd_event(VK_CONTROL as u8, 0, 0, 0);
        keybd_event(b'V', 0, 0, 0);
        keybd_event(b'V', 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_CONTROL as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip_text() {
        // Сохраняем то, что было в буфере, чтобы тест не мешал.
        let before = arboard::Clipboard::new().ok().and_then(|mut b| b.get_text().ok());
        super::set_text("PC Remote тест 🙂").unwrap();
        match super::get().unwrap() {
            super::Content::Text(t) => assert_eq!(t, "PC Remote тест 🙂"),
            _ => panic!("ожидался текст"),
        }
        if let Some(t) = before {
            let _ = super::set_text(&t);
        }
    }
}
