//! MSISAM header de-masking and page decryption.
//!
//! Behaviour recovered from Money 2005's storage engine `myisam05.dll`
//! (sha256 bea5d4f5…c137) and validated against real files:
//!
//! * Header open (`sub_33BBFFE9`): bytes `0x18..0x98` of page 0 are RC4-masked
//!   with the fixed key `0x6B39DAC7` (`sub_33BBF647` / `sub_33BBF4E4`).
//! * Flags byte at `0x298`: bit 0 must be set; `flags & 6` selects the
//!   CryptoAPI scheme; `flags & 8` offsets the password-check bytes.
//! * Key derivation (`sub_33BBF984`): `CryptCreateHash(CALG_MD5)` over the
//!   40-byte password buffer (20 UTF-16 code units), `CryptDeriveKey(CALG_RC4)`
//!   (128-bit), salted with the 8-byte salt at header `0x72` (`KP_SALT_EX`).
//!   With the Microsoft Enhanced CSP the effective RC4 key is
//!   `MD5(password)[..16] ‖ salt`.
//! * Password check (`sub_33BBF8C6`): decrypt the 4 bytes at
//!   `0x2E9 (+ salt[0] if flags & 8)` with key `digest ‖ salt[..8]` and compare
//!   with `salt[..4]`.
//! * Page decrypt (code at `0x33BA6C5E`): salt becomes
//!   `salt[..4] XOR page_number`, then RC4 over the whole page.
//!   Only pages `1..=14` are encrypted (observed on every file inspected;
//!   matches the open-source Jackcess MSISAM handler).

use crate::error::{Error, Result};
use crate::rc4::rc4;
use md5::{Digest, Md5};

pub(crate) const HEADER_MASK_KEY: [u8; 4] = 0x6B39_DAC7u32.to_le_bytes();
pub(crate) const HEADER_MASK_RANGE: std::ops::Range<usize> = 0x18..0x98;
const FLAGS_OFFSET: usize = 0x298;
const SALT_OFFSET: usize = 0x72;
const CHECK_OFFSET: usize = 0x2E9;
const PASSWORD_BYTES: usize = 40;
pub(crate) const MAX_ENCRYPTED_PAGE: u32 = 14;

/// Decrypts MSISAM pages once the password has been verified.
#[derive(Clone)]
pub(crate) struct PageCodec {
    digest: [u8; 16],
    salt4: [u8; 4],
}

impl PageCodec {
    pub(crate) fn is_encrypted_page(page: u32) -> bool {
        (1..=MAX_ENCRYPTED_PAGE).contains(&page)
    }

    pub(crate) fn decode(&self, page: u32, buf: &mut [u8]) {
        let mut key = [0u8; 20];
        key[..16].copy_from_slice(&self.digest);
        let pn = page.to_le_bytes();
        for i in 0..4 {
            key[16 + i] = self.salt4[i] ^ pn[i];
        }
        rc4(&key, buf);
    }
}

/// Removes the fixed RC4 mask from a copy of the header page.
pub(crate) fn unmask_header(page0: &mut [u8]) {
    rc4(&HEADER_MASK_KEY, &mut page0[HEADER_MASK_RANGE]);
}

fn password_buffer(password: &str) -> [u8; PASSWORD_BYTES] {
    let mut buf = [0u8; PASSWORD_BYTES];
    for (i, unit) in password.encode_utf16().take(PASSWORD_BYTES / 2).enumerate() {
        buf[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    buf
}

fn md5_digest(data: &[u8]) -> [u8; 16] {
    let mut h = Md5::new();
    h.update(data);
    h.finalize().into()
}

/// Result of inspecting the header's encryption metadata.
pub(crate) struct CryptoHeader {
    flags: u8,
    salt: [u8; 8],
    check: [u8; 4],
}

impl CryptoHeader {
    /// `header` must already be unmasked.
    pub(crate) fn parse(header: &[u8]) -> Result<Self> {
        let flags = header[FLAGS_OFFSET];
        let mut salt = [0u8; 8];
        salt.copy_from_slice(&header[SALT_OFFSET..SALT_OFFSET + 8]);
        let off = CHECK_OFFSET + if flags & 8 != 0 { salt[0] as usize } else { 0 };
        let mut check = [0u8; 4];
        check.copy_from_slice(header.get(off..off + 4).ok_or(Error::NotJet)?);
        Ok(CryptoHeader { flags, salt, check })
    }

    pub(crate) fn uses_cryptoapi(&self) -> bool {
        self.flags & 6 != 0
    }

    fn verify(&self, digest: &[u8; 16]) -> bool {
        if self.check == [0; 4] {
            return true; // no password-check bytes stored
        }
        let mut key = [0u8; 24];
        key[..16].copy_from_slice(digest);
        key[16..].copy_from_slice(&self.salt);
        let mut probe = self.check;
        rc4(&key, &mut probe);
        probe == self.salt[..4]
    }

    /// True when the file opens with an empty password.
    pub(crate) fn opens_without_password(&self) -> bool {
        !self.uses_cryptoapi() || self.verify(&md5_digest(&password_buffer("")))
    }

    /// Builds the page codec for the user-supplied password.
    ///
    /// Money passes the password through as typed; Jet-family engines treat it
    /// case-insensitively, so the upper-cased form is accepted as well.
    pub(crate) fn codec(&self, password: Option<&str>) -> Result<Option<PageCodec>> {
        if self.flags & 1 == 0 {
            return Err(Error::UnsupportedEncryption(self.flags));
        }
        if !self.uses_cryptoapi() {
            // Pre-CryptoAPI MSISAM files (older Money versions) are not handled yet.
            return Err(Error::UnsupportedEncryption(self.flags));
        }
        let pw = password.unwrap_or("");
        let mut candidates = vec![pw.to_string()];
        let upper = pw.to_uppercase();
        if upper != pw {
            candidates.push(upper);
        }
        for cand in candidates {
            let digest = md5_digest(&password_buffer(&cand));
            if self.verify(&digest) {
                let mut salt4 = [0u8; 4];
                salt4.copy_from_slice(&self.salt[..4]);
                return Ok(Some(PageCodec { digest, salt4 }));
            }
        }
        Err(if pw.is_empty() { Error::PasswordRequired } else { Error::BadPassword })
    }
}
