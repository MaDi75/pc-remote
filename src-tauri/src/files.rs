// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Файлы: обзор дисков и папок, сохранение присланного, архив папки, корзина, выбор папки.

use std::fs;
use std::io::Write;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::util;

/// Больше Telegram не даст боту отправить.
pub const SEND_LIMIT: u64 = 50 * 1024 * 1024;
/// Больше Telegram не даст боту скачать (без своего сервера Bot API).
pub const RECEIVE_LIMIT: u64 = 20 * 1024 * 1024;

#[derive(Clone, Copy)]
pub enum Known {
    Desktop,
    Downloads,
    Documents,
    Pictures,
}

/// Настоящий путь к системной папке (учитывает перенос, например «Загрузки» на диск D).
pub fn known_folder(k: Known) -> PathBuf {
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, SHGetKnownFolderPath,
    };
    let id = match k {
        Known::Desktop => &FOLDERID_Desktop,
        Known::Downloads => &FOLDERID_Downloads,
        Known::Documents => &FOLDERID_Documents,
        Known::Pictures => &FOLDERID_Pictures,
    };
    unsafe {
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        if SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p) == 0 && !p.is_null() {
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            windows::Win32::System::Com::CoTaskMemFree(Some(p as _));
            return PathBuf::from(s);
        }
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
    home.join(match k {
        Known::Desktop => "Desktop",
        Known::Downloads => "Downloads",
        Known::Documents => "Documents",
        Known::Pictures => "Pictures",
    })
}

#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: i64,
}

fn mtime(m: &fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Скрытые и системные файлы (desktop.ini, $RECYCLE.BIN…) не показываем.
fn is_hidden(m: &fs::Metadata) -> bool {
    m.file_attributes() & 0x6 != 0
}

pub fn item(path: &Path) -> Option<Item> {
    let m = fs::metadata(path).ok()?;
    Some(Item {
        path: path.to_path_buf(),
        name: display_name(path),
        is_dir: m.is_dir(),
        size: if m.is_dir() { 0 } else { m.len() },
        modified: mtime(&m),
    })
}

/// «report.pdf», а для корня диска — «D:».
pub fn display_name(p: &Path) -> String {
    match p.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => p.to_string_lossy().trim_end_matches('\\').to_string(),
    }
}

/// Содержимое папки: сначала папки по алфавиту, потом файлы — новые сверху.
pub fn list_dir(dir: &Path) -> Result<Vec<Item>, String> {
    let rd = fs::read_dir(dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => "Нет доступа к этой папке".to_string(),
        std::io::ErrorKind::NotFound => "Папка не найдена".to_string(),
        _ => format!("Не удалось открыть папку: {e}"),
    })?;
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for e in rd.flatten() {
        let Ok(m) = e.metadata() else { continue };
        if is_hidden(&m) {
            continue;
        }
        let it = Item {
            path: e.path(),
            name: e.file_name().to_string_lossy().into_owned(),
            is_dir: m.is_dir(),
            size: if m.is_dir() { 0 } else { m.len() },
            modified: mtime(&m),
        };
        if it.is_dir { dirs.push(it) } else { files.push(it) }
    }
    dirs.sort_by_key(|a| a.name.to_lowercase());
    files.sort_by(|a, b| b.modified.cmp(&a.modified));
    dirs.extend(files);
    Ok(dirs)
}

/// Свежие файлы из «Загрузок» и с рабочего стола (вглубь до 3 уровней).
pub fn recent(limit: usize) -> Vec<Item> {
    fn walk(dir: &Path, depth: u32, budget: &mut u32, out: &mut Vec<Item>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let Ok(m) = e.metadata() else { continue };
            if is_hidden(&m) {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if m.is_dir() {
                if depth > 0 {
                    walk(&e.path(), depth - 1, budget, out);
                }
            } else if !name.starts_with("~$") && !name.ends_with(".tmp") && !name.ends_with(".crdownload") {
                out.push(Item { path: e.path(), name, is_dir: false, size: m.len(), modified: mtime(&m) });
            }
        }
    }
    let mut out = Vec::new();
    let mut budget = 20_000;
    let mut roots = vec![known_folder(Known::Downloads), known_folder(Known::Desktop)];
    roots.dedup();
    for r in roots {
        walk(&r, 3, &mut budget, &mut out);
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified));
    out.dedup_by(|a, b| a.path == b.path);
    out.truncate(limit);
    out
}

/// Имя без запрещённых в Windows символов.
pub fn sanitize(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
        .collect();
    s = s.trim().trim_end_matches('.').to_string();
    if s.is_empty() {
        s = "file".into();
    }
    // Зарезервированные имена: CON, NUL, COM1…
    let stem = s.split('.').next().unwrap_or("").to_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()))
    {
        s = format!("_{s}");
    }
    if s.chars().count() > 150 {
        let (base, ext) = split_ext(&s);
        s = base.chars().take(140).collect::<String>() + &ext;
    }
    s
}

fn split_ext(name: &str) -> (String, String) {
    match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 10 => (name[..i].to_string(), name[i..].to_string()),
        _ => (name.to_string(), String::new()),
    }
}

/// Сохранить байты в папку, не затирая существующие файлы: «photo.jpg» → «photo (2).jpg».
pub fn save_unique(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку {}: {e}", dir.display()))?;
    let name = sanitize(name);
    let (base, ext) = split_ext(&name);
    for n in 1..10_000 {
        let candidate = if n == 1 { dir.join(&name) } else { dir.join(format!("{base} ({n}){ext}")) };
        // create_new — атомарно: два одновременно присланных файла не займут одно имя.
        match fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(mut f) => {
                if let Err(e) = f.write_all(bytes) {
                    drop(f);
                    let _ = fs::remove_file(&candidate);
                    return Err(format!("Не удалось записать файл: {e}"));
                }
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Не удалось сохранить файл: {e}")),
        }
    }
    Err("Слишком много файлов с таким именем".into())
}

pub fn read_for_send(path: &Path) -> Result<Vec<u8>, String> {
    let m = fs::metadata(path).map_err(|_| "Файл не найден — возможно, его уже удалили".to_string())?;
    if m.len() > SEND_LIMIT {
        return Err(format!(
            "Файл весит {} — Telegram разрешает ботам отправлять до 50 МБ",
            size(m.len())
        ));
    }
    if m.len() == 0 {
        return Err("Файл пустой — Telegram не принимает пустые файлы".into());
    }
    fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => "Файл занят другой программой или нет доступа".to_string(),
        _ => format!("Не удалось прочитать файл: {e}"),
    })
}

/// Папка → ZIP в памяти. Ограничения, чтобы не упаковывать полдиска.
pub fn zip_dir(dir: &Path) -> Result<(Vec<u8>, usize), String> {
    const MAX_RAW: u64 = 300 * 1024 * 1024;
    const MAX_FILES: usize = 5000;
    let mut list = Vec::new();
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                total += m.len();
                list.push(e.path());
                if total > MAX_RAW || list.len() > MAX_FILES {
                    return Err("Папка слишком большая для отправки (больше 50 МБ даже в архиве)".into());
                }
            }
        }
    }
    if list.is_empty() {
        return Err("В папке нет файлов".into());
    }
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(false);
    let mut packed = 0usize;
    for p in &list {
        let rel = p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
        let Ok(bytes) = fs::read(p) else { continue };
        zw.start_file(rel, opts).map_err(|e| e.to_string())?;
        zw.write_all(&bytes).map_err(|e| e.to_string())?;
        packed += 1;
        if zw.get_ref().is_some_and(|c| c.get_ref().len() as u64 > SEND_LIMIT) {
            return Err("Архив получается больше 50 МБ — Telegram не даст его отправить".into());
        }
    }
    let out = zw.finish().map_err(|e| e.to_string())?.into_inner();
    if out.len() as u64 > SEND_LIMIT {
        return Err(format!("Архив весит {} — это больше 50 МБ", size(out.len() as u64)));
    }
    Ok((out, packed))
}

/// Удалить в корзину (можно восстановить).
pub fn recycle(path: &Path) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
    };
    if !path.exists() {
        return Err("Файл уже удалён".into());
    }
    let mut from: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().collect();
    from.extend([0, 0]);
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16;
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 || op.fAnyOperationsAborted != 0 || path.exists() {
        return Err("Не удалось удалить — файл открыт в другой программе?".into());
    }
    Ok(())
}

/// Открыть проводник с выделенным файлом.
pub fn reveal(path: &Path) {
    let mut arg = std::ffi::OsString::from("/select,\"");
    arg.push(path.as_os_str());
    arg.push("\"");
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer.exe").raw_arg(arg).spawn();
}

/// Открыть файл программой по умолчанию.
pub fn open(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("Файл не найден".into());
    }
    util::open(&path.to_string_lossy());
    Ok(())
}

pub fn is_image(name: &str) -> bool {
    let n = name.to_lowercase();
    [".jpg", ".jpeg", ".png"].iter().any(|e| n.ends_with(e))
}

pub fn is_program(name: &str) -> bool {
    let n = name.to_lowercase();
    [".exe", ".msi", ".bat", ".cmd", ".ps1", ".vbs", ".js", ".lnk", ".scr", ".reg"].iter().any(|e| n.ends_with(e))
}

pub fn icon(it: &Item) -> &'static str {
    if it.is_dir {
        return "📁";
    }
    let n = it.name.to_lowercase();
    let ext = n.rsplit('.').next().unwrap_or("");
    match ext {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "svg" | "ico" => "🖼",
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" => "🎬",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" => "🎵",
        "zip" | "rar" | "7z" | "tar" | "gz" => "📦",
        "exe" | "msi" | "bat" | "cmd" | "ps1" => "⚙",
        "pdf" => "📕",
        "doc" | "docx" | "txt" | "rtf" | "odt" | "md" => "📝",
        "xls" | "xlsx" | "csv" => "📊",
        "ppt" | "pptx" => "📽",
        _ => "📄",
    }
}

pub fn mime(name: &str) -> &'static str {
    let n = name.to_lowercase();
    match n.rsplit('.').next().unwrap_or("") {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" | "log" | "md" => "text/plain",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

/// «512 Б», «12 КБ», «3,4 МБ», «1,2 ГБ».
pub fn size(b: u64) -> String {
    const K: f64 = 1024.0;
    let f = b as f64;
    let (v, unit) = if f < K {
        return format!("{b} Б");
    } else if f < K * K {
        (f / K, "КБ")
    } else if f < K * K * K {
        (f / K / K, "МБ")
    } else {
        (f / K / K / K, "ГБ")
    };
    let s = if v >= 100.0 { format!("{v:.0}") } else { format!("{v:.1}").replace('.', ",") };
    format!("{} {unit}", s.trim_end_matches(",0"))
}

/// Похоже ли сообщение на путь: «D:\загрузки», «"C:\Program Files"».
pub fn parse_path(text: &str) -> Option<PathBuf> {
    let t = text.trim().trim_matches('"').trim();
    let b = t.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/') {
        let mut s = t.replace('/', "\\");
        if s.len() == 2 {
            s.push('\\');
        }
        return Some(PathBuf::from(s));
    }
    None
}

/// Системный диалог выбора папки.
pub fn pick_folder(start: &Path) -> Option<PathBuf> {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
        SIGDN_FILESYSPATH,
    };
    // Диалогу нужен поток в однопоточном COM-режиме — заводим отдельный.
    let start = start.to_path_buf();
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = d.GetOptions().ok()?;
        d.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = d.SetTitle(&HSTRING::from("Куда сохранять файлы из Telegram"));
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start.as_os_str()), None) {
            let _ = d.SetFolder(&item);
        }
        d.Show(None).ok()?;
        let r = d.GetResult().ok()?;
        let p: PWSTR = r.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    })
    .join()
    .ok()
    .flatten()
}

/// Системный диалог выбора файла (для кнопок быстрого запуска).
pub fn pick_file() -> Option<PathBuf> {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NODEREFERENCELINKS, SIGDN_FILESYSPATH};
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = d.GetOptions().ok()?;
        // NODEREFERENCELINKS: ярлык .lnk сохраняется как есть, иначе теряются его аргументы
        d.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_NODEREFERENCELINKS).ok()?;
        let _ = d.SetTitle(&HSTRING::from("Выбери программу или файл для быстрого запуска"));
        d.Show(None).ok()?;
        let r = d.GetResult().ok()?;
        let p: PWSTR = r.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    })
    .join()
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(sanitize("a/b:c?.txt"), "a_b_c_.txt");
        assert_eq!(sanitize("CON.txt"), "_CON.txt");
        assert_eq!(sanitize("  ..  "), "file");
        assert_eq!(size(512), "512 Б");
        assert_eq!(size(1536), "1,5 КБ");
        assert_eq!(size(10 * 1024 * 1024), "10 МБ");
    }
    #[test]
    fn paths() {
        assert_eq!(parse_path("d:"), Some(PathBuf::from("d:\\")));
        assert_eq!(parse_path("\"C:/Program Files\""), Some(PathBuf::from("C:\\Program Files")));
        assert_eq!(parse_path("привет"), None);
    }
    #[test]
    fn unique_and_zip() {
        let dir = std::env::temp_dir().join(format!("pcr-test-{}", rand::random::<u32>()));
        let a = save_unique(&dir, "x.txt", b"hello").unwrap();
        let b = save_unique(&dir, "x.txt", b"world").unwrap();
        assert_eq!(a.file_name().unwrap(), "x.txt");
        assert_eq!(b.file_name().unwrap(), "x (2).txt");
        let (zip, n) = zip_dir(&dir).unwrap();
        assert_eq!(n, 2);
        assert!(zip.starts_with(b"PK"));
        let _ = recent(5);
        let _ = fs::remove_dir_all(&dir);
    }
}
