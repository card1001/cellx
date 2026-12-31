//! 검토 → 맞춤법 검사 (F7). Words are checked on this computer against hunspell
//! dictionaries, one per script; nothing is sent anywhere.

pub mod hunspell;
mod session;
pub(crate) use session::rewrite_text;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use hunspell::Dictionary;
pub use session::{SpellScope, SpellSession, SpellStep};

/// The script of a word, which decides the dictionary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Script {
    Latin,
    Hangul,
    Cyrillic,
    Greek,
}

impl Script {
    pub const ALL: [Script; 4] = [Script::Latin, Script::Hangul, Script::Cyrillic, Script::Greek];

    /// The name used for the dictionary's files in the settings folder.
    pub fn key(self) -> &'static str {
        match self {
            Script::Latin => "latin",
            Script::Hangul => "hangul",
            Script::Cyrillic => "cyrillic",
            Script::Greek => "greek",
        }
    }

    pub fn of(c: char) -> Option<Script> {
        match c as u32 {
            0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F | 0x1E00..=0x1EFF if c.is_alphabetic() => Some(Script::Latin),
            0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF => Some(Script::Hangul),
            0x400..=0x52F if c.is_alphabetic() => Some(Script::Cyrillic),
            0x370..=0x3FF | 0x1F00..=0x1FFF if c.is_alphabetic() => Some(Script::Greek),
            _ => None,
        }
    }

    /// The script a dictionary's words are in (Hangul may be stored as jamo).
    pub fn of_dictionary(d: &Dictionary) -> Script {
        let mut counts = [0usize; 4];
        for c in d.sample().flat_map(str::chars) {
            if let Some(s) = Script::of(c) {
                counts[Script::ALL.iter().position(|x| *x == s).unwrap_or(0)] += 1;
            }
        }
        let best = (0..4).rev().max_by_key(|i| counts[*i]).unwrap_or(0);
        Script::ALL[best]
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SpellOptions {
    /// 대문자로만 된 단어 무시.
    pub skip_uppercase: bool,
    /// 숫자가 들어 있는 단어 무시.
    pub skip_with_digits: bool,
}

impl Default for SpellOptions {
    fn default() -> Self {
        SpellOptions { skip_uppercase: true, skip_with_digits: true }
    }
}

/// A word of a text, with its byte range.
#[derive(Debug, Clone, PartialEq)]
pub struct Token<'a> {
    pub start: usize,
    pub word: &'a str,
    pub script: Script,
}

impl Token<'_> {
    pub fn end(&self) -> usize {
        self.start + self.word.len()
    }
}

fn is_apostrophe(c: char) -> bool {
    c == '\'' || c == '’'
}

/// A web address, e-mail address or file path, which holds no words to check.
fn is_address(chunk: &str) -> bool {
    let t = chunk.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '/' | '\\' | '~' | '.' | '@'));
    let lower = t.to_ascii_lowercase();
    if lower.contains("://") || lower.starts_with("www.") || lower.starts_with("mailto:") {
        return true;
    }
    if t.split_once('@').is_some_and(|(name, host)| !name.is_empty() && host.contains('.')) {
        return true;
    }
    if t.starts_with('\\') || t.starts_with('/') && t[1..].contains('/') || t.starts_with("~/") || t.contains(":\\") {
        return true;
    }
    // A bare domain or a file name with a common ending.
    let head = lower.split('/').next().unwrap_or("");
    head.rsplit_once('.').is_some_and(|(name, end)| {
        !name.is_empty()
            && matches!(
                end,
                "com" | "net" | "org" | "kr" | "io" | "co" | "jp" | "cn" | "de" | "uk" | "edu" | "gov" | "xlsx" | "xls" | "csv" | "pdf"
                    | "txt" | "docx" | "png" | "jpg"
            )
    })
}

/// The words of `text` that are to be checked.
pub fn words<'a>(text: &'a str, options: &SpellOptions) -> Vec<Token<'a>> {
    let mut out = Vec::new();
    let mut chunk_start = 0;
    for chunk in text.split_inclusive(char::is_whitespace) {
        let at = chunk_start;
        chunk_start += chunk.len();
        let chunk = chunk.trim_end();
        if !is_address(chunk) {
            chunk_words(chunk, at, options, &mut out);
        }
    }
    out
}

fn chunk_words<'a>(chunk: &'a str, offset: usize, options: &SpellOptions, out: &mut Vec<Token<'a>>) {
    // Initials such as "U.S.A." or "e.g." are not words.
    let bare = chunk.trim_matches(|c: char| !c.is_alphanumeric() && c != '.');
    let parts: Vec<&str> = bare.split_terminator('.').collect();
    if parts.len() > 1 && parts.iter().all(|p| p.chars().count() == 1) {
        return;
    }
    let part_of_word = |c: char| c.is_alphanumeric() || is_apostrophe(c) || ('\u{300}'..='\u{36f}').contains(&c);
    let mut rest = 0;
    while let Some(i) = chunk[rest..].find(part_of_word) {
        let start = rest + i;
        let end = chunk[start..].find(|c| !part_of_word(c)).map_or(chunk.len(), |n| start + n);
        run_words(&chunk[start..end], offset + start, options, out);
        rest = end;
    }
}

/// Splits a run of letters and digits where the script changes.
fn run_words<'a>(run: &'a str, offset: usize, options: &SpellOptions, out: &mut Vec<Token<'a>>) {
    let mut pieces: Vec<(usize, usize, Option<Script>)> = Vec::new();
    for (i, c) in run.char_indices() {
        let script = Script::of(c);
        let neutral = script.is_none() && !c.is_alphabetic();
        match pieces.last_mut() {
            // Digits and apostrophes go with the letters around them.
            Some(p) if neutral || p.2 == script => p.1 = i + c.len_utf8(),
            Some(p) if p.2.is_none() && run[p.0..p.1].chars().all(|c| !c.is_alphabetic()) && script != Some(Script::Hangul) => {
                p.1 = i + c.len_utf8();
                p.2 = script;
            }
            _ => pieces.push((i, i + c.len_utf8(), script)),
        }
    }
    for (n, &(start, end, script)) in pieces.iter().enumerate() {
        let Some(script) = script else { continue };
        // Hangul written onto a number or a foreign word is a particle or a unit
        // ("Excel에서", "3개"), not a word of its own.
        if script == Script::Hangul && (n > 0 || run[start..end].starts_with(|c: char| c.is_numeric())) {
            continue;
        }
        let piece = &run[start..end];
        let word = piece.trim_matches(is_apostrophe);
        let start = offset + start + (piece.len() - piece.trim_start_matches(is_apostrophe).len());
        if options.skip_with_digits && word.chars().any(char::is_numeric) {
            continue;
        }
        let mut letters = word.chars().filter(|c| c.is_alphabetic()).peekable();
        if options.skip_uppercase && letters.peek().is_some() && letters.all(char::is_uppercase) {
            continue;
        }
        out.push(Token { start, word, script });
    }
}

#[derive(PartialEq)]
enum Shape {
    Lower,
    Title,
    Upper,
    Mixed,
}

fn shape(word: &str) -> Shape {
    let mut letters = word.chars().filter(|c| c.is_uppercase() || c.is_lowercase());
    let Some(first) = letters.next() else { return Shape::Lower };
    let (mut upper, mut lower) = (0, 0);
    for c in letters {
        if c.is_uppercase() {
            upper += 1;
        } else {
            lower += 1;
        }
    }
    match (first.is_uppercase(), upper, lower) {
        (false, 0, _) => Shape::Lower,
        (true, 0, _) => Shape::Title,
        (true, _, 0) => Shape::Upper,
        _ => Shape::Mixed,
    }
}

fn title(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect(),
        None => String::new(),
    }
}

/// Most suggestions offered.
const SUGGESTIONS: usize = 8;
/// Longest word suggestions are made for.
const SUGGEST_CHARS: usize = 40;
/// Time spent looking for suggestions for one word; a word far from any other
/// would otherwise try every candidate.
const SUGGEST_TIME: Duration = Duration::from_millis(1500);

/// The dictionaries and the user's own words.
#[derive(Default, Clone)]
pub struct Speller {
    pub dictionaries: HashMap<Script, Arc<Dictionary>>,
    pub user_words: HashSet<String>,
}

impl Speller {
    pub fn add_dictionary(&mut self, d: Dictionary) -> Script {
        let script = Script::of_dictionary(&d);
        self.dictionaries.insert(script, Arc::new(d));
        script
    }

    fn user_has(&self, word: &str) -> bool {
        if self.user_words.is_empty() {
            return false;
        }
        let word = word.replace('’', "'");
        if self.user_words.contains(&word) {
            return true;
        }
        match shape(&word) {
            Shape::Title => self.user_words.contains(&word.to_lowercase()),
            Shape::Upper => self.user_words.contains(&word.to_lowercase()) || self.user_words.contains(&title(&word)),
            _ => false,
        }
    }

    /// The word, in any case Excel accepts for it, in the dictionary.
    fn find(d: &Dictionary, word: &str) -> Option<hunspell::Found> {
        let with = |w: &str, changed: bool| d.lookup(&d.convert_in(w), changed);
        with(word, false).or_else(|| match shape(word) {
            Shape::Title => with(&word.to_lowercase(), true),
            Shape::Upper => with(&word.to_lowercase(), true).or_else(|| with(&title(word), true)),
            _ => None,
        })
    }

    /// Whether the word is spelled correctly; `None` without a dictionary for its script.
    pub fn check(&self, word: &str, script: Script) -> Option<bool> {
        let d = self.dictionaries.get(&script)?;
        Some(self.user_has(word) || Self::find(d, word).is_some())
    }

    pub fn suggest(&self, word: &str, script: Script) -> Vec<String> {
        let Some(d) = self.dictionaries.get(&script) else { return Vec::new() };
        if word.chars().count() > SUGGEST_CHARS {
            return Vec::new();
        }
        let case = shape(word);
        let base = match case {
            Shape::Title | Shape::Upper => word.to_lowercase(),
            _ => word.to_string(),
        };
        let mut out: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let offer = |candidate: &str, out: &mut Vec<String>| {
            let ok = |w: &str| d.lookup(w, false) == Some(hunspell::Found::Word);
            // "a lot": every part must be a word.
            let found = if candidate.contains(' ') {
                candidate.split(' ').all(|p| (p.chars().count() > 1 || matches!(p, "a" | "I")) && ok(p))
            } else {
                ok(candidate)
            };
            let proper = !found && ok(&d.convert_in(&title(candidate)));
            if !found && !proper {
                return;
            }
            let text = d.convert_out(candidate);
            let text = match case {
                Shape::Upper => text.to_uppercase(),
                _ if proper => title(&text),
                Shape::Title => {
                    let mut c = text.chars();
                    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
                }
                _ => text,
            };
            if text != word && !out.contains(&text) {
                out.push(text);
            }
        };
        let deadline = Instant::now() + SUGGEST_TIME;
        let converted = d.convert_in(&base);
        // A proper noun typed in lowercase comes first ("paris" → "Paris").
        offer(&converted, &mut out);
        let mut first = Vec::new();
        d.edits(&converted, &mut first);
        for c in &first {
            if out.len() >= SUGGESTIONS || Instant::now() > deadline {
                break;
            }
            if seen.insert(c.clone()) {
                offer(c, &mut out);
            }
        }
        // Two words run together ("alot"): the first way to part them.
        let mut split = Vec::new();
        for (i, _) in converted.char_indices().skip(1) {
            offer(&format!("{} {}", &converted[..i], &converted[i..]), &mut split);
            if !split.is_empty() {
                out.truncate(SUGGESTIONS - 1);
                out.append(&mut split);
                break;
            }
        }
        if out.is_empty() {
            let mut second = Vec::new();
            'edits: for c in first.iter().filter(|c| !c.contains(' ')) {
                second.clear();
                d.edits(c, &mut second);
                for (i, s) in second.iter().enumerate() {
                    if out.len() >= SUGGESTIONS || (i % 64 == 0 && Instant::now() > deadline) {
                        break 'edits;
                    }
                    offer(s, &mut out);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
