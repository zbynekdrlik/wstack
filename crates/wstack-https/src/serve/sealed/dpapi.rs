//! The seal of Windows for the user who runs the program.

use std::io::{Error, ErrorKind, Result};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

#[allow(unsafe_code)] // one call that reads `secret` and fills a buffer of its own
pub fn close(secret: &[u8]) -> Result<Vec<u8>> {
    let (from, mut to) = (blob(secret)?, CRYPT_INTEGER_BLOB::default());
    let no_window = CRYPTPROTECT_UI_FORBIDDEN;
    unsafe { CryptProtectData(&from, None, None, None, None, no_window, &mut to)? };
    Ok(taken(to))
}

#[allow(unsafe_code)] // the same the other way round
pub fn open(sealed: Vec<u8>) -> Result<Vec<u8>> {
    let (from, mut to) = (blob(&sealed)?, CRYPT_INTEGER_BLOB::default());
    let no_window = CRYPTPROTECT_UI_FORBIDDEN;
    unsafe { CryptUnprotectData(&from, None, None, None, None, no_window, &mut to)? };
    Ok(taken(to))
}

/// Windows takes it as something that could be written, but only reads it.
fn blob(data: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
    let long = |_| Error::new(ErrorKind::InvalidInput, "too long for a seal");
    Ok(CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().map_err(long)?,
        pbData: data.as_ptr().cast_mut(),
    })
}

/// Copies what Windows has filled and gives its buffer back.
#[allow(unsafe_code)] // the buffer is as long as it says and is freed once, here
fn taken(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let copy = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(blob.pbData.cast())));
        copy
    }
}
