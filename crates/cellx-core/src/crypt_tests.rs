//! The files under `tests/fixtures/encrypted` come from other implementations:
//! LibreOffice 24.2 (`libreoffice.xlsx`, Standard) and msoffcrypto-tool 6.1.2
//! (`agile-msoffcrypto.xlsx`). The other key sizes and hashes were written by a
//! script and read back with msoffcrypto-tool before they were committed.

use std::path::PathBuf;

use super::*;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/encrypted").join(name)
}

/// A compound file with these two streams as they are.
fn container_of(info: &[u8], package: &[u8]) -> Vec<u8> {
    let mut file = cfb::CompoundFile::create_with_version(cfb::Version::V3, Cursor::new(Vec::new())).unwrap();
    file.create_stream("/EncryptedPackage").unwrap().write_all(package).unwrap();
    write_streams(&mut file, info).unwrap();
    file.into_inner().into_inner()
}

/// The same bytes opened as a file, a block at a time.
fn stream(bytes: &[u8], password: Option<&str>) -> Result<Vec<u8>> {
    let dir = crate::tempdir::WorkDir::new().unwrap();
    let path = dir.path().join("package");
    std::fs::write(&path, bytes).unwrap();
    let mut out = Vec::new();
    open_package(&path, password)?.expect("encrypted").read_to_end(&mut out).unwrap();
    Ok(out)
}

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cellx-crypt-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const FILES: [(&str, &str); 6] = [
    ("agile-msoffcrypto.xlsx", "비밀번호123!"),
    ("agile-aes128-sha1.xlsx", "암호 pass"),
    ("agile-aes192-sha256.xlsx", "암호 pass"),
    ("agile-aes256-sha384.xlsx", "암호 pass"),
    ("standard-aes128.xlsx", "표준암호"),
    ("libreoffice.xlsx", "오피스암호"),
];

#[test]
fn files_of_other_implementations_open() {
    for (name, password) in FILES {
        let path = fixture(name);
        assert!(matches!(Workbook::open_xlsx(&path), Err(CellxError::PasswordRequired)), "{name}");
        assert!(
            matches!(Workbook::open_xlsx_with_password(&path, Some("틀린 암호")), Err(CellxError::PasswordWrong)),
            "{name}"
        );
        let wb = Workbook::open_xlsx_with_password(&path, Some(password)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(wb.input(0, 1, 1).unwrap(), "암호화 시험", "{name}");
        assert_eq!(wb.input(0, 3, 1).unwrap(), "=A2*2", "{name}");
        assert_eq!(wb.password().map(Password::as_str), Some(password), "{name}");
    }
}

#[test]
fn an_altered_package_fails_the_integrity_check() {
    let bytes = std::fs::read(fixture("agile-msoffcrypto.xlsx")).unwrap();
    let container = read_container(&bytes).unwrap().unwrap();
    let mut package = container.package.clone();
    let at = package.len() - 40;
    package[at] ^= 1;
    let altered = container_of(&container.info, &package);
    let e = decrypt(&altered, Some("비밀번호123!")).unwrap_err();
    assert!(e.to_string().contains("무결성"), "{e}");
    // Cut short: an error, not a partial file.
    let short = container_of(&container.info, &container.package[..100]);
    assert!(decrypt(&short, Some("비밀번호123!")).is_err());
}

#[test]
fn a_hostile_spin_count_is_refused_at_once() {
    let bytes = std::fs::read(fixture("agile-aes128-sha1.xlsx")).unwrap();
    let container = read_container(&bytes).unwrap().unwrap();
    let text = String::from_utf8_lossy(&container.info[8..]).replace("spinCount=\"1000\"", "spinCount=\"4294967295\"");
    let mut info = container.info[..8].to_vec();
    info.extend_from_slice(text.as_bytes());
    let hostile = container_of(&info, &container.package);
    let start = std::time::Instant::now();
    let e = decrypt(&hostile, Some("암호 pass")).unwrap_err();
    assert!(e.to_string().contains("반복"), "{e}");
    assert!(start.elapsed().as_secs() < 2);
}

#[test]
fn damaged_containers_are_errors() {
    let mut bytes = OLE_MAGIC.to_vec();
    bytes.resize(2000, 0xff);
    assert!(decrypt(&bytes, Some("x")).is_err());
    assert!(decrypt(b"PK\x03\x04", Some("x")).unwrap().is_none());
    let empty = container_of(&[4, 0, 4, 0], &[]);
    assert!(decrypt(&empty, Some("x")).is_err());
}

#[test]
fn a_password_stays_on_saves_and_can_be_changed_and_removed() {
    let dir = dir("save");
    let path = dir.join("보호.xlsx");
    let mut wb = Workbook::new().unwrap();
    wb.set_input(0, 1, 1, "비밀 내용").unwrap();
    assert!(wb.set_password(Some(Password::new("a".repeat(256)))).is_err());
    wb.set_password(Some(Password::new("한글 암호 1"))).unwrap();
    wb.save_xlsx(&path).unwrap();
    let first = std::fs::read(&path).unwrap();
    assert!(is_encrypted(&first));
    let mut back = Workbook::open_xlsx_with_password(&path, Some("한글 암호 1")).unwrap();
    assert_eq!(back.input(0, 1, 1).unwrap(), "비밀 내용");
    back.save_xlsx(&path).unwrap();
    assert!(is_encrypted(&std::fs::read(&path).unwrap()));
    // Fresh salts and keys every time.
    wb.save_xlsx(&path).unwrap();
    assert_ne!(std::fs::read(&path).unwrap(), first);
    back.save_xlsx_with_data_sheets(&path, None).unwrap();
    assert!(is_encrypted(&std::fs::read(&path).unwrap()));
    back.set_password(Some(Password::new("new"))).unwrap();
    back.save_xlsx(&path).unwrap();
    assert!(matches!(Workbook::open_xlsx_with_password(&path, Some("한글 암호 1")), Err(CellxError::PasswordWrong)));
    back.set_password(None).unwrap();
    back.save_xlsx(&path).unwrap();
    assert!(!is_encrypted(&std::fs::read(&path).unwrap()));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file is left");
    assert_eq!(format!("{:?}", Password::new("secret")), "Password(***)");
    // For a check with another implementation, by hand.
    if let Ok(out) = std::env::var("CELLX_CRYPT_OUT") {
        std::fs::write(out, &first).unwrap();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn projects_are_encrypted_without_a_data_file() {
    use crate::project;
    let dir = dir("project");
    let path = dir.join("보호.cellx");
    let mut wb = Workbook::new().unwrap();
    wb.set_input(0, 1, 1, "비밀 내용").unwrap();
    wb.set_password(Some(Password::new("암호"))).unwrap();
    project::save_project(&mut wb, &path).unwrap();
    assert!(wb.data_path().is_none(), "no database file for a protected workbook");
    assert!(is_encrypted(&std::fs::read(&path).unwrap()));
    assert!(matches!(project::open_project(&path), Err(CellxError::PasswordRequired)));
    assert!(matches!(project::read_reports(&path), Err(CellxError::PasswordRequired)));
    assert!(matches!(project::open_project_with_password(&path, Some("x")), Err(CellxError::PasswordWrong)));
    let (mut back, _) = project::open_project_with_password(&path, Some("암호")).unwrap();
    assert_eq!(back.input(0, 1, 1).unwrap(), "비밀 내용");
    project::save_project(&mut back, &path).unwrap();
    assert!(is_encrypted(&std::fs::read(&path).unwrap()));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

    std::fs::remove_dir_all(&dir).unwrap();
}

/// Every kind of file reads the same whole and a block at a time, and a
/// package written a block at a time reads whole.
#[test]
fn packages_stream() {
    for name in ["libreoffice.xlsx", "agile-aes128-sha1.xlsx", "agile-msoffcrypto.xlsx"] {
        let bytes = std::fs::read(fixture(name)).unwrap();
        let password = "암호 pass";
        let (Ok(Some(whole)), Ok(streamed)) = (decrypt(&bytes, Some(password)), stream(&bytes, Some(password))) else {
            // Its password is another one: then both say so.
            assert!(matches!(decrypt(&bytes, Some(password)), Err(CellxError::PasswordWrong)), "{name}");
            assert!(matches!(stream(&bytes, Some(password)), Err(CellxError::PasswordWrong)), "{name}");
            continue;
        };
        assert!(*whole == streamed, "{name}");
        assert!(matches!(stream(&bytes, None), Err(CellxError::PasswordRequired)));
    }

    let dir = dir("stream");
    let path = dir.join("p");
    for (size, excel) in [(0usize, true), (15, false), (16, true), (300_001, false), (3_000_000, true)] {
        let plain: Vec<u8> = (0..size).map(|i| (i * 7 % 251) as u8).collect();
        let password = Password::new("암호");
        write_sealed_file(&path, &password, excel, |mut out| Ok(out.write_all(&plain).map(|_| out)?)).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(*decrypt(&bytes, Some("암호")).unwrap().unwrap() == plain, "{size}");
        assert!(stream(&bytes, Some("암호")).unwrap() == plain, "{size}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file is left");
        if size > 100_000 {
            let mut altered = bytes.clone();
            let middle = altered.len() / 2;
            altered[middle] ^= 1;
            let e = stream(&altered, Some("암호")).unwrap_err();
            assert!(e.to_string().contains("무결성"), "{e}");
        }
    }
    // A failure leaves the file that was there.
    let before = std::fs::read(&path).unwrap();
    assert!(write_sealed_file(&path, &Password::new("a"), false, |_| Err(damaged())).is_err());
    assert!(std::fs::read(&path).unwrap() == before);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}
