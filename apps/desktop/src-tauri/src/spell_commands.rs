//! 검토 → 맞춤법 검사. The dictionaries are the bundled en_US one and any pair
//! the user loads; loaded pairs and the user's own words are kept in the
//! `spelling` folder of the app's settings. Nothing leaves the computer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use cellx_core::spell::{Dictionary, Script, SpellOptions, SpellScope, SpellSession, SpellStep, Speller};
use cellx_core::workbook::{CellRange, RecalcStats};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::commands::{edit, read, AppState, CmdResult};

const EN_US_AFF: &[u8] = include_bytes!("../dictionaries/en_US/en_US.aff");
const EN_US_DIC: &[u8] = include_bytes!("../dictionaries/en_US/en_US.dic");
const EN_US_LICENSE: &str = include_str!("../dictionaries/en_US/LICENSE.txt");
/// Cells looked at per call, so the check can be cancelled between calls.
const CHUNK: usize = 2000;
/// Largest dictionary file read.
const MAX_FILE: u64 = 100 * 1024 * 1024;
const USER_WORDS: &str = "user-dictionary.txt";

#[derive(Default)]
pub struct SpellState(parking_lot::Mutex<Inner>);

#[derive(Default)]
struct Inner {
    speller: Option<Speller>,
    session: Option<SpellSession>,
    /// 모두 건너뛰기, until the app closes.
    ignored: HashSet<String>,
}

#[derive(Serialize)]
pub struct SpellDictionary {
    script: Script,
    /// False for the bundled one.
    loaded: bool,
    /// The file uses rules that are not applied.
    partial: bool,
}

#[derive(Serialize)]
pub struct SpellInfo {
    dictionaries: Vec<SpellDictionary>,
    user_words: usize,
    folder: String,
}

fn folder(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_config_dir().map_err(|e| e.to_string())?.join("spelling"))
}

fn pair(folder: &Path, script: Script) -> (PathBuf, PathBuf) {
    (folder.join(format!("{}.aff", script.key())), folder.join(format!("{}.dic", script.key())))
}

fn read_file(path: &Path) -> CmdResult<Vec<u8>> {
    let size = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if size > MAX_FILE {
        return Err(format!("사전 파일이 너무 큽니다(100 MB까지): {}", path.display()));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn load(folder: &Path) -> CmdResult<Speller> {
    let mut speller = Speller::default();
    for script in Script::ALL {
        let (aff, dic) = pair(folder, script);
        if aff.exists() && dic.exists() {
            let d = Dictionary::parse(&read_file(&aff)?, &read_file(&dic)?)?;
            speller.dictionaries.insert(script, d.into());
        }
    }
    if !speller.dictionaries.contains_key(&Script::Latin) {
        speller.add_dictionary(Dictionary::parse(EN_US_AFF, EN_US_DIC)?);
    }
    if let Ok(text) = std::fs::read_to_string(folder.join(USER_WORDS)) {
        speller.user_words = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    }
    Ok(speller)
}

fn info(folder: &Path, speller: &Speller) -> SpellInfo {
    let dictionaries = Script::ALL
        .into_iter()
        .filter(|s| speller.dictionaries.contains_key(s))
        .map(|script| SpellDictionary {
            script,
            loaded: pair(folder, script).0.exists(),
            partial: !speller.dictionaries[&script].unsupported.is_empty(),
        })
        .collect();
    SpellInfo { dictionaries, user_words: speller.user_words.len(), folder: folder.display().to_string() }
}

fn ready<'a>(inner: &'a mut Inner, folder: &Path) -> CmdResult<&'a Speller> {
    if inner.speller.is_none() {
        inner.speller = Some(load(folder)?);
    }
    Ok(inner.speller.as_ref().expect("just loaded"))
}

const NOT_STARTED: &str = "맞춤법 검사를 다시 시작하세요.";

/// Starts a check of `ranges`, or of the whole sheet from `row`, `col`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn spell_start(
    app: AppHandle,
    state: State<'_, AppState>,
    spell: State<'_, SpellState>,
    sheet: u32,
    row: i32,
    col: i32,
    ranges: Option<Vec<CellRange>>,
    options: SpellOptions,
) -> CmdResult<SpellInfo> {
    let folder = folder(&app)?;
    let mut inner = spell.0.lock();
    let speller = ready(&mut inner, &folder)?;
    let info = info(&folder, speller);
    let scope = match ranges {
        Some(ranges) => SpellScope::Ranges(ranges),
        None => SpellScope::Sheet { row, col },
    };
    inner.session = Some(read(&state, |wb| SpellSession::new(wb, sheet, scope, options))?);
    Ok(info)
}

#[tauri::command]
pub async fn spell_next(state: State<'_, AppState>, spell: State<'_, SpellState>) -> CmdResult<SpellStep> {
    let mut inner = spell.0.lock();
    let Inner { speller: Some(speller), session: Some(session), ignored } = &mut *inner else { return Err(NOT_STARTED.into()) };
    read(&state, |wb| session.next(wb, speller, ignored, CHUNK))
}

#[derive(serde::Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum SpellAct {
    Ignore,
    IgnoreAll,
    Add,
    Wrap,
}

#[tauri::command]
pub async fn spell_act(app: AppHandle, spell: State<'_, SpellState>, act: SpellAct) -> CmdResult<()> {
    let folder = folder(&app)?;
    let mut inner = spell.0.lock();
    let Inner { speller: Some(speller), session: Some(session), ignored } = &mut *inner else { return Err(NOT_STARTED.into()) };
    match act {
        SpellAct::Ignore => session.ignore(),
        SpellAct::Wrap => session.wrap(),
        SpellAct::IgnoreAll => ignored.extend(session.current_word().map(str::to_string)),
        SpellAct::Add => {
            if let Some(word) = session.current_word() {
                speller.user_words.insert(word.replace('’', "'"));
                let mut words: Vec<&str> = speller.user_words.iter().map(String::as_str).collect();
                words.sort_unstable();
                std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
                std::fs::write(folder.join(USER_WORDS), words.join("\n") + "\n").map_err(|e| e.to_string())?;
                session.forget();
            }
        }
    }
    Ok(())
}

/// 변경 and 모두 변경. Returns the cells changed.
#[tauri::command]
pub async fn spell_change(
    state: State<'_, AppState>,
    spell: State<'_, SpellState>,
    to: String,
    all: bool,
) -> CmdResult<(usize, RecalcStats)> {
    let mut inner = spell.0.lock();
    let Some(session) = inner.session.as_mut() else { return Err(NOT_STARTED.into()) };
    edit(&state, |wb| if all { session.change_all(wb, &to) } else { session.change(wb, &to).map(|s| (1, s)) })
}

/// Copies a `.aff`/`.dic` pair into the settings folder; it replaces the
/// dictionary of the same script.
#[tauri::command]
pub async fn spell_load_dictionary(app: AppHandle, spell: State<'_, SpellState>, path: String) -> CmdResult<SpellInfo> {
    let picked = PathBuf::from(path);
    let (aff, dic) = (picked.with_extension("aff"), picked.with_extension("dic"));
    if !aff.exists() || !dic.exists() {
        return Err("같은 폴더에 이름이 같은 .aff 파일과 .dic 파일이 모두 있어야 합니다.".into());
    }
    let (aff, dic) = (read_file(&aff)?, read_file(&dic)?);
    let parsed = Dictionary::parse(&aff, &dic)?;
    let folder = folder(&app)?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let (to_aff, to_dic) = pair(&folder, Script::of_dictionary(&parsed));
    std::fs::write(to_aff, aff).map_err(|e| e.to_string())?;
    std::fs::write(to_dic, dic).map_err(|e| e.to_string())?;
    let mut inner = spell.0.lock();
    ready(&mut inner, &folder)?;
    let speller = inner.speller.as_mut().expect("ready");
    speller.add_dictionary(parsed);
    let info = info(&folder, speller);
    if let Some(session) = inner.session.as_mut() {
        session.forget();
    }
    Ok(info)
}

/// Removes a loaded dictionary; Latin script goes back to the bundled one.
#[tauri::command]
pub async fn spell_remove_dictionary(app: AppHandle, spell: State<'_, SpellState>, script: Script) -> CmdResult<SpellInfo> {
    let folder = folder(&app)?;
    let (aff, dic) = pair(&folder, script);
    for file in [aff, dic] {
        if file.exists() {
            std::fs::remove_file(&file).map_err(|e| e.to_string())?;
        }
    }
    let speller = load(&folder)?;
    let info = info(&folder, &speller);
    let mut inner = spell.0.lock();
    inner.speller = Some(speller);
    if let Some(session) = inner.session.as_mut() {
        session.forget();
    }
    Ok(info)
}

#[tauri::command]
pub async fn spell_license() -> CmdResult<String> {
    Ok(EN_US_LICENSE.to_string())
}
