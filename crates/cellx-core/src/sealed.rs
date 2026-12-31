//! Files encrypted while they are written: the segments of an
//! `EncryptedPackage` ([MS-OFFCRYPTO] Agile, AES-256-CBC in 4,096-byte
//! segments with an IV each), readable and writable at any position without
//! holding the file in memory.
//!
//! A protected project is built in one, and so is every temporary CSV on its
//! way into DuckDB ([`TempText`]), which reads it under a `cellx-sealed://`
//! name through `duck_secure`.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Error, ErrorKind, Read, Result as IoResult, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use zeroize::Zeroizing;

use crate::crypt::{SegmentCipher, SEGMENT};
use crate::error::Result;
use crate::tempdir::WorkDir;

/// How much is decrypted or encrypted at a time: whole segments.
const BLOCK: usize = 64 * SEGMENT;

/// Encrypted segments in `inner` from `base` on, as the plain bytes.
pub(crate) struct Sealed<F> {
    inner: F,
    base: u64,
    cipher: SegmentCipher,
    /// Plain bytes in the file.
    len: u64,
    pos: u64,
    /// The plain bytes of block `at`, and whether they are still to be written.
    block: Zeroizing<Vec<u8>>,
    at: Option<u64>,
    dirty: bool,
}

impl<F: Read + Seek> Sealed<F> {
    /// Reads `len` plain bytes whose segments start at `base`.
    pub fn reader(inner: F, base: u64, cipher: SegmentCipher, len: u64) -> Self {
        Sealed { inner, base, cipher, len, pos: 0, block: Zeroizing::new(Vec::new()), at: None, dirty: false }
    }

    /// Decrypts block `index`, which has at least one byte.
    fn fetch(&mut self, index: u64) -> IoResult<()> {
        let start = index * BLOCK as u64;
        let plain = (self.len - start).min(BLOCK as u64) as usize;
        self.at = None;
        self.block.resize(plain.div_ceil(16) * 16, 0);
        self.inner.seek(SeekFrom::Start(self.base + start))?;
        self.inner.read_exact(&mut self.block)?;
        self.cipher.apply(start / SEGMENT as u64, &mut self.block, false).map_err(Error::other)?;
        self.block.truncate(plain);
        self.at = Some(index);
        Ok(())
    }
}

impl Sealed<File> {
    /// A new file under a random key.
    pub fn create(path: &Path) -> Result<Self> {
        let file = File::options().read(true).write(true).create(true).truncate(true).open(path)?;
        Ok(Self::reader(file, 0, SegmentCipher::random()?, 0))
    }

    /// The encrypted segments, their cipher and the plain length.
    pub fn into_parts(mut self) -> IoResult<(File, SegmentCipher, u64)> {
        self.store()?;
        Ok((self.inner, self.cipher, self.len))
    }

    fn store(&mut self) -> IoResult<()> {
        let (true, Some(index)) = (self.dirty, self.at) else { return Ok(()) };
        let start = index * BLOCK as u64;
        let mut out = std::mem::replace(&mut self.block, Zeroizing::new(Vec::new()));
        let whole = out.len().div_ceil(16) * 16;
        out.resize(whole, 0);
        self.cipher.apply(start / SEGMENT as u64, &mut out, true).map_err(Error::other)?;
        self.inner.seek(SeekFrom::Start(self.base + start))?;
        self.inner.write_all(&out)?;
        self.at = None;
        self.dirty = false;
        Ok(())
    }
}

impl<F: Read + Seek> Read for Sealed<F> {
    fn read(&mut self, buf: &mut [u8]) -> IoResult<usize> {
        if self.pos >= self.len || buf.is_empty() {
            return Ok(0);
        }
        debug_assert!(!self.dirty, "written files are read through into_parts");
        let index = self.pos / BLOCK as u64;
        if self.at != Some(index) {
            self.fetch(index)?;
        }
        let from = &self.block[(self.pos % BLOCK as u64) as usize..];
        let n = from.len().min(buf.len());
        buf[..n].copy_from_slice(&from[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Write for Sealed<File> {
    fn write(&mut self, buf: &[u8]) -> IoResult<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.pos > self.len {
            return Err(Error::new(ErrorKind::InvalidInput, "a gap in an encrypted file"));
        }
        let index = self.pos / BLOCK as u64;
        if self.at != Some(index) {
            self.store()?;
            if index * (BLOCK as u64) < self.len {
                self.fetch(index)?;
            } else {
                self.block = Zeroizing::new(Vec::with_capacity(BLOCK));
                self.at = Some(index);
            }
        }
        let offset = (self.pos % BLOCK as u64) as usize;
        let n = buf.len().min(BLOCK - offset);
        let end = offset + n;
        if self.block.len() < end {
            // Reserved at once: growing would leave plain copies behind.
            let more = BLOCK - self.block.len();
            self.block.reserve_exact(more);
            self.block.resize(end, 0);
        }
        self.block[offset..end].copy_from_slice(&buf[..n]);
        self.dirty = true;
        self.pos += n as u64;
        self.len = self.len.max(self.pos);
        Ok(n)
    }

    fn flush(&mut self) -> IoResult<()> {
        Ok(())
    }
}

impl<F> Seek for Sealed<F> {
    fn seek(&mut self, to: SeekFrom) -> IoResult<u64> {
        let to = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = to.ok_or_else(|| Error::new(ErrorKind::InvalidInput, "a position before the start"))?;
        Ok(self.pos)
    }
}

// ------------------------------------------------------- temporary text

/// A finished temporary file, for any number of readers.
pub(crate) struct Stored {
    file: Mutex<Sealed<File>>,
    len: u64,
}

impl Stored {
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn read_at(&self, at: u64, out: &mut [u8]) -> IoResult<()> {
        let mut file = self.file.lock().map_err(|_| Error::other("poisoned"))?;
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(out)
    }
}

const SCHEME: &str = "cellx-sealed://";

static STORED: LazyLock<Mutex<HashMap<PathBuf, Arc<Stored>>>> = LazyLock::new(Default::default);

/// The temporary file DuckDB knows as `path`.
pub(crate) fn find(path: &Path) -> Option<Arc<Stored>> {
    STORED.lock().ok()?.get(path).cloned()
}

/// A temporary text file, encrypted on disk with a key that is only in
/// memory. Its path is one only CellX's DuckDB connections and [`open`] can
/// read. It goes when this is dropped. (Within this crate also a plain one.)
pub struct TempText {
    name: PathBuf,
    _dir: WorkDir,
}

impl TempText {
    /// Writes the file with `write`. `ext` says what it is ("csv", "tsv").
    pub fn write<E: From<crate::error::CellxError>>(
        ext: &str,
        write: impl FnOnce(&mut (dyn Write + Send)) -> std::result::Result<(), E>,
    ) -> std::result::Result<TempText, E> {
        Self::write_in(TempSink::new(ext)?, write)
    }

    /// The same for a data store of its own: encrypted only when `protected`,
    /// so that a workbook without a password does not pay for it.
    pub(crate) fn write_for(protected: bool, ext: &str, write: impl FnOnce(&mut (dyn Write + Send)) -> Result<()>) -> Result<TempText> {
        Self::write_in(if protected { TempSink::new(ext)? } else { TempSink::plain(ext)? }, write)
    }

    fn write_in<E: From<crate::error::CellxError>>(
        mut sink: TempSink,
        write: impl FnOnce(&mut (dyn Write + Send)) -> std::result::Result<(), E>,
    ) -> std::result::Result<TempText, E> {
        write(&mut sink)?;
        Ok(sink.finish()?)
    }

    pub fn path(&self) -> &Path {
        &self.name
    }
}

impl std::ops::Deref for TempText {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.name
    }
}

impl Drop for TempText {
    fn drop(&mut self) {
        // Closed before its folder goes: Windows keeps open files.
        if let Ok(mut all) = STORED.lock() {
            all.remove(&self.name);
        }
    }
}

/// A [`TempText`] being written.
pub struct TempSink {
    file: SinkFile,
    dir: WorkDir,
    ext: String,
}

enum SinkFile {
    Sealed(Box<Sealed<File>>),
    Plain(PathBuf, BufWriter<File>),
}

fn clean_ext(ext: &str) -> String {
    let usable = !ext.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric());
    if usable { ext.to_ascii_lowercase() } else { "csv".into() }
}

impl TempSink {
    pub fn new(ext: &str) -> Result<TempSink> {
        let dir = WorkDir::new()?;
        let file = Sealed::create(&dir.path().join("text.sealed"))?;
        Ok(TempSink { file: SinkFile::Sealed(Box::new(file)), dir, ext: clean_ext(ext) })
    }

    fn plain(ext: &str) -> Result<TempSink> {
        let (dir, ext) = (WorkDir::new()?, clean_ext(ext));
        let path = dir.path().join(format!("text.{ext}"));
        let file = BufWriter::with_capacity(1 << 20, File::create(&path)?);
        Ok(TempSink { file: SinkFile::Plain(path, file), dir, ext })
    }

    pub fn finish(self) -> Result<TempText> {
        let file = match self.file {
            SinkFile::Sealed(file) => *file,
            SinkFile::Plain(path, mut file) => {
                file.flush()?;
                return Ok(TempText { name: path, _dir: self.dir });
            }
        };
        static ID: AtomicU64 = AtomicU64::new(1);
        let name = PathBuf::from(format!("{SCHEME}temp/{}.{}", ID.fetch_add(1, Ordering::Relaxed), self.ext));
        let (file, cipher, len) = file.into_parts()?;
        let stored = Stored { file: Mutex::new(Sealed::reader(file, 0, cipher, len)), len };
        if let Ok(mut all) = STORED.lock() {
            all.insert(name.clone(), Arc::new(stored));
        }
        Ok(TempText { name, _dir: self.dir })
    }
}

impl Write for TempSink {
    fn write(&mut self, buf: &[u8]) -> IoResult<usize> {
        match &mut self.file {
            SinkFile::Sealed(file) => file.write(buf),
            SinkFile::Plain(_, file) => file.write(buf),
        }
    }

    fn flush(&mut self) -> IoResult<()> {
        Ok(())
    }
}

/// Opens a file for reading, whether it is a [`TempText`] or one on disk.
pub fn open(path: &Path) -> IoResult<Box<dyn Read>> {
    if !path.as_os_str().as_encoded_bytes().starts_with(SCHEME.as_bytes()) {
        return Ok(Box::new(File::open(path)?));
    }
    let file = find(path).ok_or_else(|| Error::from(ErrorKind::NotFound))?;
    Ok(Box::new(StoredReader { file, pos: 0 }))
}

struct StoredReader {
    file: Arc<Stored>,
    pos: u64,
}

impl Read for StoredReader {
    fn read(&mut self, buf: &mut [u8]) -> IoResult<usize> {
        let n = usize::try_from(self.file.len - self.pos).unwrap_or(usize::MAX).min(buf.len());
        self.file.read_at(self.pos, &mut buf[..n])?;
        self.pos += n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written in odd pieces with patches behind, as a zip is.
    #[test]
    fn what_is_written_anywhere_reads_back_and_is_not_on_disk() {
        let dir = WorkDir::new().unwrap();
        let path = dir.path().join("x");
        let mut f = Sealed::create(&path).unwrap();
        let mut expected: Vec<u8> = Vec::new();
        for i in 0..40_000u32 {
            let line = format!("SECRET-{i},");
            f.write_all(line.as_bytes()).unwrap();
            expected.extend_from_slice(line.as_bytes());
        }
        for at in [3u64, SEGMENT as u64 - 2, BLOCK as u64 - 3, expected.len() as u64 - 4] {
            f.seek(SeekFrom::Start(at)).unwrap();
            f.write_all(b"PATCH").unwrap();
            let end = at as usize + 5;
            expected.resize(expected.len().max(end), 0);
            expected[at as usize..end].copy_from_slice(b"PATCH");
            f.seek(SeekFrom::End(0)).unwrap();
        }
        f.seek(SeekFrom::Current(1)).unwrap();
        assert!(f.write(b"gap").is_err());
        let (file, cipher, len) = f.into_parts().unwrap();
        assert_eq!(len, expected.len() as u64);
        let mut back = Vec::new();
        let mut r = Sealed::reader(file, 0, cipher, len);
        r.read_to_end(&mut back).unwrap();
        assert!(back == expected);
        r.seek(SeekFrom::Start(BLOCK as u64 - 1)).unwrap();
        let mut two = [0; 2];
        r.read_exact(&mut two).unwrap();
        assert_eq!(two, expected[BLOCK - 1..BLOCK + 1]);
        let disk = std::fs::read(&path).unwrap();
        assert_eq!(disk.len(), expected.len().div_ceil(16) * 16);
        assert!(!disk.windows(7).any(|w| w == b"SECRET-"));
    }

    #[test]
    fn a_temporary_text_goes_with_its_owner() {
        let t = TempText::write::<crate::error::CellxError>("csv", |w| Ok(w.write_all(b"a,b\n1,2\n")?)).unwrap();
        let (name, dir) = (t.path().to_path_buf(), t._dir.path().to_path_buf());
        let mut text = String::new();
        open(&name).unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "a,b\n1,2\n");
        assert!(dir.exists());
        drop(t);
        assert!(!dir.exists());
        assert!(open(&name).is_err());

        let plain = TempText::write_for(false, "TSV", |w| Ok(w.write_all(b"a")?)).unwrap();
        let path = plain.path().to_path_buf();
        assert_eq!(path.extension().unwrap(), "tsv");
        assert_eq!(std::fs::read(&path).unwrap(), b"a");
        drop(plain);
        assert!(!path.exists());
    }
}
