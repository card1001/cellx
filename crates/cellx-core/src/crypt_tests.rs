//! The files under `tests/fixtures/encrypted` come from other implementations:
//! LibreOffice 24.2 (`libreoffice.xlsx`, Standard) and msoffcrypto-tool 6.1.2
//! (`agile-msoffcrypto.xlsx`). The other key sizes and hashes were written by a
//! script and read back with msoffcrypto-tool before they were committed.

use std::path::PathBuf;

use super::*;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/encrypted").join(name)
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
    let altered = write_container(&container.info, &package).unwrap();
    let e = decrypt(&altered, Some("비밀번호123!")).unwrap_err();
    assert!(e.to_string().contains("무결성"), "{e}");
    // Cut short: an error, not a partial file.
    let short = write_container(&container.info, &container.package[..100]).unwrap();
    assert!(decrypt(&short, Some("비밀번호123!")).is_err());
}

#[test]
fn a_hostile_spin_count_is_refused_at_once() {
    let bytes = std::fs::read(fixture("agile-aes128-sha1.xlsx")).unwrap();
    let container = read_container(&bytes).unwrap().unwrap();
    let text = String::from_utf8_lossy(&container.info[8..]).replace("spinCount=\"1000\"", "spinCount=\"4294967295\"");
    let mut info = container.info[..8].to_vec();
    info.extend_from_slice(text.as_bytes());
    let hostile = write_container(&info, &container.package).unwrap();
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
    let empty = write_container(&[4, 0, 4, 0], &[]).unwrap();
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

    // Data sheets and a password exclude each other.
    let csv = dir.join("d.csv");
    std::fs::write(&csv, "a\n1\n").unwrap();
    back.import_data(&csv, "표").unwrap();
    assert!(project::save_project(&mut back, &path).is_err());
    assert!(back.save_xlsx_with_data_sheets(&dir.join("d.xlsx"), None).is_err());
    assert!(!dir.join("d.xlsx").exists());
    back.set_password(None).unwrap();
    assert!(back.set_password(Some(Password::new("암호"))).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}
