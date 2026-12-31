//! 암호로 암호화 (Excel 「암호 설정」): the [MS-OFFCRYPTO] container around an
//! xlsx (or `.cellx`) package — an OLE compound file with `EncryptionInfo` and
//! `EncryptedPackage`. Reads Agile (AES-CBC, SHA-1/2) and Standard (AES-ECB,
//! SHA-1) encryption; writes Agile AES-256 / SHA-512 / 100,000 spins.
//!
//! The ciphers and hashes are the RustCrypto crates. Passwords and decrypted
//! packages stay in memory (wiped when dropped) and never go into an error.
//!
//! A project can hold gigabytes of data sheets, so its package is written and
//! read a block at a time ([`Sealed`]): [`write_package`], [`open_package`].

use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

use aes::cipher::{block_padding::NoPadding, BlockDecrypt, BlockDecryptMut, BlockEncryptMut, KeyInit, KeyIvInit};
use aes::{Aes128, Aes192, Aes256};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
pub use zeroize::Zeroizing;

use crate::error::{CellxError, Result};
use crate::sealed::Sealed;
use crate::workbook::Workbook;

/// The most spins accepted from a file (the limit of the format, and of Excel):
/// a hostile file cannot keep the app busy for more than a few seconds.
pub const MAX_SPIN_COUNT: u32 = 10_000_000;
/// The spins of the files CellX writes (Excel's).
const SPIN_COUNT: u32 = 100_000;
/// Excel's longest password.
pub const MAX_PASSWORD_CHARS: usize = 255;
pub(crate) const SEGMENT: usize = 4096;
/// The largest stream of a version 3 compound file, the kind Office writes.
const V3_STREAM: u64 = 0x8000_0000;
const MAX_INFO: u64 = 64 * 1024;

const OLE_MAGIC: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

const BLOCK_VERIFIER_INPUT: [u8; 8] = [0xfe, 0xa7, 0xd2, 0x76, 0x3b, 0x4b, 0x9e, 0x79];
const BLOCK_VERIFIER_VALUE: [u8; 8] = [0xd7, 0xaa, 0x0f, 0x6d, 0x30, 0x61, 0x34, 0x4e];
const BLOCK_KEY_VALUE: [u8; 8] = [0x14, 0x6e, 0x0b, 0xe7, 0xab, 0xac, 0xd0, 0xd6];
const BLOCK_HMAC_KEY: [u8; 8] = [0x5f, 0xb2, 0xad, 0x01, 0x0c, 0xb9, 0xe1, 0xf6];
const BLOCK_HMAC_VALUE: [u8; 8] = [0xa0, 0x67, 0x7f, 0x02, 0xb2, 0x2c, 0x84, 0x33];

/// The password of an open workbook. Never printed or serialized.
#[derive(Clone)]
pub struct Password(Zeroizing<String>);

impl Password {
    pub fn new(text: impl Into<String>) -> Password {
        Password(Zeroizing::new(text.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(***)")
    }
}

fn damaged() -> CellxError {
    CellxError::Encryption("암호화 정보가 손상되었습니다".into())
}

fn unsupported() -> CellxError {
    CellxError::Encryption("지원하지 않는 암호화 방식입니다 (AES Agile·Standard만 열 수 있습니다)".into())
}

/// Whether the bytes are an OLE compound file: an encrypted package, or an
/// old binary Office file.
pub fn is_compound_file(bytes: &[u8]) -> bool {
    bytes.starts_with(OLE_MAGIC)
}

/// Whether the file starts as a compound file, without reading all of it.
pub fn file_is_compound(path: &Path) -> bool {
    let mut head = [0u8; 8];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && is_compound_file(&head)
}

struct Container {
    info: Vec<u8>,
    package: Vec<u8>,
}

/// `EncryptionInfo` of a compound file; `None` when it holds no encrypted package.
fn read_info<F: Read + Seek>(file: &mut cfb::CompoundFile<F>) -> Result<Option<Vec<u8>>> {
    if !file.is_stream("/EncryptionInfo") || !file.is_stream("/EncryptedPackage") {
        return Ok(None);
    }
    let mut info = Vec::new();
    file.open_stream("/EncryptionInfo")?.take(MAX_INFO + 1).read_to_end(&mut info)?;
    if info.len() as u64 > MAX_INFO {
        return Err(damaged());
    }
    Ok(Some(info))
}

/// The two streams of an encrypted package; `None` when the bytes are some
/// other compound file (an .xls, say) or not one at all.
fn read_container(bytes: &[u8]) -> Result<Option<Container>> {
    if !is_compound_file(bytes) {
        return Ok(None);
    }
    // A malformed compound file must be an error, not a crash.
    std::panic::catch_unwind(|| -> Result<Option<Container>> {
        let Ok(mut file) = cfb::CompoundFile::open(Cursor::new(bytes)) else { return Err(damaged()) };
        let Some(info) = read_info(&mut file)? else { return Ok(None) };
        let mut package = Vec::new();
        file.open_stream("/EncryptedPackage")?.take(bytes.len() as u64).read_to_end(&mut package)?;
        Ok(Some(Container { info, package }))
    })
    .unwrap_or_else(|_| Err(damaged()))
}

/// Whether the bytes need a password to open.
pub fn is_encrypted(bytes: &[u8]) -> bool {
    matches!(read_container(bytes), Ok(Some(_)))
}

/// The package inside `bytes`, or `None` when `bytes` are not encrypted.
/// [`CellxError::PasswordRequired`] without a password,
/// [`CellxError::PasswordWrong`] with a wrong one.
pub fn decrypt(bytes: &[u8], password: Option<&str>) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let Some(container) = read_container(bytes)? else { return Ok(None) };
    let password = usable(password)?;
    let info = &container.info;
    let package = if is_agile(info)? {
        decrypt_agile(info.get(8..).ok_or_else(damaged)?, &container.package, password)?
    } else {
        decrypt_standard(info, &container.package, password)?
    };
    Ok(Some(package))
}

fn usable(password: Option<&str>) -> Result<&str> {
    let password = password.ok_or(CellxError::PasswordRequired)?;
    if password.chars().count() > MAX_PASSWORD_CHARS {
        return Err(CellxError::PasswordWrong);
    }
    Ok(password)
}

/// Agile (true) or Standard (false) encryption.
fn is_agile(info: &[u8]) -> Result<bool> {
    match (le16(info, 0)?, le16(info, 2)?) {
        (4, 4) => Ok(true),
        (2..=4, 2) => Ok(false),
        _ => Err(unsupported()),
    }
}

/// The package of an encrypted file, decrypted as it is read.
pub(crate) enum Package {
    Streamed(Box<Sealed<cfb::Stream<File>>>, #[allow(dead_code)] cfb::CompoundFile<File>),
    /// Standard encryption, which CellX does not write.
    Memory(Cursor<Zeroizing<Vec<u8>>>),
}

impl Read for Package {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Streamed(r, _) => r.read(buf),
            Self::Memory(r) => r.read(buf),
        }
    }
}

impl Seek for Package {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        match self {
            Self::Streamed(r, _) => r.seek(to),
            Self::Memory(r) => r.seek(to),
        }
    }
}

/// [`decrypt`] for a file of any size: it is read through once for the
/// integrity value, and nothing is decrypted before that agrees.
pub(crate) fn open_package(path: &Path, password: Option<&str>) -> Result<Option<Package>> {
    let bytes = File::open(path)?;
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Option<Package>> {
        let Ok(mut file) = cfb::CompoundFile::open(bytes) else { return Err(damaged()) };
        let Some(info) = read_info(&mut file)? else { return Ok(None) };
        let password = usable(password)?;
        let mut stream = file.open_stream("/EncryptedPackage")?;
        if !is_agile(&info)? {
            let mut package = Vec::new();
            stream.read_to_end(&mut package)?;
            return Ok(Some(Package::Memory(Cursor::new(decrypt_standard(&info, &package, password)?))));
        }
        let agile = open_agile(info.get(8..).ok_or_else(damaged)?, password)?;
        let total = stream.len();
        let mut mac = agile.hash.mac(&agile.hmac_key)?;
        let mut buf = vec![0u8; 1 << 20];
        let mut head = [0u8; 8];
        let mut done = 0u64;
        loop {
            let n = stream.read(&mut buf)?;
            if n == 0 {
                break;
            }
            for (i, b) in buf[..n].iter().enumerate().take(8usize.saturating_sub(done as usize)) {
                head[done as usize + i] = *b;
            }
            mac.update(&buf[..n]);
            done += n as u64;
        }
        mac.verify(&agile.hmac_value)?;
        let size = u64::from_le_bytes(head);
        // Whole cipher blocks hold the package.
        if done != total || total < 8 || size.div_ceil(16).checked_mul(16).is_none_or(|n| n > total - 8) {
            return Err(damaged());
        }
        Ok(Some(Package::Streamed(Box::new(Sealed::reader(stream, 8, agile.cipher, size)), file)))
    }));
    opened.unwrap_or_else(|_| Err(damaged()))
}

fn le16(bytes: &[u8], at: usize) -> Result<u16> {
    bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(damaged)
}

fn le32(bytes: &[u8], at: usize) -> Result<u32> {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(damaged)
}

fn utf16le(text: &str) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(text.len() * 2));
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn named(name: &str) -> Result<Hash> {
        match name {
            "SHA1" | "SHA-1" => Ok(Hash::Sha1),
            "SHA256" | "SHA-256" => Ok(Hash::Sha256),
            "SHA384" | "SHA-384" => Ok(Hash::Sha384),
            "SHA512" | "SHA-512" => Ok(Hash::Sha512),
            _ => Err(unsupported()),
        }
    }

    fn size(self) -> usize {
        match self {
            Hash::Sha1 => 20,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }

    fn of(self, parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
        fn run<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut d = D::new();
            for p in parts {
                d.update(p);
            }
            d.finalize().to_vec()
        }
        Zeroizing::new(match self {
            Hash::Sha1 => run::<Sha1>(parts),
            Hash::Sha256 => run::<Sha256>(parts),
            Hash::Sha384 => run::<Sha384>(parts),
            Hash::Sha512 => run::<Sha512>(parts),
        })
    }

    /// H(salt + password), then `spins` times H(i + previous).
    fn spin(self, salt: &[u8], password: &str, spins: u32) -> Zeroizing<Vec<u8>> {
        fn run<D: Digest>(salt: &[u8], password: &[u8], spins: u32) -> Vec<u8> {
            let mut h = D::new().chain_update(salt).chain_update(password).finalize();
            for i in 0..spins {
                h = D::new().chain_update(i.to_le_bytes()).chain_update(&h).finalize();
            }
            h.to_vec()
        }
        let password = utf16le(password);
        Zeroizing::new(match self {
            Hash::Sha1 => run::<Sha1>(salt, &password, spins),
            Hash::Sha256 => run::<Sha256>(salt, &password, spins),
            Hash::Sha384 => run::<Sha384>(salt, &password, spins),
            Hash::Sha512 => run::<Sha512>(salt, &password, spins),
        })
    }

    fn mac(self, key: &[u8]) -> Result<AnyMac> {
        Ok(match self {
            Hash::Sha1 => AnyMac::Sha1(<Hmac<Sha1> as Mac>::new_from_slice(key).map_err(|_| damaged())?),
            Hash::Sha256 => AnyMac::Sha256(<Hmac<Sha256> as Mac>::new_from_slice(key).map_err(|_| damaged())?),
            Hash::Sha384 => AnyMac::Sha384(<Hmac<Sha384> as Mac>::new_from_slice(key).map_err(|_| damaged())?),
            Hash::Sha512 => AnyMac::Sha512(<Hmac<Sha512> as Mac>::new_from_slice(key).map_err(|_| damaged())?),
        })
    }
}

/// An HMAC being computed over a stream.
enum AnyMac {
    Sha1(Hmac<Sha1>),
    Sha256(Hmac<Sha256>),
    Sha384(Hmac<Sha384>),
    Sha512(Hmac<Sha512>),
}

macro_rules! each_mac {
    ($mac:expr, $m:ident => $body:expr) => {
        match $mac {
            AnyMac::Sha1($m) => $body,
            AnyMac::Sha256($m) => $body,
            AnyMac::Sha384($m) => $body,
            AnyMac::Sha512($m) => $body,
        }
    };
}

impl AnyMac {
    fn update(&mut self, data: &[u8]) {
        each_mac!(self, m => m.update(data))
    }

    fn finish(self) -> Vec<u8> {
        each_mac!(self, m => m.finalize().into_bytes().to_vec())
    }

    fn verify(self, expected: &[u8]) -> Result<()> {
        each_mac!(self, m => m.verify_slice(expected))
            .map_err(|_| CellxError::Encryption("무결성 검사에 실패했습니다: 파일이 손상되었거나 변조되었습니다".into()))
    }
}

/// The cipher of a package's segments: AES-CBC, with an IV from the salt and
/// the segment's number.
pub(crate) struct SegmentCipher {
    secret: Zeroizing<Vec<u8>>,
    salt: Vec<u8>,
    hash: Hash,
}

impl SegmentCipher {
    /// AES-256 and SHA-512 with a new key.
    pub fn random() -> Result<SegmentCipher> {
        Ok(SegmentCipher { secret: random(32)?, salt: random(16)?.to_vec(), hash: Hash::Sha512 })
    }

    /// Encrypts or decrypts whole segments (the last may be shorter, but whole
    /// cipher blocks) that start with number `first`.
    pub fn apply(&self, first: u64, data: &mut [u8], encrypt: bool) -> Result<()> {
        for (i, segment) in data.chunks_mut(SEGMENT).enumerate() {
            let number = u32::try_from(first + i as u64).map_err(|_| damaged())?;
            let iv = fit(&self.hash.of(&[&self.salt, &number.to_le_bytes()]), 16);
            cbc(&self.secret, &iv, segment, encrypt)?;
        }
        Ok(())
    }
}

/// `bytes` cut to `len`, or padded to it with 0x36 (as the format does).
fn fit(bytes: &[u8], len: usize) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(bytes.to_vec());
    out.resize(len, 0x36);
    out
}

/// AES-CBC without padding, in place. The data is a whole number of blocks.
fn cbc(key: &[u8], iv: &[u8], data: &mut [u8], encrypt: bool) -> Result<()> {
    if data.len() % 16 != 0 {
        return Err(damaged());
    }
    let len = data.len();
    macro_rules! run {
        ($aes:ty) => {
            if encrypt {
                cbc::Encryptor::<$aes>::new_from_slices(key, iv)
                    .map_err(|_| damaged())?
                    .encrypt_padded_mut::<NoPadding>(data, len)
                    .map(|_| ())
                    .map_err(|_| damaged())
            } else {
                cbc::Decryptor::<$aes>::new_from_slices(key, iv)
                    .map_err(|_| damaged())?
                    .decrypt_padded_mut::<NoPadding>(data)
                    .map(|_| ())
                    .map_err(|_| damaged())
            }
        };
    }
    match key.len() {
        16 => run!(Aes128),
        24 => run!(Aes192),
        32 => run!(Aes256),
        _ => Err(unsupported()),
    }
}

/// AES-ECB decryption in place (Standard encryption only).
fn ecb_decrypt(key: &[u8], data: &mut [u8]) -> Result<()> {
    if data.len() % 16 != 0 {
        return Err(damaged());
    }
    macro_rules! run {
        ($aes:ty) => {{
            let aes = <$aes>::new_from_slice(key).map_err(|_| damaged())?;
            for block in data.chunks_exact_mut(16) {
                aes.decrypt_block(block.into());
            }
        }};
    }
    match key.len() {
        16 => run!(Aes128),
        24 => run!(Aes192),
        32 => run!(Aes256),
        _ => return Err(unsupported()),
    }
    Ok(())
}

/// The plain size at the head of `EncryptedPackage`, checked against what follows.
fn package_size(package: &[u8]) -> Result<usize> {
    let head: [u8; 8] = package.get(..8).and_then(|h| h.try_into().ok()).ok_or_else(damaged)?;
    let size = usize::try_from(u64::from_le_bytes(head)).map_err(|_| damaged())?;
    if size > package.len() - 8 {
        return Err(damaged());
    }
    Ok(size)
}

// ---------------------------------------------------------------- agile

struct Cipher {
    salt: Vec<u8>,
    key_len: usize,
    hash: Hash,
}

fn attr<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Result<&'a str> {
    node.attribute(name).ok_or_else(damaged)
}

fn blob(node: roxmltree::Node, name: &str) -> Result<Vec<u8>> {
    let value = B64.decode(attr(node, name)?).map_err(|_| damaged())?;
    if value.len() > 1024 {
        return Err(damaged());
    }
    Ok(value)
}

fn cipher(node: roxmltree::Node) -> Result<Cipher> {
    if attr(node, "cipherAlgorithm")? != "AES" || attr(node, "cipherChaining")? != "ChainingModeCBC" {
        return Err(unsupported());
    }
    let bits: usize = attr(node, "keyBits")?.parse().map_err(|_| damaged())?;
    let hash = Hash::named(attr(node, "hashAlgorithm")?)?;
    let hash_size: usize = attr(node, "hashSize")?.parse().map_err(|_| damaged())?;
    let salt = blob(node, "saltValue")?;
    if !matches!(bits, 128 | 192 | 256) || attr(node, "blockSize")? != "16" {
        return Err(unsupported());
    }
    if hash_size != hash.size() || salt.is_empty() || salt.len() > 64 {
        return Err(damaged());
    }
    Ok(Cipher { salt, key_len: bits / 8, hash })
}

/// What the password opens of an Agile package.
struct Agile {
    cipher: SegmentCipher,
    hash: Hash,
    hmac_key: Zeroizing<Vec<u8>>,
    hmac_value: Zeroizing<Vec<u8>>,
}

fn decrypt_agile(xml: &[u8], package: &[u8], password: &str) -> Result<Zeroizing<Vec<u8>>> {
    let agile = open_agile(xml, password)?;
    // Integrity first: nothing is decrypted from a file that was altered.
    let mut mac = agile.hash.mac(&agile.hmac_key)?;
    mac.update(package);
    mac.verify(&agile.hmac_value)?;
    let size = package_size(package)?;
    let mut plain = Zeroizing::new(package[8..].to_vec());
    agile.cipher.apply(0, &mut plain, false)?;
    plain.truncate(size);
    Ok(plain)
}

/// Checks the password and unwraps the keys.
fn open_agile(xml: &[u8], password: &str) -> Result<Agile> {
    const NS: &str = "http://schemas.microsoft.com/office/2006/encryption";
    const PASSWORD_NS: &str = "http://schemas.microsoft.com/office/2006/keyEncryptor/password";
    let xml = std::str::from_utf8(xml).map_err(|_| damaged())?;
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).map_err(|_| damaged())?;
    let find = |ns: &str, name: &str| doc.descendants().find(|n| n.has_tag_name((ns, name))).ok_or_else(damaged);
    let data_node = find(NS, "keyData")?;
    let integrity = find(NS, "dataIntegrity")?;
    let key_node = find(PASSWORD_NS, "encryptedKey").map_err(|_| unsupported())?;
    let data = cipher(data_node)?;
    let key = cipher(key_node)?;
    let spins: u32 = attr(key_node, "spinCount")?.parse().map_err(|_| damaged())?;
    if spins > MAX_SPIN_COUNT {
        return Err(CellxError::Encryption(format!("암호 반복 횟수가 너무 큽니다 ({spins}). 열지 않습니다")));
    }

    let spun = key.hash.spin(&key.salt, password, spins);
    let iv = fit(&key.salt, 16);
    let open = |block: &[u8], name: &str| -> Result<Zeroizing<Vec<u8>>> {
        let derived = fit(&key.hash.of(&[&spun, block]), key.key_len);
        let mut value = Zeroizing::new(blob(key_node, name)?);
        cbc(&derived, &iv, &mut value, false)?;
        Ok(value)
    };
    let input = open(&BLOCK_VERIFIER_INPUT, "encryptedVerifierHashInput")?;
    let input = input.get(..key.salt.len()).ok_or_else(damaged)?;
    let value = open(&BLOCK_VERIFIER_VALUE, "encryptedVerifierHashValue")?;
    if value.get(..key.hash.size()) != Some(key.hash.of(&[input]).as_slice()) {
        return Err(CellxError::PasswordWrong);
    }
    let secret = open(&BLOCK_KEY_VALUE, "encryptedKeyValue")?;
    let secret = Zeroizing::new(secret.get(..data.key_len).ok_or_else(damaged)?.to_vec());

    let unwrap = |block: &[u8], name: &str| -> Result<Zeroizing<Vec<u8>>> {
        let iv = fit(&data.hash.of(&[&data.salt, block]), 16);
        let mut value = Zeroizing::new(blob(integrity, name)?);
        cbc(&secret, &iv, &mut value, false)?;
        value.get(..data.hash.size()).map(|v| Zeroizing::new(v.to_vec())).ok_or_else(damaged)
    };
    let hmac_key = unwrap(&BLOCK_HMAC_KEY, "encryptedHmacKey")?;
    let hmac_value = unwrap(&BLOCK_HMAC_VALUE, "encryptedHmacValue")?;
    let hash = data.hash;
    Ok(Agile { cipher: SegmentCipher { secret, salt: data.salt, hash }, hash, hmac_key, hmac_value })
}

// ---------------------------------------------------------------- standard

fn decrypt_standard(info: &[u8], package: &[u8], password: &str) -> Result<Zeroizing<Vec<u8>>> {
    const AES: [(u32, u32); 3] = [(0x660E, 128), (0x660F, 192), (0x6610, 256)];
    let header_size = le32(info, 8)? as usize;
    if header_size < 32 || header_size > info.len() {
        return Err(damaged());
    }
    let algorithm = le32(info, 12 + 8)?;
    let hash = le32(info, 12 + 12)?;
    let bits = le32(info, 12 + 16)?;
    if !AES.contains(&(algorithm, bits)) || !matches!(hash, 0 | 0x8004) {
        return Err(unsupported());
    }
    let at = 12 + header_size;
    if le32(info, at)? != 16 || le32(info, at + 36)? != 20 {
        return Err(damaged());
    }
    let salt = info.get(at + 4..at + 20).ok_or_else(damaged)?;
    let mut verifier = info.get(at + 20..at + 36).ok_or_else(damaged)?.to_vec();
    let mut verifier_hash = info.get(at + 40..at + 72).ok_or_else(damaged)?.to_vec();

    let spun = Hash::Sha1.spin(salt, password, 50_000);
    let last = Hash::Sha1.of(&[&spun, &0u32.to_le_bytes()]);
    let derive = |fill: u8| {
        let mut block = Zeroizing::new([fill; 64]);
        for (b, h) in block.iter_mut().zip(last.iter()) {
            *b ^= h;
        }
        Hash::Sha1.of(&[block.as_slice()])
    };
    let mut key = derive(0x36);
    key.extend_from_slice(&derive(0x5C));
    key.truncate(bits as usize / 8);

    ecb_decrypt(&key, &mut verifier)?;
    ecb_decrypt(&key, &mut verifier_hash)?;
    if Hash::Sha1.of(&[&verifier]).as_slice() != &verifier_hash[..20] {
        return Err(CellxError::PasswordWrong);
    }
    // Standard encryption has no integrity value to check.
    let size = package_size(package)?;
    let mut plain = Zeroizing::new(package[8..].to_vec());
    ecb_decrypt(&key, &mut plain)?;
    plain.truncate(size);
    Ok(plain)
}

// ---------------------------------------------------------------- writing

pub(crate) fn random(len: usize) -> Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(vec![0u8; len]);
    getrandom::fill(&mut out).map_err(|_| CellxError::Encryption("난수를 만들 수 없습니다".into()))?;
    Ok(out)
}

/// `package` as an encrypted compound file: Agile, AES-256-CBC, SHA-512,
/// 100,000 spins, everything random made anew.
pub fn encrypt(package: &[u8], password: &str) -> Result<Vec<u8>> {
    check_password(password)?;
    let cipher = SegmentCipher::random()?;
    let mut sealed = package.to_vec();
    sealed.resize(package.len().div_ceil(16) * 16, 0);
    cipher.apply(0, &mut sealed, true)?;
    write_container(Cursor::new(Vec::new()), cfb::Version::V3, &mut sealed.as_slice(), package.len() as u64, &cipher, password)
        .map(Cursor::into_inner)
}

/// Writes the package built in `sealed` to `out` as an encrypted compound
/// file, a block at a time. `for_excel`: only as Office writes them, whose
/// packages end at 2 GB.
pub(crate) fn write_package(sealed: Sealed<File>, password: &str, out: File, for_excel: bool) -> Result<File> {
    check_password(password)?;
    let (mut file, cipher, size) = sealed.into_parts()?;
    let small = size.div_ceil(16) * 16 + 8 <= V3_STREAM;
    if for_excel && !small {
        return Err(CellxError::Encryption("암호로 보호한 xlsx는 2GB까지 저장할 수 있습니다. .cellx로 저장하세요".into()));
    }
    // A gigabyte is two million sectors of version 3, a quarter million of version 4.
    let version = if for_excel { cfb::Version::V3 } else { cfb::Version::V4 };
    file.seek(SeekFrom::Start(0))?;
    write_container(out, version, &mut file, size, &cipher, password)
}

/// Saves a package that `build` writes as the encrypted file `path`. Beside
/// it are, until it is done, only encrypted files.
pub(crate) fn write_sealed_file(
    path: &Path,
    password: &Password,
    for_excel: bool,
    build: impl FnOnce(Sealed<File>) -> Result<Sealed<File>>,
) -> Result<()> {
    let (parts, whole) = (path.with_extension("cellx-parts"), path.with_extension("cellx-tmp"));
    let written = Sealed::create(&parts).and_then(build).and_then(|sealed| {
        let out = File::options().read(true).write(true).create(true).truncate(true).open(&whole)?;
        write_package(sealed, password.as_str(), out, for_excel)?.sync_all()?;
        Ok(std::fs::rename(&whole, path)?)
    });
    let _ = std::fs::remove_file(&parts);
    if written.is_err() {
        let _ = std::fs::remove_file(&whole);
    }
    written
}

/// `EncryptionInfo` of a package under `cipher`, whose stream has the HMAC `tag`.
fn agile_info(cipher: &SegmentCipher, hmac_key: &[u8], tag: &[u8], password: &str) -> Result<Vec<u8>> {
    let hash = cipher.hash;
    let key_salt = random(16)?;
    let verifier = random(16)?;
    let spun = hash.spin(&key_salt, password, SPIN_COUNT);
    let lock = |block: &[u8], value: &[u8]| -> Result<String> {
        let derived = fit(&hash.of(&[&spun, block]), 32);
        let mut out = value.to_vec();
        out.resize(value.len().div_ceil(16) * 16, 0);
        cbc(&derived, &key_salt, &mut out, true)?;
        Ok(B64.encode(out))
    };
    let seal = |block: &[u8], value: &[u8]| -> Result<String> {
        let iv = fit(&hash.of(&[&cipher.salt, block]), 16);
        let mut out = value.to_vec();
        cbc(&cipher.secret, &iv, &mut out, true)?;
        Ok(B64.encode(out))
    };
    let common = |salt: &[u8]| {
        format!(
            "saltSize=\"16\" blockSize=\"16\" keyBits=\"256\" hashSize=\"64\" cipherAlgorithm=\"AES\" \
             cipherChaining=\"ChainingModeCBC\" hashAlgorithm=\"SHA512\" saltValue=\"{}\"",
            B64.encode(salt)
        )
    };
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
         <encryption xmlns=\"http://schemas.microsoft.com/office/2006/encryption\" \
         xmlns:p=\"http://schemas.microsoft.com/office/2006/keyEncryptor/password\">\
         <keyData {data}/><dataIntegrity encryptedHmacKey=\"{hmac_k}\" encryptedHmacValue=\"{hmac_v}\"/>\
         <keyEncryptors><keyEncryptor uri=\"http://schemas.microsoft.com/office/2006/keyEncryptor/password\">\
         <p:encryptedKey spinCount=\"{SPIN_COUNT}\" {key} encryptedVerifierHashInput=\"{vi}\" \
         encryptedVerifierHashValue=\"{vv}\" encryptedKeyValue=\"{kv}\"/></keyEncryptor></keyEncryptors></encryption>",
        data = common(&cipher.salt),
        key = common(&key_salt),
        hmac_k = seal(&BLOCK_HMAC_KEY, hmac_key)?,
        hmac_v = seal(&BLOCK_HMAC_VALUE, tag)?,
        vi = lock(&BLOCK_VERIFIER_INPUT, &verifier)?,
        vv = lock(&BLOCK_VERIFIER_VALUE, &hash.of(&[&verifier]))?,
        kv = lock(&BLOCK_KEY_VALUE, &cipher.secret)?,
    );
    let mut info = vec![4, 0, 4, 0, 0x40, 0, 0, 0];
    info.extend_from_slice(xml.as_bytes());
    Ok(info)
}

/// A UNICODE-LP-P4: byte length, UTF-16LE, padded to four bytes.
fn lp(out: &mut Vec<u8>, text: &str) {
    let units = utf16le(text);
    out.extend_from_slice(&(units.len() as u32).to_le_bytes());
    out.extend_from_slice(&units);
    out.resize(out.len().div_ceil(4) * 4, 0);
}

fn words(out: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// Writes the compound file around `segments` (whole cipher blocks of a
/// package of `size` bytes), computing its HMAC on the way.
fn write_container<F: Read + Write + Seek>(
    out: F,
    version: cfb::Version,
    segments: &mut dyn Read,
    size: u64,
    cipher: &SegmentCipher,
    password: &str,
) -> Result<F> {
    let hmac_key = random(64)?;
    let mut mac = cipher.hash.mac(&hmac_key)?;
    let mut file = cfb::CompoundFile::create_with_version(version, out)?;
    {
        let mut package = file.create_stream("/EncryptedPackage")?;
        // The plain size, then the segments.
        let mut buf = Vec::with_capacity(1 << 20);
        buf.extend_from_slice(&size.to_le_bytes());
        loop {
            segments.take((1 << 20) - buf.len() as u64).read_to_end(&mut buf)?;
            if buf.is_empty() {
                break;
            }
            mac.update(&buf);
            package.write_all(&buf)?;
            buf.clear();
        }
        package.flush()?;
    }
    let info = agile_info(cipher, &hmac_key, &mac.finish(), password)?;
    write_streams(&mut file, &info)?;
    Ok(file.into_inner())
}

/// The streams beside `EncryptedPackage`: `EncryptionInfo` and the
/// `DataSpaces` description of the transform ([MS-OFFCRYPTO] 2.1–2.3).
fn write_streams<F: Read + Write + Seek>(file: &mut cfb::CompoundFile<F>, info: &[u8]) -> Result<()> {
    // Version 1.0 for reader, updater and writer (two u16 each).
    const V1: [u32; 3] = [1, 1, 1];
    let mut version = Vec::new();
    lp(&mut version, "Microsoft.Container.DataSpaces");
    words(&mut version, &V1);

    let mut entry = Vec::new();
    words(&mut entry, &[1, 0]); // one component: a stream
    lp(&mut entry, "EncryptedPackage");
    lp(&mut entry, "StrongEncryptionDataSpace");
    let mut map = Vec::new();
    words(&mut map, &[8, 1, entry.len() as u32 + 4]);
    map.extend_from_slice(&entry);

    let mut space = Vec::new();
    words(&mut space, &[8, 1]);
    lp(&mut space, "StrongEncryptionTransform");

    let mut id = Vec::new();
    lp(&mut id, "{FF9A3F03-56EF-4613-BDD5-5A41C1D07246}");
    let mut primary = Vec::new();
    words(&mut primary, &[id.len() as u32 + 8, 1]);
    primary.extend_from_slice(&id);
    lp(&mut primary, "Microsoft.Container.EncryptionTransform");
    words(&mut primary, &V1);
    words(&mut primary, &[0, 0, 0, 4]);

    file.create_storage_all("/\u{6}DataSpaces/DataSpaceInfo")?;
    file.create_storage_all("/\u{6}DataSpaces/TransformInfo/StrongEncryptionTransform")?;
    let streams: [(&str, &[u8]); 5] = [
        ("/\u{6}DataSpaces/Version", &version),
        ("/\u{6}DataSpaces/DataSpaceMap", &map),
        ("/\u{6}DataSpaces/DataSpaceInfo/StrongEncryptionDataSpace", &space),
        ("/\u{6}DataSpaces/TransformInfo/StrongEncryptionTransform/\u{6}Primary", &primary),
        ("/EncryptionInfo", info),
    ];
    for (name, bytes) in streams {
        file.create_stream(name)?.write_all(bytes)?;
    }
    file.flush()?;
    Ok(())
}

fn check_password(password: &str) -> Result<()> {
    if password.is_empty() || password.chars().count() > MAX_PASSWORD_CHARS {
        return Err(CellxError::Encryption(format!("암호는 1~{MAX_PASSWORD_CHARS}자여야 합니다")));
    }
    Ok(())
}

// ---------------------------------------------------------------- workbook

impl Workbook {
    /// The password saved files are encrypted with.
    pub fn password(&self) -> Option<&Password> {
        self.password.as_ref()
    }

    /// Sets, changes or (with `None` or an empty text) removes the password.
    /// The data sheets move to a new working file: under a new key with a
    /// password, a plain one without. On an error nothing has changed.
    pub fn set_password(&mut self, password: Option<Password>) -> Result<()> {
        let password = password.filter(|p| !p.as_str().is_empty());
        if let Some(p) = &password {
            check_password(p.as_str())?;
        }
        if password.as_ref().map(Password::as_str) == self.password.as_ref().map(Password::as_str) {
            return Ok(());
        }
        let before = std::mem::replace(&mut self.password, password);
        let moved = self.rehouse_data();
        if moved.is_err() {
            self.password = before;
        }
        moved
    }

    /// Takes over the password of a workbook whose contents this one repeats
    /// (a comparison report, a marked copy), unless it has one already.
    pub fn keep_password_of(&mut self, password: Option<&Password>) -> Result<()> {
        match password {
            Some(p) if self.password.is_none() => self.set_password(Some(p.clone())),
            _ => Ok(()),
        }
    }

    /// `package` as it goes to disk: encrypted when there is a password.
    pub(crate) fn sealed(&self, package: Vec<u8>) -> Result<Vec<u8>> {
        match &self.password {
            Some(p) => encrypt(&Zeroizing::new(package), p.as_str()),
            None => Ok(package),
        }
    }
}

#[cfg(test)]
#[path = "crypt_tests.rs"]
mod tests;
