// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Шифрование токена бота через Windows DPAPI: расшифровать его может
// только этот пользователь Windows на этом компьютере.

use base64::Engine;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

const ENTROPY: &[u8] = b"PcRemote/MaDi75/token";

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
}

unsafe fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
    LocalFree(out.pbData as _);
    v
}

pub fn protect(plain: &str) -> Result<String, String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    let input = blob(plain.as_bytes());
    let ent = blob(ENTROPY);
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    let ok = unsafe { CryptProtectData(&input, null(), &ent, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
    if ok == 0 {
        return Err("Не удалось зашифровать токен".into());
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(unsafe { take(out) }))
}

pub fn unprotect(enc: &str) -> Option<String> {
    if enc.is_empty() {
        return None;
    }
    let raw = base64::engine::general_purpose::STANDARD.decode(enc).ok()?;
    let input = blob(&raw);
    let ent = blob(ENTROPY);
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    let ok = unsafe {
        CryptUnprotectData(&input, null_mut(), &ent, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
    };
    if ok == 0 {
        return None;
    }
    String::from_utf8(unsafe { take(out) }).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let e = super::protect("123:abc").unwrap();
        assert_ne!(e, "123:abc");
        assert_eq!(super::unprotect(&e).as_deref(), Some("123:abc"));
        assert_eq!(super::unprotect("garbage"), None);
    }
}
