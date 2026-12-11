# Design note: encryption

Status: implemented (`core/src/crypt.rs`, `Writer` in `core/src/lib.rs`, `ffi/src/lib.rs`, `ffi/include/pdfgen.h`).
Not in a release yet. Tests: `core/src/crypt.rs` (unit), `core/tests/encryption.rs`, `ffi/tests/ffi.rs`.

## What it does

`Document::set_encryption(Some(Encryption { user_password, owner_password, permissions }))` makes `render` write an
AES-256 encrypted file: the standard security handler of ISO 32000-2 (PDF 2.0) section 7.6, `/V 5 /R 6`, crypt filter
`AESV3`, key length 256. The C ABI is `pdfgen_doc_set_encryption` (levels `PDFGEN_ENCRYPT_OFF` and
`PDFGEN_ENCRYPT_AES256`, permission flags `PDFGEN_PERM_*`). A document that never sets it renders to the same bytes as
before (`core/tests/builtin_golden.rs`).

## Format

| Part | What is written |
|---|---|
| File key | 32 random bytes per render. Not derived from a password: the passwords only protect it (`/UE`, `/OE`). |
| `/Encrypt` | The last object (id `/Size - 1`), written as it is. `/Filter /Standard /V 5 /R 6 /Length 256 /P n /EncryptMetadata true`, `/CF << /StdCF << /AuthEvent /DocOpen /CFM /AESV3 /Length 32 >> >>`, `/StmF /StdCF /StrF /StdCF`, `/O`, `/OE`, `/U`, `/UE`, `/Perms`. |
| `/U`, `/O` | 48 bytes each: a 32-byte hash, an 8-byte validation salt, an 8-byte key salt (Algorithms 8 and 9). `/O` hashes with the 48 bytes of `/U` added. |
| `/UE`, `/OE` | 32 bytes each: the file key under AES-256 CBC, zero IV, no padding, keyed by the hash of the password and the key salt. |
| `/Perms` | 16 bytes: `/P` (4 bytes, low first), `FF FF FF FF`, `T` (metadata is encrypted), `adb`, 4 random bytes, AES-256 ECB under the file key (Algorithm 10). |
| Hash | Algorithm 2.B of section 7.6.4.3.4: SHA-256 of password, salt and `/U` (owner only), then at least 64 rounds of AES-128 CBC over 64 copies of the input with SHA-256, SHA-384 or SHA-512 chosen by the ciphertext, until the last byte is at most the round number less 32. |
| Strings | Every string of every object is a hex string of a fresh 16-byte IV and the PKCS#7-padded AES-256 CBC ciphertext. Literal strings are decoded (escapes, balanced parentheses, line continuation) and re-written as hex. |
| Streams | A fresh 16-byte IV and the padded ciphertext. A stream that is deflated is compressed first and then encrypted. `/Length` is the encrypted length. The strings in a stream's dictionary are encrypted. |
| Not encrypted | The `/Encrypt` dictionary, the trailer (`/ID`) and the xref table. Every file has a classic xref and no object or xref stream. |

Where the strings are: `Writer::obj` and `Writer::stream` in `core/src/lib.rs` take already formatted bodies, so
encryption is one place there (`Crypt::strings` finds the strings in a body) and no object writer (`lib.rs`, `forms.rs`,
`tagged.rs`) knows about it. A string the tokenizer did not find would stay in the clear and decrypt to nothing; the
tests decrypt the whole corpus with qpdf and compare it to the plain file (below), and scan the encrypted file for any
literal string or any string that is not whole blocks.

`/ID` is derived from the bytes written so far (as in an unencrypted file), and those bytes hold the random IVs, so an
encrypted file's `/ID` differs on every render. The `/ID` is not encrypted (it is not secret, and the standard leaves it in the clear).

### Permission bits

`Permissions` is a byte; each flag is a bit of `/P` (counted from 1). Bits 1 and 2 are clear, bits 7, 8, 10 and 13 to 32
are set (ISO 32000-2 Table 22), so `/P` is negative; all flags is -4. Bit 10 is set in every file: PDF 2.0 deprecates it
and requires a writer to set it (so does the Arlington model of the `/P` entry, which is not vendored here), so
`ACCESSIBILITY` (32) is kept for
the ABI values but **has no effect**. A permissions value with and without it gives the same file, 128 of the 256 values
differ, and "restricted" below ignores it (all the other flags, 223, are not restricted).

| Flag | Value | `/P` bit | qpdf shows |
|---|---|---|---|
| `PRINT` | 1 | 3 | print low resolution |
| `MODIFY` | 2 | 4 | modify other (with annotate, fill forms and assemble: modify anything) |
| `COPY` | 4 | 5 | extract for any purpose |
| `ANNOTATE` | 8 | 6 | modify annotations |
| `FILL_FORMS` | 16 | 9 | modify forms |
| `ACCESSIBILITY` | 32 | 10 | extract for accessibility: always allowed, whatever the flag |
| `ASSEMBLE` | 64 | 11 | modify document assembly |
| `PRINT_HQ` | 128 | 12 | print high resolution (with `PRINT`) |

The flags bind a reader that opened the file with the user password, and only if the reader honours them. They are a
request, not enforcement: qpdf 11.3 decrypts a file to a plain one with the user password whatever they say, and
Ghostscript draws a page with no permission at all. The password is the protection.

## Rules

Let the *effective owner* be the owner password, or the user password if that is empty. "Restricted" means any flag but
`ACCESSIBILITY` is missing. `set_encryption` (and so `pdfgen_doc_set_encryption`) refuses, with `Error::BadEncryption`
(C: `PDFGEN_ERR_CORE`), and keeps the old settings:

| Rule | Why |
|---|---|
| The user password is empty and the permissions are not restricted (this includes both passwords empty with all permissions) | Anyone opens the file with every right, so encryption adds nothing. |
| The permissions are restricted and the effective owner equals the user password: an owner password that is empty or equal, both empty included | Whoever opens the file as the user is also the owner (Algorithm 2.A tries the owner first, and qpdf 11.3 reports a shared password as the owner password), so the restrictions bind nobody. |
| A password holds a control character (`char::is_control`: C0, DEL and C1, NUL included) | SASLprep forbids them, so a strict reader could never reproduce the password. |
| A password is over 127 bytes (C: `PDFGEN_ERR_ARG`) | The standard truncates a longer password, so the file would open with a shorter one. |

An empty user password with a different, non-empty owner password and restricted permissions is valid: a file anyone can
open, but only the owner can change or copy. The messages say which rule and why, and never hold a password
(`core/tests/encryption.rs` checks that). A C string ends at its first NUL, so a password passed through the C ABI cannot
hold one.

`render` refuses PDF/A mode with `Error::BadPdfa`: PDF/A forbids the `/Encrypt` entry. PDF/UA mode needs nothing: bit 10
is always granted, so assistive technology can always read the file (ISO 14289-2).

## Passwords

UTF-8, at most 127 bytes, no control character; the bytes are used as they are. **Full SASLprep (RFC 4013, which ISO
32000-2 asks for) is not implemented**: no normalisation, no mapping, and no check of the other prohibited characters. A
password that is not already in NFC form, or that a reader maps differently (for example a non-breaking space), will not
open in a reader that does it. Use printable ASCII for a password that must open everywhere. qpdf 11.3, Ghostscript
10.00 and pdfcpu 0.16.4 all open files with these passwords, taken as UTF-8: `café`, `中文pw`, 127 `a`, and spaces, `#`,
`%`, `\`, `(` and `)` (`core/tests/encryption.rs`).

## Randomness

The OS random source (`getrandom`) gives the file key, the two salt pairs, the 4 random bytes of `/Perms`, and an IV for
each string and stream: two renders of one document differ in every encrypted byte, and a failure of the OS source is
`Error::BadEncryption` rather than a weak key. That is the only non-determinism: `Document::render_with_entropy` (hidden
from the docs) takes the source as a closure, so a test can pin it and compare bytes. A source that is not random gives a
file that is not secure.

## Dependencies

All four are MIT OR Apache-2.0, build on Rust 1.75 (the MSRV), and `cargo deny check` passes.

| Crate | Version | Why | Declared MSRV |
|---|---|---|---|
| `aes` | 0.8.4 | AES-128 (the hash rounds) and AES-256 (the file key). Uses AES-NI on x86 when the CPU has it, else a constant-time software implementation. | 1.56 |
| `cbc` | 0.1.2 | CBC mode with PKCS#7 padding, for strings and streams and for `/UE` and `/OE`. | 1.56 |
| `sha2` | 0.10.9 | SHA-256, SHA-384 and SHA-512 for Algorithm 2.B. | 1.41 (documented) |
| `getrandom` | 0.3.4 | The OS random bytes. 0.4 needs Rust 1.85. | 1.63 |

They add `cipher`, `crypto-common`, `digest`, `block-buffer`, `block-padding`, `inout`, `generic-array`, `typenum`,
`cpufeatures`, `cfg-if` and `libc` (all already in `Cargo.lock` through the test-only `lopdf`, now also built into the
library). The lock also gains `r-efi` 5.3, `wasip2` and `wit-bindgen`, which `getrandom` uses for UEFI and `wasm32-wasip2`
only: `cargo tree -e normal` on Linux does not list them. (`wasip2` says Rust 1.87; nothing in this project builds for
that target.) The primitives are not written here, and `core` has no `unsafe` code. No other crypto crate is used.

Not wiped: the file key, the cipher's key schedule and the passwords are not zeroed when dropped (`aes`'s `zeroize`
feature is off, and `Encryption` holds ordinary `String`s), so they stay in the process's memory until it is reused.

## What is not supported

- RC4 and AES-128 (revisions 2 to 4), and `/V 5 /R 5` (the draft Adobe extension): a file is written only with revision 6.
- The public-key security handler, and per-stream or per-file crypt filters (`/Identity`, an unencrypted `/Metadata`
  stream: `/EncryptMetadata` is always `true`).
- Encrypting or decrypting an existing PDF: there is no reader.
- Integrity: AES-CBC is not authenticated, so a changed file decrypts to garbage or fails, not to an error that says it
  was changed. Encryption gives confidentiality only; sign the file for integrity.
- Owner-only "view" restrictions enforced by this library: nothing here checks them (the readers do, or do not).
- A password policy beyond the rules above (no length minimum, no check of quality).
- PDF/A, which forbids encryption.

## Verification

- `core/src/crypt.rs`: the sizes of `/U`, `/O`, `/UE`, `/OE` and `/Perms`; `/UE` and `/OE` unwrap to the file key with the
  right password; `/Perms` decrypts to its block; the string tokenizer on every escape; the `/Length` rewrite.
- `core/tests/encryption.rs`: for a corpus (text, tables, JPEG, PNG and raw images with soft masks, SVG gradients and
  clips, an added TrueType font, links, anchors, bookmarks, annotations, every field kind, metadata with both dates,
  headers and footers, PDF/UA, a 1 MB incompressible image) qpdf decrypts the encrypted file with the user and the owner
  password to the same QDF as the plain file, which proves every string and stream. qpdf reports revision 6, AESv3 and
  every one of the 128 different permission combinations as set (the accessibility flag changes nothing); a wrong, missing or partial password fails; the empty user
  password opens a file; only the owner password is the owner (qpdf and pdfcpu). Ghostscript opens the file with each
  password and draws page 1 to the same PNG as the plain file (it exits 0 when it cannot open a file, and crashes (exit
  139) on a wrong password, also for a file qpdf encrypted; the test looks for the PNG, not the exit code). pdfcpu
  validates in strict mode and reports the bits. Two renders differ (the file key, shown by qpdf, and every IV: none is
  used twice in a file) and decrypt alike; the dictionary and `/ID` are in the clear; every string in the file is whole
  blocks after an IV. Every refusal of the rules above leaves the document's settings and its file unchanged.
- `ffi/tests/ffi.rs`: the same refusals and successes through the C ABI, with NULL passwords and a NULL document.
- Mutation: with the strings of annotations left unencrypted, or the wrong key used for streams, the qpdf comparison
  fails (run once in a scratch copy, not kept).

Cost: Algorithm 2.B is run four times per render, about 7 ms for a one-line document in a release build (against 0.3
ms unencrypted). The AES of a stream is small beside deflate: a 9 MB image took the same time.
