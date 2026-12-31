//! DuckDB databases whose files are encrypted: the Rust side of
//! `native/duck_secure.cpp`, and the key of a working file.
//!
//! A protected workbook's data is in a file attached with a random 256-bit
//! key (AES-256-GCM, blocks and WAL), and `temp_file_encryption` covers what
//! DuckDB spills. The key is only in memory and inside the encrypted project
//! file; what a crash leaves on disk can no longer be read.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;
use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use duckdb::Connection;
use libduckdb_sys as ffi;
use zeroize::Zeroizing;

use crate::error::{CellxError, Result};
use crate::sealed;

/// The name a protected workbook's data file is attached under.
const ATTACHED: &str = "_cellx_file";

/// The random key of one working file, as base64. Never printed.
#[derive(Clone)]
pub(crate) struct FileKey(Arc<Zeroizing<String>>);

impl FileKey {
    pub fn random() -> Result<FileKey> {
        Ok(Self::of(&crate::crypt::random(32)?))
    }

    fn of(key: &[u8]) -> FileKey {
        FileKey(Arc::new(Zeroizing::new(B64.encode(key))))
    }

    /// The key a project keeps beside its encrypted data file.
    pub fn parse(bytes: &[u8]) -> Result<FileKey> {
        match B64.decode(bytes).map(Zeroizing::new) {
            Ok(key) if key.len() == 32 => Ok(Self::of(&key)),
            _ => Err(CellxError::Encryption("데이터 파일의 키가 손상되었습니다".into())),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for FileKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileKey(***)")
    }
}

/// An open DuckDB, closed when its last user drops it.
pub(crate) struct Database(ffi::duckdb_database);

// The handle is only passed to `duckdb_connect` (which locks) and closed once.
unsafe impl Send for Database {}
unsafe impl Sync for Database {}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, and closed only here.
        unsafe { ffi::duckdb_close(&mut self.0) }
    }
}

#[repr(C)]
struct Callbacks {
    random: extern "C" fn(*mut u8, u64) -> i32,
    open: extern "C" fn(*const c_char, u64, *mut u64) -> *mut c_void,
    read: extern "C" fn(*mut c_void, u64, *mut u8, u64) -> i32,
    close: extern "C" fn(*mut c_void),
}

unsafe extern "C" {
    fn cellx_secure_database(database: ffi::duckdb_database, calls: *const Callbacks) -> i32;
}

/// Opens a database (`None`: in memory) that can write encrypted files and
/// read sealed temporary files.
pub(crate) fn open(path: Option<&Path>) -> Result<(Connection, Arc<Database>)> {
    let name = match path {
        Some(p) => p.to_str().ok_or_else(|| CellxError::InvalidName(p.display().to_string()))?,
        None => ":memory:",
    };
    let name = CString::new(name).map_err(|_| CellxError::InvalidName(name.to_string()))?;
    let mut raw: ffi::duckdb_database = std::ptr::null_mut();
    let mut message: *mut c_char = std::ptr::null_mut();
    // SAFETY: the pointers are valid for the call; the message is freed as DuckDB asks.
    let state = unsafe { ffi::duckdb_open_ext(name.as_ptr(), &mut raw, std::ptr::null_mut(), &mut message) };
    if state != ffi::DuckDBSuccess {
        let text = (!message.is_null()).then(|| {
            // SAFETY: a NUL-terminated string DuckDB allocated for this call.
            let text = unsafe { CStr::from_ptr(message) }.to_string_lossy().into_owned();
            unsafe { ffi::duckdb_free(message.cast()) };
            text
        });
        return Err(duckdb::Error::DuckDBFailure(ffi::Error::new(state), text).into());
    }
    let database = Arc::new(Database(raw));
    let calls = Callbacks { random, open: open_sealed, read: read_sealed, close: close_sealed };
    // SAFETY: `raw` is open, and the callbacks are copied, not kept by address.
    if unsafe { cellx_secure_database(raw, &calls) } != 0 {
        return Err(CellxError::Encryption("데이터 엔진의 암호화를 준비하지 못했습니다".into()));
    }
    // SAFETY: `raw` outlives the connections: a DataStore keeps `database` beside them.
    let conn = unsafe { Connection::open_from_raw(raw) }?;
    Ok((conn, database))
}

fn literal(path: &Path) -> Result<String> {
    let text = path.to_str().ok_or_else(|| CellxError::InvalidName(path.display().to_string()))?;
    Ok(text.replace('\'', "''"))
}

/// Attaches the file at `path` as `name`, encrypted when there is a `key`.
pub(crate) fn attach(conn: &Connection, path: &Path, name: &str, key: Option<&FileKey>) -> Result<()> {
    let path = literal(path)?;
    let Some(key) = key else {
        conn.execute_batch(&format!("ATTACH '{path}' AS {name};"))?;
        return Ok(());
    };
    let sql = Zeroizing::new(format!("ATTACH '{path}' AS {name} (ENCRYPTION_KEY '{}', ENCRYPTION_CIPHER 'GCM');", key.as_str()));
    // DuckDB's message could quote the statement, and so the key.
    conn.execute_batch(&sql).map_err(|_| CellxError::Encryption("암호화한 데이터 파일을 열지 못했습니다".into()))
}

/// Makes a protected workbook's data file the database of this connection.
pub(crate) fn attach_working_file(conn: &Connection, path: &Path, key: &FileKey) -> Result<()> {
    attach(conn, path, ATTACHED, Some(key))?;
    use_working_file(conn)
}

/// The same for a further connection to a database that has the file attached.
pub(crate) fn use_working_file(conn: &Connection) -> Result<()> {
    Ok(conn.execute_batch(&format!("USE {ATTACHED};"))?)
}

// ------------------------------------------------- called by DuckDB
// A panic must not cross into C++: these have no path to one but `catch`.

#[cfg(test)]
static RANDOM_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

extern "C" fn random(out: *mut u8, len: u64) -> i32 {
    #[cfg(test)]
    RANDOM_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // SAFETY: DuckDB passes a buffer of `len` bytes.
    let out = unsafe { std::slice::from_raw_parts_mut(out, len as usize) };
    i32::from(getrandom::fill(out).is_err())
}

extern "C" fn open_sealed(path: *const c_char, len: u64, size: *mut u64) -> *mut c_void {
    // SAFETY: DuckDB passes a string of `len` bytes and a place for the size.
    let path = unsafe { std::slice::from_raw_parts(path.cast::<u8>(), len as usize) };
    let found = std::panic::catch_unwind(|| std::str::from_utf8(path).ok().and_then(|p| sealed::find(Path::new(p)))).ok().flatten();
    let Some(file) = found else { return std::ptr::null_mut() };
    unsafe { *size = file.len() };
    Arc::into_raw(file) as *mut c_void
}

extern "C" fn read_sealed(file: *mut c_void, at: u64, out: *mut u8, len: u64) -> i32 {
    // SAFETY: `file` came from `open_sealed` and is not closed yet.
    let file = unsafe { &*(file as *const sealed::Stored) };
    let out = unsafe { std::slice::from_raw_parts_mut(out, len as usize) };
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| file.read_at(at, out)));
    i32::from(!matches!(read, Ok(Ok(()))))
}

extern "C" fn close_sealed(file: *mut c_void) {
    // SAFETY: takes back the count `open_sealed` gave away.
    drop(unsafe { Arc::from_raw(file as *const sealed::Stored) });
}

#[cfg(test)]
#[path = "duck_secure_tests.rs"]
mod tests;
