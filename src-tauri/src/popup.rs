// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Сообщение на экран ПК: заметное окно поверх всех, которое читает тот, кто сидит за компьютером.

use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_SYSTEMMODAL, MB_TOPMOST,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Показать текст поверх всех окон. Не блокирует бота — окно живёт в своём потоке,
/// пока человек за ПК не нажмёт «ОК».
pub fn show(text: &str, title: &str) {
    let body = wide(text);
    let head = wide(title);
    std::thread::spawn(move || unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            head.as_ptr(),
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND | MB_SYSTEMMODAL,
        );
    });
}
