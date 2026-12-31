//! 파일을 열어 그대로 저장했을 때 없어지는 것을 찾습니다.
//!
//! 시험 파일(`fixtures/roundtrip`)을 열고 저장한 뒤 뜻으로 비교해, 손실이 모두
//! `fixtures/roundtrip/known_losses.txt`에 이유와 함께 적힌 것인지 봅니다. 목록에 있지만 이제 일어나지 않는
//! 손실도 실패입니다: 그 줄을 지우세요. 새 손실을 목록에 더하는 것은 마지막 방법입니다.
//!
//! 살펴볼 때: `CELLX_ROUNDTRIP_OUT=폴더`면 저장한 파일과 손실 전체를 그 폴더에 쓰고,
//! `CELLX_ROUNDTRIP_FILES=a.xlsx:b.xlsx`면 시험 파일 대신 그 파일들을 봅니다.

#[path = "xlsx_roundtrip/compare.rs"]
mod compare;

use compare::{facts, losses, Difference, Package, Schema};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn files() -> Vec<PathBuf> {
    if let Ok(list) = std::env::var("CELLX_ROUNDTRIP_FILES") {
        return list.split(':').map(PathBuf::from).collect();
    }
    let mut out = Vec::new();
    for dir in [fixtures(), fixtures().join("roundtrip")] {
        out.extend(std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("xlsx" | "xlsm"))));
    }
    out.sort();
    out
}

fn reopen(bytes: &[u8]) -> Vec<u8> {
    cellx_core::Workbook::from_xlsx_package(bytes, "Book1").expect("열기").xlsx_bytes().expect("저장")
}

fn name(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().to_string()
}

fn describe(d: &Difference) -> String {
    let short = |s: &str| s.chars().take(90).collect::<String>().replace('\n', "⏎");
    match &d.after {
        None => format!("- {} = {}", d.path, short(&d.before)),
        Some(a) => format!("~ {} = {} → {}", d.path, short(&d.before), short(a)),
    }
}

#[test]
fn opening_and_saving_loses_only_what_is_listed() {
    let schema = Schema::load();
    let known: BTreeMap<&str, &str> = include_str!("fixtures/roundtrip/known_losses.txt")
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| l.split_once('\t').unwrap_or_else(|| panic!("이유가 없음: {l}")))
        .collect();
    let out = std::env::var("CELLX_ROUNDTRIP_OUT").ok().map(PathBuf::from);
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut unexpected = Vec::new();
    for path in files() {
        let bytes = std::fs::read(&path).unwrap();
        let saved = reopen(&bytes);
        let (before, after) = (facts(&bytes, &schema), facts(&saved, &schema));
        let lost = losses(&before, &after);
        if let Some(dir) = &out {
            std::fs::write(dir.join(name(&path)), &saved).unwrap();
            let mut report: Vec<String> = lost.iter().map(describe).collect();
            report.extend(losses(&after, &before).iter().filter(|d| d.after.is_none()).map(|d| describe(d).replacen('-', "+", 1)));
            std::fs::write(dir.join(format!("{}.txt", name(&path))), report.join("\n")).unwrap();
        }
        for d in &lost {
            match known.get_key_value(d.pattern.as_str()) {
                Some((k, _)) => {
                    seen.insert(k);
                }
                None => unexpected.push(format!("{}: {}", name(&path), describe(d))),
            }
        }
    }
    assert!(unexpected.is_empty(), "목록에 없는 손실 {}개:\n{}", unexpected.len(), unexpected.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
    if std::env::var("CELLX_ROUNDTRIP_FILES").is_err() {
        let gone: Vec<&str> = known.keys().filter(|k| !seen.contains(**k)).copied().collect();
        assert!(gone.is_empty(), "이제 없어지지 않습니다. known_losses.txt에서 지우세요:\n{}", gone.join("\n"));
    }
}

/// 저장한 파일은 원본에 없던 잘못(깨진 관계, 스키마 순서 등)이 없어야 하고, 다시 저장해도 같은 내용입니다.
#[test]
fn saved_files_are_sound_and_stable() {
    let schema = Schema::load();
    let mut errors = Vec::new();
    for path in files() {
        let bytes = std::fs::read(&path).unwrap();
        let saved = reopen(&bytes);
        let original: BTreeSet<String> = Package::open(&bytes).problems(&schema).into_iter().collect();
        errors.extend(Package::open(&saved).problems(&schema).into_iter().filter(|e| !original.contains(e)).map(|e| format!("{}: {e}", name(&path))));
        let once = facts(&saved, &schema);
        let twice = facts(&reopen(&saved), &schema);
        errors.extend(losses(&once, &twice).iter().map(|d| format!("{}: 두 번째 저장 {}", name(&path), describe(d))));
    }
    assert!(errors.is_empty(), "{}개:\n{}", errors.len(), errors.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
}
