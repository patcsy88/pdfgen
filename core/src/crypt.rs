//! Encryption of the file: the standard security handler of ISO 32000-2 (PDF 2.0) section 7.6, revision 6, with
//! AES-256 in CBC mode (crypt filter `AESV3`). Design and what is not supported: `docs/design/encryption.md`.
//!
//! The public items are [`Encryption`], [`EncryptionLevel`] and [`Permissions`], set with
//! `Document::set_encryption`. [`Crypt`] is what `render` hands to the file writer: it holds the file encryption
//! key, builds the `/Encrypt` dictionary, and encrypts the strings and streams of every object it is given.
//!
//! The ciphers and hashes are the RustCrypto crates `aes`, `cbc` and `sha2`; this module only arranges them as the
//! standard says. All randomness (the file key, the salts, the 4 random bytes of `/Perms` and the IV of every string
//! and stream) comes from a caller-supplied source, so a test can pin it.

use crate::Error;
use aes::cipher::block_padding::{NoPadding, Pkcs7};
use aes::cipher::{BlockEncrypt, BlockEncryptMut, InnerIvInit, KeyInit, KeyIvInit};
use aes::{Aes128, Aes256};
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::fmt;
use std::ops::BitOr;

/// Most bytes of a password: the standard hashes at most 127 bytes of the UTF-8 form.
pub const MAX_PASSWORD_BYTES: usize = 127;

/// How the file is encrypted, as set by `pdfgen_doc_set_encryption` in the C ABI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EncryptionLevel {
    /// AES-256 in CBC mode, standard security handler revision 6 (PDF 2.0): `/V 5 /R 6`, crypt filter `AESV3`.
    Aes256,
}

/// What a reader that opened the file with the user password may do. The values are the bits of
/// `PDFGEN_PERM_*` in the C ABI; each maps to a bit of the `/P` entry (the comment says which, counting from 1).
///
/// A reader that opens the file with the owner password may do everything whatever these are.
///
/// [`Permissions::ACCESSIBILITY`] has no effect: PDF 2.0 deprecates bit 10 and requires a writer to set it, so
/// every file grants it. A value with and without it gives the same file, and is restricted or not by the other
/// seven flags alone.
///
/// ```
/// # use pdfgen_core::Permissions;
/// let p = Permissions::PRINT | Permissions::ACCESSIBILITY;
/// assert!(p.contains(Permissions::PRINT) && !p.contains(Permissions::COPY));
/// assert_eq!(p.bits(), 33);
/// assert_eq!(Permissions::ALL.bits(), 255);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Permissions(u8);

impl Permissions {
    /// Nothing is allowed.
    pub const NONE: Permissions = Permissions(0);
    /// Print (`/P` bit 3).
    pub const PRINT: Permissions = Permissions(1);
    /// Change the content (bit 4).
    pub const MODIFY: Permissions = Permissions(2);
    /// Copy or extract text and graphics (bit 5).
    pub const COPY: Permissions = Permissions(4);
    /// Add or change annotations (bit 6).
    pub const ANNOTATE: Permissions = Permissions(8);
    /// Fill in form fields (bit 9).
    pub const FILL_FORMS: Permissions = Permissions(16);
    /// Extract text and graphics for accessibility (bit 10). **Always granted, so this flag changes nothing**: ISO
    /// 32000-2 Table 22 deprecates the bit and requires it set. It is kept so that the value of `ALL` (255) and
    /// of every other flag is the one the C ABI has had from the start.
    pub const ACCESSIBILITY: Permissions = Permissions(32);
    /// Insert, rotate or delete pages and make bookmarks and thumbnails (bit 11).
    pub const ASSEMBLE: Permissions = Permissions(64);
    /// Print a faithful, high-quality copy (bit 12; of use with [`Permissions::PRINT`]).
    pub const PRINT_HQ: Permissions = Permissions(128);
    /// Everything is allowed.
    pub const ALL: Permissions = Permissions(255);

    /// The flags as a number: the `PDFGEN_PERM_*` values added.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// The flags of `bits`, a sum of the `PDFGEN_PERM_*` values. All 8 bits are flags, so any byte is valid.
    pub const fn from_bits(bits: u8) -> Permissions {
        Permissions(bits)
    }

    /// Whether every flag of `other` is set in `self`.
    pub const fn contains(self, other: Permissions) -> bool {
        self.0 & other.0 == other.0
    }

    /// The flags set in either.
    pub const fn union(self, other: Permissions) -> Permissions {
        Permissions(self.0 | other.0)
    }

    /// Whether any right is withheld. [`Permissions::ACCESSIBILITY`] is always granted, so it does not count:
    /// all the other flags (223) are not restricted.
    pub(crate) const fn is_restricted(self) -> bool {
        self.0 | Self::ACCESSIBILITY.0 != Self::ALL.0
    }

    /// The 32-bit `/P` value (ISO 32000-2 Table 22): bits 1 and 2 are clear, bits 7, 8, 10 and 13 to 32 are always
    /// set (bit 10 because PDF 2.0 requires it, whatever [`Permissions::ACCESSIBILITY`] says), and each other flag is
    /// at its bit. `ALL` is -4, the value other writers use for "everything".
    fn p_value(self) -> i32 {
        let bits = u32::from(self.0);
        (0xFFFF_F2C0 | ((bits & 0x0F) << 2) | ((bits & 0xF0) << 4)) as i32
    }
}

impl BitOr for Permissions {
    type Output = Permissions;

    fn bitor(self, rhs: Permissions) -> Permissions {
        self.union(rhs)
    }
}

/// The passwords and permissions of an encrypted file, set with `Document::set_encryption`. The file is encrypted
/// with AES-256 ([`EncryptionLevel::Aes256`]).
///
/// A reader opens the file with either password. The **user password** opens it with the [`permissions`]
/// below; the **owner password** opens it with every right. An empty user password lets anyone open the file (the
/// restrictions still apply). An empty owner password means "the same as the user password". Passwords are UTF-8 of
/// at most [`MAX_PASSWORD_BYTES`] bytes with no control character, taken as they are: full SASLprep normalisation
/// is not implemented, so use printable ASCII for a password that must open in every reader.
///
/// Let the *effective owner* be `owner_password`, or `user_password` if that is empty. `Document::set_encryption`
/// refuses, with [`Error::BadEncryption`] and the old settings kept, a configuration that protects nothing:
/// - a password over [`MAX_PASSWORD_BYTES`] bytes;
/// - a password with a control character (C0, DEL or C1, NUL included): SASLprep forbids them, so a strict reader
///   could never reproduce the password;
/// - an empty user password with permissions that are not restricted: anyone opens the file with every right (this
///   includes both passwords empty);
/// - restricted permissions with an effective owner equal to the user password (this includes both empty): whoever
///   opens the file as the user is also the owner, so the restrictions bind nobody.
///
/// "Restricted" ignores [`Permissions::ACCESSIBILITY`], which is always granted. An empty user password with a
/// different, non-empty owner password and restricted permissions is valid: a file anyone can open but only the
/// owner can change or copy.
///
/// `Encryption` is `non_exhaustive`: build it with [`Encryption::new`]. Its `Debug` output does not show the
/// passwords.
///
/// ```
/// # use pdfgen_core::{Document, Encryption, Font, Permissions};
/// let mut doc = Document::new();
/// doc.add_text("Confidential", Font::Helvetica, 12.0);
/// doc.set_encryption(Some(Encryption::new("open sesame", "owner secret", Permissions::PRINT | Permissions::ACCESSIBILITY))).unwrap();
/// let pdf = doc.render().unwrap();
/// assert!(pdf.windows(8).any(|w| w == b"/Encrypt"));
/// ```
///
/// [`permissions`]: Encryption::permissions
#[derive(Clone)]
#[non_exhaustive]
pub struct Encryption {
    /// Opens the file with `permissions`. Empty lets anyone open it, which needs restricted permissions and a
    /// different, non-empty owner password.
    pub user_password: String,
    /// Opens the file with every right. Empty means the same as `user_password`.
    pub owner_password: String,
    /// What the user password allows.
    pub permissions: Permissions,
}

impl Encryption {
    pub fn new(user_password: impl Into<String>, owner_password: impl Into<String>, permissions: Permissions) -> Encryption {
        Encryption { user_password: user_password.into(), owner_password: owner_password.into(), permissions }
    }

    /// The way the file is encrypted.
    pub fn level(&self) -> EncryptionLevel {
        EncryptionLevel::Aes256
    }

    /// The owner password the file is keyed with: `owner_password`, or the user password if that is empty.
    fn effective_owner(&self) -> &str {
        if self.owner_password.is_empty() {
            &self.user_password
        } else {
            &self.owner_password
        }
    }

    /// Fails with [`Error::BadEncryption`] unless the passwords and permissions describe a file that protects
    /// something. The messages say which rule and why, and never hold a password.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let bad = |m: String| Err(Error::BadEncryption(m));
        for (what, pw) in [("user", &self.user_password), ("owner", &self.owner_password)] {
            if pw.len() > MAX_PASSWORD_BYTES {
                return bad(format!("the {what} password is {} bytes; the longest allowed is {MAX_PASSWORD_BYTES}", pw.len()));
            }
            if pw.chars().any(char::is_control) {
                return bad(format!(
                    "the {what} password has a control character (NUL, C0, DEL or C1); SASLprep forbids them, so a strict reader could never reproduce the password"
                ));
            }
        }
        let restricted = self.permissions.is_restricted();
        if self.user_password.is_empty() && !restricted {
            return bad(
                "the user password is empty and the permissions are not restricted: anyone could open the file with every right, so encryption would protect nothing; set a user password, or restrict the permissions and set an owner password"
                    .into(),
            );
        }
        if restricted && self.effective_owner() == self.user_password {
            let owner = if self.owner_password.is_empty() { "empty, so it is the user password" } else { "the same as the user password" };
            return bad(format!(
                "the permissions are restricted but the owner password is {owner}: whoever opens the file as the user is also the owner, so the restrictions bind nobody; set an owner password that differs from the user password"
            ));
        }
        Ok(())
    }
}

impl fmt::Debug for Encryption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = |p: &str| if p.is_empty() { "empty" } else { "set" };
        f.debug_struct("Encryption")
            .field("user_password", &state(&self.user_password))
            .field("owner_password", &state(&self.owner_password))
            .field("permissions", &self.permissions)
            .finish()
    }
}

/// The entries of the `/Encrypt` dictionary that depend on the passwords and the file key.
struct Entries {
    u: [u8; 48],
    ue: [u8; 32],
    o: [u8; 48],
    oe: [u8; 32],
    perms: [u8; 16],
}

/// The state `Writer` needs to encrypt a file: the cipher keyed with the file encryption key, the source of random
/// bytes and the `/Encrypt` dictionary.
pub(crate) struct Crypt<'e> {
    cipher: Aes256,
    entropy: &'e mut dyn FnMut(&mut [u8]),
    /// The ciphertext of the string being written, kept to reuse its allocation.
    scratch: Vec<u8>,
    dictionary: String,
}

impl<'e> Crypt<'e> {
    /// Draws the file key and the salts from `entropy` (in that order), and derives everything that goes into the
    /// `/Encrypt` dictionary. `enc` must have passed [`Encryption::check`].
    pub(crate) fn new(enc: &Encryption, entropy: &'e mut dyn FnMut(&mut [u8])) -> Crypt<'e> {
        let mut key = [0u8; 32];
        entropy(&mut key);
        let e = entries(enc, &key, entropy);
        let hex = |b: &[u8]| {
            let mut s = String::with_capacity(2 * b.len());
            push_hex(&mut s, b);
            s
        };
        let dictionary = format!(
            "<< /Filter /Standard /V 5 /R 6 /Length 256 /P {} /EncryptMetadata true \
             /CF << /StdCF << /AuthEvent /DocOpen /CFM /AESV3 /Length 32 >> >> /StmF /StdCF /StrF /StdCF \
             /O <{}> /OE <{}> /U <{}> /UE <{}> /Perms <{}> >>",
            enc.permissions.p_value(),
            hex(&e.o),
            hex(&e.oe),
            hex(&e.u),
            hex(&e.ue),
            hex(&e.perms),
        );
        let cipher = Aes256::new_from_slice(&key).expect("the file key is 32 bytes");
        Crypt { cipher, entropy, scratch: Vec::new(), dictionary }
    }

    /// The body of the `/Encrypt` dictionary object. It is written as it is: its strings are not encrypted.
    pub(crate) fn dictionary(&self) -> &[u8] {
        self.dictionary.as_bytes()
    }

    /// Appends a fresh random 16-byte IV and `data` encrypted with it (AES-256 CBC, PKCS#7 padding) to `out`: the
    /// form of every encrypted string and stream. That is [`encrypted_len`]`(data.len())` bytes.
    pub(crate) fn encrypt_into(&mut self, out: &mut Vec<u8>, data: &[u8]) {
        let mut iv = [0u8; 16];
        (self.entropy)(&mut iv);
        out.extend_from_slice(&iv);
        let at = out.len();
        out.extend_from_slice(data);
        out.resize(at + (data.len() / 16 + 1) * 16, 0);
        let enc = cbc::Encryptor::<Aes256>::inner_iv_slice_init(self.cipher.clone(), &iv).expect("an IV of 16 bytes");
        enc.encrypt_padded_mut::<Pkcs7>(&mut out[at..], data.len()).expect("the buffer has room for the padding");
    }

    /// `body`, an object body or the dictionary of a stream, with every string replaced by its encrypted form (a hex
    /// string). Names, numbers, arrays and dictionaries are copied as they are.
    ///
    /// For a stream's dictionary `length` is the encrypted length of its data, written in place of the integer after
    /// `/Length` in the outer dictionary. The writer put the plain length there; the encrypted data is longer.
    ///
    /// Every body is written by this crate, so a string that does not end is a bug, not an input: it panics.
    pub(crate) fn strings(&mut self, body: Vec<u8>, length: Option<usize>) -> Vec<u8> {
        let mut out = Vec::with_capacity(body.len() + 64);
        let mut plain = Vec::new();
        let (mut at, mut depth, mut length_done) = (0, 0usize, false);
        while let Some(off) = body[at..].iter().position(|b| matches!(b, b'(' | b'<' | b'>' | b'/')) {
            out.extend_from_slice(&body[at..at + off]);
            at += off;
            match body[at] {
                b'(' => {
                    at = literal(&body, at, &mut plain);
                    self.put_string(&mut out, &plain);
                }
                b'<' if body.get(at + 1) == Some(&b'<') => {
                    depth += 1;
                    out.extend_from_slice(b"<<");
                    at += 2;
                }
                b'<' => {
                    at = hex_string(&body, at, &mut plain);
                    self.put_string(&mut out, &plain);
                }
                b'>' => {
                    // Outside a hex string a `>` is half of the `>>` that closes a dictionary.
                    assert_eq!(body.get(at + 1), Some(&b'>'), "a `>` outside a hex string is half of `>>`");
                    depth = depth.saturating_sub(1);
                    out.extend_from_slice(b">>");
                    at += 2;
                }
                _ => {
                    let end = at + 1 + body[at + 1..].iter().position(|&b| is_delimiter_or_space(b)).unwrap_or(body.len() - at - 1);
                    out.extend_from_slice(&body[at..end]);
                    let is_length = &body[at + 1..end] == b"Length";
                    at = end;
                    if let (true, true, Some(n)) = (is_length, depth == 1, length) {
                        // The integer after /Length: copy the space, drop the plain length, write the encrypted one.
                        let digits = body[at..].iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(0);
                        out.extend_from_slice(&body[at..at + digits]);
                        at += digits;
                        let len = body[at..].iter().take_while(|b| b.is_ascii_digit()).count();
                        assert!(len > 0 && !length_done, "a stream dictionary holds one direct /Length");
                        out.extend_from_slice(n.to_string().as_bytes());
                        at += len;
                        length_done = true;
                    }
                }
            }
        }
        out.extend_from_slice(&body[at..]);
        assert!(length.is_none() || length_done, "a stream dictionary has a /Length");
        out
    }

    /// Writes `plain`, encrypted, as a hex string.
    fn put_string(&mut self, out: &mut Vec<u8>, plain: &[u8]) {
        let mut ct = std::mem::take(&mut self.scratch);
        ct.clear();
        self.encrypt_into(&mut ct, plain);
        out.push(b'<');
        let mut hex = String::with_capacity(2 * ct.len());
        push_hex(&mut hex, &ct);
        out.extend_from_slice(hex.as_bytes());
        out.push(b'>');
        self.scratch = ct;
    }
}

/// Length of IV plus `n` bytes encrypted with PKCS#7 padding (a whole block is added when `n` is a multiple of 16).
pub(crate) fn encrypted_len(n: usize) -> usize {
    16 + (n / 16 + 1) * 16
}

fn push_hex(out: &mut String, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    for &b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 15)]));
    }
}

/// White space and delimiters end a name (ISO 32000-2 7.2.3).
fn is_delimiter_or_space(b: u8) -> bool {
    b.is_ascii_whitespace() || b == 0 || matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Decodes the literal string whose `(` is `body[at]` into `out` and returns the index after its `)`. Handles the
/// escapes `\n \r \t \b \f \( \) \\` and `\ddd`, a backslash before a line break (a continuation), balanced
/// parentheses, and a bare line break (read as LF, 7.3.4.2).
fn literal(body: &[u8], at: usize, out: &mut Vec<u8>) -> usize {
    out.clear();
    let (mut depth, mut i) = (1usize, at + 1);
    while let Some(&c) = body.get(i) {
        i += 1;
        match c {
            b'\\' => {
                let e = *body.get(i).expect("a literal string does not end in a backslash");
                i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'0'..=b'7' => {
                        let mut v = u32::from(e - b'0');
                        for _ in 0..2 {
                            match body.get(i) {
                                Some(&d @ b'0'..=b'7') => {
                                    v = v * 8 + u32::from(d - b'0');
                                    i += 1;
                                }
                                _ => break,
                            }
                        }
                        // Overflow past a byte is ignored (7.3.4.2).
                        out.push(v as u8);
                    }
                    b'\r' => {
                        if body.get(i) == Some(&b'\n') {
                            i += 1;
                        }
                    }
                    b'\n' => {}
                    other => out.push(other),
                }
            }
            b'(' => {
                depth += 1;
                out.push(c);
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
                out.push(c);
            }
            b'\r' => {
                if body.get(i) == Some(&b'\n') {
                    i += 1;
                }
                out.push(b'\n');
            }
            _ => out.push(c),
        }
    }
    panic!("a literal string in an object body does not end");
}

/// Decodes the hex string whose `<` is `body[at]` into `out` and returns the index after its `>`. White space is
/// skipped and a last odd digit is taken as followed by 0 (7.3.4.3).
fn hex_string(body: &[u8], at: usize, out: &mut Vec<u8>) -> usize {
    out.clear();
    let (mut i, mut high) = (at + 1, None);
    loop {
        let c = *body.get(i).expect("a hex string in an object body does not end");
        i += 1;
        if c == b'>' {
            break;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        let d = (c as char).to_digit(16).expect("a hex string holds hex digits") as u8;
        match high.take() {
            Some(h) => out.push(h << 4 | d),
            None => high = Some(d),
        }
    }
    if let Some(h) = high {
        out.push(h << 4);
    }
    i
}

/// Algorithms 8 and 9 (`/U`, `/UE`, `/O`, `/OE`) and 10 (`/Perms`) of ISO 32000-2 7.6.4.4, for the file key `key`.
fn entries(enc: &Encryption, key: &[u8; 32], entropy: &mut dyn FnMut(&mut [u8])) -> Entries {
    let mut salts = [0u8; 16];

    // The user password: a validation salt and a key salt, 8 bytes each.
    entropy(&mut salts);
    let (validation, key_salt) = salts.split_at(8);
    let user = enc.user_password.as_bytes();
    let mut u = [0u8; 48];
    u[..32].copy_from_slice(&hash(user, validation, &[]));
    u[32..].copy_from_slice(&salts);
    let ue = wrap_key(&hash(user, key_salt, &[]), key);

    // The owner password: the same, with the 48 bytes of /U added to every hash.
    entropy(&mut salts);
    let (validation, key_salt) = salts.split_at(8);
    let owner = enc.effective_owner().as_bytes();
    let mut o = [0u8; 48];
    o[..32].copy_from_slice(&hash(owner, validation, &u));
    o[32..].copy_from_slice(&salts);
    let oe = wrap_key(&hash(owner, key_salt, &u), key);

    // Algorithm 10: /P as 4 bytes low order first, 0xFFFFFFFF, `T` (the metadata is encrypted), `adb`, 4 random
    // bytes; encrypted as one block with the file key (AES-256 ECB).
    let mut perms = [0u8; 16];
    perms[..4].copy_from_slice(&enc.permissions.p_value().to_le_bytes());
    perms[4..8].fill(0xFF);
    perms[8] = b'T';
    perms[9..12].copy_from_slice(b"adb");
    entropy(&mut perms[12..]);
    let ecb = Aes256::new_from_slice(key).expect("the file key is 32 bytes");
    let mut block = aes::Block::clone_from_slice(&perms);
    ecb.encrypt_block(&mut block);
    perms.copy_from_slice(&block);

    Entries { u, ue, o, oe, perms }
}

/// `/UE` and `/OE`: the file key encrypted with `intermediate` (AES-256 CBC, zero IV, no padding).
fn wrap_key(intermediate: &[u8; 32], key: &[u8; 32]) -> [u8; 32] {
    let mut out = *key;
    cbc::Encryptor::<Aes256>::new_from_slices(intermediate, &[0u8; 16])
        .expect("a 32-byte key and a 16-byte IV")
        .encrypt_padded_mut::<NoPadding>(&mut out, 32)
        .expect("32 bytes are whole blocks");
    out
}

/// Algorithm 2.B (revision 6 hash) of ISO 32000-2 7.6.4.3.4: the hash of `password`, `salt` and `udata` (empty for
/// the user password, the 48 bytes of `/U` for the owner password). At least 64 rounds of AES-128 CBC over 64 copies
/// of the input followed by a SHA-256, SHA-384 or SHA-512 chosen by the ciphertext, then more rounds until the last
/// byte of the ciphertext is no greater than the round number less 32.
fn hash(password: &[u8], salt: &[u8], udata: &[u8]) -> [u8; 32] {
    let mut k: Vec<u8> = Sha256::new().chain_update(password).chain_update(salt).chain_update(udata).finalize().to_vec();
    let mut round = 0usize;
    let mut k1 = Vec::new();
    loop {
        k1.clear();
        for _ in 0..64 {
            k1.extend_from_slice(password);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(udata);
        }
        // The key and IV are the first 32 bytes of K: AES-128 takes the first 16 as the key, the next 16 as the IV.
        let len = k1.len();
        cbc::Encryptor::<Aes128>::new_from_slices(&k[..16], &k[16..32])
            .expect("a 16-byte key and a 16-byte IV")
            .encrypt_padded_mut::<NoPadding>(&mut k1, len)
            .expect("64 copies are whole blocks");
        // 2^8 is 1 modulo 3, so the first 16 bytes read as a big-endian number are congruent to their sum.
        let which = k1[..16].iter().map(|&b| u32::from(b)).sum::<u32>() % 3;
        k = match which {
            0 => Sha256::digest(&k1).to_vec(),
            1 => Sha384::digest(&k1).to_vec(),
            _ => Sha512::digest(&k1).to_vec(),
        };
        round += 1;
        if round >= 64 && usize::from(k1[len - 1]) <= round - 32 {
            break;
        }
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&k[..32]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockDecryptMut;

    /// Bytes 0, 1, 2, ...: the file key is `00 01 .. 1f` and every IV that follows is distinct.
    fn counting() -> impl FnMut(&mut [u8]) {
        let mut n = 0u8;
        move |b| {
            for x in b {
                *x = n;
                n = n.wrapping_add(1);
            }
        }
    }

    fn key() -> [u8; 32] {
        std::array::from_fn(|i| i as u8)
    }

    fn enc(user: &str, owner: &str, p: Permissions) -> Encryption {
        Encryption::new(user, owner, p)
    }

    /// Decrypts `iv || ciphertext` with the pinned file key.
    fn decrypt(data: &[u8]) -> Vec<u8> {
        let (iv, ct) = data.split_at(16);
        let mut buf = ct.to_vec();
        let n = cbc::Decryptor::<Aes256>::new_from_slices(&key(), iv).unwrap().decrypt_padded_mut::<Pkcs7>(&mut buf).unwrap().len();
        buf.truncate(n);
        buf
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    /// The hex strings of `body` in order, decrypted.
    fn decrypted_strings(body: &[u8]) -> Vec<Vec<u8>> {
        let s = std::str::from_utf8(body).unwrap();
        let mut out = Vec::new();
        let mut rest = s;
        while let Some(i) = rest.find('<') {
            if rest[i..].starts_with("<<") {
                rest = &rest[i + 2..];
                continue;
            }
            let j = rest[i..].find('>').unwrap() + i;
            out.push(decrypt(&unhex(&rest[i + 1..j])));
            rest = &rest[j + 1..];
        }
        out
    }

    fn crypt(e: &mut dyn FnMut(&mut [u8])) -> Crypt<'_> {
        Crypt::new(&enc("u", "o", Permissions::ALL), e)
    }

    /// The hex digits of the entry `name` of the dictionary.
    fn entry<'a>(dict: &'a str, name: &str) -> &'a str {
        let at = dict.find(&format!("/{name} <")).unwrap() + name.len() + 3;
        &dict[at..at + dict[at..].find('>').unwrap()]
    }

    /// An entry of the wrong length would make a reader reject the file; the types fix the sizes and the written
    /// hex strings show them.
    #[test]
    fn the_encrypt_entries_have_the_sizes_the_standard_fixes() {
        let mut e = counting();
        let c = crypt(&mut e);
        let d = std::str::from_utf8(c.dictionary()).unwrap();
        for (name, bytes) in [("U", 48), ("O", 48), ("UE", 32), ("OE", 32), ("Perms", 16)] {
            assert_eq!(entry(d, name).len(), 2 * bytes, "/{name}");
        }
        assert!(d.starts_with("<< /Filter /Standard /V 5 /R 6 /Length 256 /P -4 /EncryptMetadata true "), "{d}");
        assert!(d.contains("/CFM /AESV3") && d.contains("/StmF /StdCF /StrF /StdCF"), "{d}");
    }

    #[test]
    fn p_has_the_reserved_bits_set_and_each_flag_at_its_bit() {
        // Bits 7, 8, 10 and 13 to 32 are set in every file; bits 1 and 2 never.
        assert_eq!(Permissions::NONE.p_value(), 0xFFFF_F2C0u32 as i32);
        assert_eq!(Permissions::ALL.p_value(), -4);
        // Bits 3, 4, 5, 6 then 9, 11, 12 (value 2^(bit - 1)).
        for (flag, bit) in [
            (Permissions::PRINT, 3),
            (Permissions::MODIFY, 4),
            (Permissions::COPY, 5),
            (Permissions::ANNOTATE, 6),
            (Permissions::FILL_FORMS, 9),
            (Permissions::ASSEMBLE, 11),
            (Permissions::PRINT_HQ, 12),
        ] {
            assert_eq!(flag.p_value() as u32, 0xFFFF_F2C0 | 1 << (bit - 1), "bit {bit}");
        }
    }

    /// Bit 10 is set whatever the flags say, so `ACCESSIBILITY` changes nothing: only 128 of the 256 values give a
    /// different `/P`, and so a different `/Perms` and file. `/P` is checked for all 256; the whole dictionary (which
    /// runs Algorithm 2.B four times, slow in a debug build) for a few pairs.
    #[test]
    fn the_accessibility_flag_changes_nothing() {
        assert_eq!(Permissions::ACCESSIBILITY.p_value(), Permissions::NONE.p_value());
        let mut distinct = std::collections::HashSet::new();
        for bits in 0..=255u8 {
            let (p, q) = (Permissions::from_bits(bits), Permissions::from_bits(bits ^ 32));
            assert_eq!(p.p_value(), q.p_value(), "{bits}");
            assert!(p.p_value() & 0x200 != 0 && p.p_value() & 3 == 0, "{bits}: bit 10 is set, bits 1 and 2 are clear");
            assert_eq!(p.is_restricted(), q.is_restricted(), "{bits}");
            distinct.insert(p.p_value());
        }
        assert_eq!(distinct.len(), 128);
        for bits in [0u8, 1, 90, 223] {
            let (mut a, mut b) = (counting(), counting());
            let (p, q) = (Permissions::from_bits(bits), Permissions::from_bits(bits | 32));
            let (da, db) = (Crypt::new(&enc("u", "o", p), &mut a).dictionary().to_vec(), Crypt::new(&enc("u", "o", q), &mut b).dictionary().to_vec());
            assert_eq!(da, db, "{bits}: the dictionaries differ");
        }
        assert!(!Permissions::ALL.is_restricted() && !Permissions::from_bits(223).is_restricted());
        assert!(Permissions::NONE.is_restricted() && Permissions::ACCESSIBILITY.is_restricted() && Permissions::from_bits(254).is_restricted());
    }

    /// `/Perms` is the block of Algorithm 10 under the file key: decrypting it gives `P`, 0xFFFFFFFF, `T`, `adb`.
    #[test]
    fn perms_decrypts_to_the_permissions_block() {
        let mut e = counting();
        let p = Permissions::PRINT | Permissions::COPY;
        let c = Crypt::new(&enc("u", "o", p), &mut e);
        let d = std::str::from_utf8(c.dictionary()).unwrap();
        let mut block = aes::Block::clone_from_slice(&unhex(entry(d, "Perms")));
        aes::cipher::BlockDecrypt::decrypt_block(&Aes256::new_from_slice(&key()).unwrap(), &mut block);
        assert_eq!(&block[..4], &p.p_value().to_le_bytes());
        assert_eq!(&block[4..12], b"\xFF\xFF\xFF\xFFTadb");
    }

    /// `/UE` and `/OE` hold the file key under the intermediate keys, so a reader that knows a password gets it.
    #[test]
    fn ue_and_oe_unwrap_to_the_file_key_with_each_password() {
        let mut e = counting();
        let c = Crypt::new(&enc("user", "owner", Permissions::PRINT), &mut e);
        let d = std::str::from_utf8(c.dictionary()).unwrap();
        let (u, o) = (unhex(entry(d, "U")), unhex(entry(d, "O")));
        let unwrap = |wrapped: &str, password: &[u8], key_salt: &[u8], udata: &[u8]| {
            let mut buf = unhex(wrapped);
            cbc::Decryptor::<Aes256>::new_from_slices(&hash(password, key_salt, udata), &[0u8; 16]).unwrap().decrypt_padded_mut::<NoPadding>(&mut buf).unwrap();
            buf
        };
        assert_eq!(unwrap(entry(d, "UE"), b"user", &u[40..], &[]), key());
        assert_eq!(unwrap(entry(d, "OE"), b"owner", &o[40..], &u), key());
        // The validation halves are the hashes over the validation salts.
        assert_eq!(&u[..32], &hash(b"user", &u[32..40], &[]));
        assert_eq!(&o[..32], &hash(b"owner", &o[32..40], &u));
    }

    #[test]
    fn an_empty_owner_password_is_keyed_as_the_user_password() {
        let (mut a, mut b) = (counting(), counting());
        let same = Crypt::new(&enc("pw", "", Permissions::ALL), &mut a);
        let explicit = Crypt::new(&enc("pw", "pw", Permissions::ALL), &mut b);
        assert_eq!(same.dictionary(), explicit.dictionary());
    }

    #[test]
    fn strings_are_decrypted_by_the_key_and_come_back_whole() {
        let mut e = counting();
        let mut c = crypt(&mut e);
        // A literal string with every escape, nested parentheses, an octal escape (also one cut short by a
        // non-octal digit and one that overflows a byte), a continuation and a CR LF; a hex string with white space and
        // an odd last digit; an empty string; and a string that looks like a dictionary and a name.
        let body = b"<< /A (a\\(b\\)\\\\ (nested) \\n\\r\\t\\b\\f \\101\\1x\\777 one\\\r\ntwo\r\nthree) /B <48 65 6C6C 6F7> /C () /D (<< /X /Y >>) /N /Name#20 >>".to_vec();
        let out = c.strings(body, None);
        let want: [&[u8]; 4] = [b"a(b)\\ (nested) \n\r\t\x08\x0c A\x01x\xff onetwo\nthree", b"Hello\x70", b"", b"<< /X /Y >>"];
        assert_eq!(decrypted_strings(&out), want);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("/N /Name#20 >>") && !text.contains('('), "{text}");
    }

    #[test]
    fn a_body_with_no_string_is_copied_and_draws_no_entropy() {
        let calls = std::cell::Cell::new(0);
        let mut e = |b: &mut [u8]| {
            calls.set(calls.get() + 1);
            b.fill(7);
        };
        let mut c = crypt(&mut e);
        let before = calls.get();
        let body = b"<< /Type /Page /Kids [1 0 R 2 0 R] /MediaBox [0 0 595 842] /R << /S 1.5 >> >>".to_vec();
        assert_eq!(c.strings(body.clone(), None), body);
        assert_eq!(calls.get(), before);
    }

    /// Only the `/Length` of the outer dictionary is replaced, not `/Length1` or one inside a nested dictionary.
    #[test]
    fn the_length_of_a_stream_is_the_encrypted_length() {
        let mut e = counting();
        let mut c = crypt(&mut e);
        let dict = b"<< /Filter /FlateDecode /Length1 99 /P << /Length 5 >> /Length 100 /T (x) >>".to_vec();
        let out = String::from_utf8(c.strings(dict, Some(encrypted_len(100)))).unwrap();
        assert!(out.contains("/Length1 99 /P << /Length 5 >> /Length 128 /T <"), "{out}");
        assert_eq!(encrypted_len(0), 32);
        assert_eq!(encrypted_len(15), 32);
        assert_eq!(encrypted_len(16), 48);
    }

    #[test]
    fn data_is_iv_then_padded_ciphertext_and_the_length_is_predicted() {
        let mut e = counting();
        let mut c = crypt(&mut e);
        for n in [0usize, 1, 15, 16, 17, 100, 4096] {
            let data: Vec<u8> = (0..n).map(|i| (i * 7) as u8).collect();
            let mut out = b"prefix".to_vec();
            c.encrypt_into(&mut out, &data);
            assert_eq!(out.len() - 6, encrypted_len(n), "{n} bytes");
            assert_eq!(decrypt(&out[6..]), data, "{n} bytes");
        }
    }

    #[test]
    fn two_encryptions_of_one_string_differ() {
        let mut e = counting();
        let mut c = crypt(&mut e);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        c.encrypt_into(&mut a, b"same");
        c.encrypt_into(&mut b, b"same");
        assert_ne!(a, b);
        assert_ne!(a[..16], b[..16]);
    }

    #[test]
    fn the_checks_name_what_would_leave_the_file_unprotected() {
        let ok = |u: &str, o: &str, p: Permissions| enc(u, o, p).check();
        let msg = |r: Result<(), Error>| match r {
            Err(Error::BadEncryption(m)) => m,
            other => panic!("expected BadEncryption, got {other:?}"),
        };
        let not_acc = Permissions::from_bits(223);

        // Valid: a user password with every right, with or without an owner; restricted with a different owner;
        // and a permissions-only file (an empty user password, a different owner, restrictions).
        for (u, o, p) in [
            ("u", "", Permissions::ALL),
            ("u", "u", Permissions::ALL),
            ("u", "o", Permissions::ALL),
            ("u", "o", Permissions::NONE),
            ("u", "o", Permissions::PRINT),
            ("", "o", Permissions::PRINT),
            ("", "o", Permissions::NONE),
            ("", "o", Permissions::ACCESSIBILITY),
            ("u", "", not_acc),
        ] {
            assert_eq!(ok(u, o, p), Ok(()), "{u:?} {o:?} {p:?}");
        }

        // An empty user password and nothing withheld: anyone opens it with every right.
        for p in [Permissions::ALL, not_acc] {
            for owner in ["", "o"] {
                let m = msg(ok("", owner, p));
                assert!(m.contains("user password is empty") && m.contains("not restricted"), "{owner:?} {p:?}: {m}");
            }
        }
        // Restrictions with an effective owner that is the user password: empty, equal, or both empty.
        for (u, o, what) in [("u", "", "empty, so it is the user password"), ("same", "same", "the same as the user password"), ("", "", "empty, so it is the user password")] {
            for p in [Permissions::NONE, Permissions::PRINT, Permissions::from_bits(254), Permissions::ACCESSIBILITY] {
                let m = msg(ok(u, o, p));
                assert!(m.contains("restricted") && m.contains(what) && m.contains("bind nobody"), "{u:?} {o:?} {p:?}: {m}");
            }
        }
        // The messages hold no password.
        let m = msg(ok("hunter2", "hunter2", Permissions::PRINT));
        assert!(!m.contains("hunter2"), "{m}");

        // Length is in bytes, not characters.
        assert_eq!(ok(&"a".repeat(127), "", Permissions::ALL), Ok(()));
        assert!(msg(ok(&"a".repeat(128), "", Permissions::ALL)).contains("128 bytes"));
        assert!(msg(ok("", &"\u{e9}".repeat(64), Permissions::PRINT)).contains("owner password is 128 bytes"));

        // Control characters: C0, DEL, C1 and NUL, in either password; other characters are fine.
        for c in ['\0', '\u{1}', '\n', '\t', '\u{1f}', '\u{7f}', '\u{80}', '\u{85}', '\u{9f}'] {
            for (u, o) in [(format!("a{c}b"), "o".to_string()), ("u".to_string(), format!("{c}")), (c.to_string(), "o".to_string())] {
                let m = msg(ok(&u, &o, Permissions::PRINT));
                assert!(m.contains("control character") && m.contains("NUL"), "{c:?}: {m}");
            }
        }
        for c in [' ', '\u{a0}', '\u{e9}', '\u{200b}', '\u{4e2d}', '\u{1F389}'] {
            assert_eq!(ok(&format!("a{c}b"), "o", Permissions::PRINT), Ok(()), "{c:?}");
        }
    }

    #[test]
    fn debug_does_not_show_the_passwords() {
        let shown = format!("{:?}", enc("hunter2", "swordfish", Permissions::PRINT));
        assert!(!shown.contains("hunter2") && !shown.contains("swordfish"), "{shown}");
    }
}
