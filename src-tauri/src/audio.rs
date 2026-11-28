// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Звук: громкость и отключение через Core Audio, медиаклавиши (пауза, следующий трек).

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

fn endpoint() -> Result<IAudioEndpointVolume, String> {
    unsafe {
        // Поток может быть уже инициализирован в другом режиме — это не мешает.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| format!("Звук недоступен: {e}"))?;
        let dev = en
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|_| "Нет устройства вывода звука".to_string())?;
        dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).map_err(|e| format!("Звук недоступен: {e}"))
    }
}

/// (громкость 0–100, звук выключен)
pub fn get() -> Result<(u32, bool), String> {
    let ep = endpoint()?;
    unsafe {
        let v = ep.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())?;
        let m = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        Ok(((v * 100.0).round() as u32, m))
    }
}

pub fn set(percent: i32) -> Result<(u32, bool), String> {
    let ep = endpoint()?;
    let p = percent.clamp(0, 100);
    unsafe {
        ep.SetMasterVolumeLevelScalar(p as f32 / 100.0, std::ptr::null()).map_err(|e| e.to_string())?;
        if p > 0 {
            let _ = ep.SetMute(false, std::ptr::null());
        }
    }
    get()
}

pub fn step(delta: i32) -> Result<(u32, bool), String> {
    let (v, _) = get()?;
    // Шаг кратен 5, чтобы громкость не «гуляла» на 43, 53…
    let target = ((v as i32 + delta) as f32 / 5.0).round() as i32 * 5;
    set(target)
}

pub fn toggle_mute() -> Result<(u32, bool), String> {
    let ep = endpoint()?;
    unsafe {
        let m = ep.GetMute().map_err(|e| e.to_string())?.as_bool();
        ep.SetMute(!m, std::ptr::null()).map_err(|e| e.to_string())?;
    }
    get()
}

#[derive(Clone, Copy)]
pub enum MediaKey {
    PlayPause,
    Next,
    Prev,
}

pub fn media(key: MediaKey) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        keybd_event, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE,
        VK_MEDIA_PREV_TRACK,
    };
    let vk = match key {
        MediaKey::PlayPause => VK_MEDIA_PLAY_PAUSE,
        MediaKey::Next => VK_MEDIA_NEXT_TRACK,
        MediaKey::Prev => VK_MEDIA_PREV_TRACK,
    } as u8;
    unsafe {
        keybd_event(vk, 0, KEYEVENTF_EXTENDEDKEY, 0);
        keybd_event(vk, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, 0);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn read_volume() {
        let (v, m) = super::get().expect("громкость");
        assert!(v <= 100);
        println!("громкость {v}%, без звука: {m}");
    }
}
