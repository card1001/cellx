//! A reader of hunspell `.aff`/`.dic` dictionaries, written from the format's
//! documentation (hunspell(5)). It covers what the bundled en_US dictionary and
//! the Korean dictionary use: affixes (two suffixes deep, with a prefix), flag
//! aliases, input and output conversion, compound rules and the marking flags.
//! The other compounding directives are not read; [`Dictionary::unsupported`]
//! names them.

use std::collections::HashMap;

type Flag = u32;
type Flags = Box<[Flag]>;

fn has(flags: &[Flag], f: Option<Flag>) -> bool {
    f.is_some_and(|f| flags.contains(&f))
}

#[derive(Clone, Copy, Default, PartialEq)]
enum FlagKind {
    #[default]
    Char,
    Long,
    Num,
}

/// One position of an affix condition.
enum Pat {
    Any,
    One(char),
    Set(Vec<char>, bool),
}

impl Pat {
    fn matches(&self, c: char) -> bool {
        match self {
            Pat::Any => true,
            Pat::One(x) => *x == c,
            Pat::Set(set, not) => set.contains(&c) != *not,
        }
    }
}

fn condition(text: &str) -> Vec<Pat> {
    let mut out = Vec::new();
    if text == "." {
        return out;
    }
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '.' => Pat::Any,
            '[' => {
                let mut set: Vec<char> = chars.by_ref().take_while(|c| *c != ']').collect();
                let not = set.first() == Some(&'^');
                if not {
                    set.remove(0);
                }
                Pat::Set(set, not)
            }
            c => Pat::One(c),
        });
    }
    out
}

struct Affix {
    flag: Flag,
    cross: bool,
    strip: Box<str>,
    cond: usize,
    /// Flags the affix itself carries (a second affix, NEEDAFFIX, …).
    cont: Flags,
}

/// Rules of one side, by the text they add.
#[derive(Default)]
struct Affixes {
    by_add: HashMap<Box<str>, Vec<Affix>>,
}

/// A conversion table (ICONV, OCONV), longest match first.
#[derive(Default)]
struct Conv(HashMap<char, Vec<(Box<str>, Box<str>)>>);

impl Conv {
    fn add(&mut self, from: &str, to: &str) {
        let Some(first) = from.chars().next() else { return };
        let list = self.0.entry(first).or_default();
        list.push((from.into(), to.into()));
        list.sort_by_key(|(f, _)| std::cmp::Reverse(f.len()));
    }

    fn apply(&self, text: &str) -> String {
        if self.0.is_empty() {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            match self.0.get(&c).and_then(|l| l.iter().find(|(f, _)| rest.starts_with(&**f))) {
                Some((from, to)) => {
                    out.push_str(to);
                    rest = &rest[from.len()..];
                }
                None => {
                    out.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
        out
    }
}

/// How often one element of a compound rule may appear.
#[derive(Clone, Copy, PartialEq)]
enum Count {
    One,
    Optional,
    Many,
}

/// What a lookup found: a word, or one that is never to be suggested.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Found {
    Word,
    NoSuggest,
}

#[derive(Default)]
pub struct Dictionary {
    words: HashMap<Box<str>, Vec<Flags>>,
    prefixes: Affixes,
    suffixes: Affixes,
    conditions: Vec<Vec<Pat>>,
    compound_rules: Vec<Vec<(Flag, Count)>>,
    compound_min: usize,
    need_affix: Option<Flag>,
    forbidden: Option<Flag>,
    no_suggest: Option<Flag>,
    keep_case: Option<Flag>,
    only_compound: Option<Flag>,
    iconv: Conv,
    oconv: Conv,
    try_chars: Vec<char>,
    rep: Vec<(String, String)>,
    map: Vec<Vec<char>>,
    /// Directives of the file that are not applied.
    pub unsupported: Vec<String>,
}

fn decode(bytes: &[u8], latin1: bool) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if latin1 {
        bytes.iter().map(|b| *b as char).collect()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// The `SET` line of an affix file: whether both files are Latin-1.
fn is_latin1(aff: &[u8]) -> Result<bool, String> {
    let set = aff
        .split(|b| *b == b'\n')
        .filter_map(|l| l.strip_prefix(b"SET ".as_slice()))
        .next()
        .map(|v| String::from_utf8_lossy(v).trim().to_ascii_uppercase());
    match set.as_deref() {
        Some("UTF-8" | "UTF8") => Ok(false),
        Some("ISO8859-1" | "ISO-8859-1") => Ok(true),
        // hunspell's default is Latin-1; a file that reads as UTF-8 is taken as such.
        None => Ok(std::str::from_utf8(aff).is_err()),
        Some(other) => Err(format!("지원하지 않는 사전 인코딩입니다(UTF-8 또는 ISO8859-1만 지원): {other}")),
    }
}

impl Dictionary {
    pub fn parse(aff: &[u8], dic: &[u8]) -> Result<Dictionary, String> {
        let latin1 = is_latin1(aff)?;
        let aff = decode(aff, latin1);
        let dic = decode(dic, latin1);
        let mut d = Dictionary { compound_min: 3, ..Default::default() };
        let mut kind = FlagKind::Char;
        let mut aliases: Vec<Flags> = Vec::new();
        let mut cond_ids: HashMap<String, usize> = HashMap::new();
        // Cross-product marks of the affix groups seen.
        let mut groups: HashMap<(bool, Flag), bool> = HashMap::new();
        // The first AF, REP, MAP and COMPOUNDRULE line holds only the count.
        let mut counted: HashMap<&str, bool> = HashMap::new();
        for line in aff.lines() {
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else { continue };
            let args: Vec<&str> = parts.collect();
            let Some(&first) = args.first() else { continue };
            let header = matches!(key, "AF" | "REP" | "MAP" | "COMPOUNDRULE" | "ICONV" | "OCONV")
                && !std::mem::replace(counted.entry(key).or_insert(false), true);
            match key {
                "FLAG" => {
                    kind = match first {
                        "long" => FlagKind::Long,
                        "num" => FlagKind::Num,
                        _ => FlagKind::Char,
                    }
                }
                "AF" if !header => aliases.push(parse_flags(first, kind)),
                "PFX" | "SFX" => {
                    let suffix = key == "SFX";
                    let Some(flag) = parse_flags(first, kind).first().copied() else { continue };
                    let Some(&cross) = groups.get(&(suffix, flag)) else {
                        groups.insert((suffix, flag), args.get(1) == Some(&"Y"));
                        continue;
                    };
                    let (Some(&strip), Some(&add)) = (args.get(1), args.get(2)) else { continue };
                    let (add, cont) = match add.split_once('/') {
                        Some((a, f)) => (a, flags_of(f, kind, &aliases)),
                        None => (add, Flags::default()),
                    };
                    let cond = args.get(3).copied().unwrap_or(".");
                    let next = cond_ids.len();
                    let cond = *cond_ids.entry(cond.to_string()).or_insert_with(|| {
                        d.conditions.push(condition(cond));
                        next
                    });
                    let zero = |s: &str| if s == "0" { "" } else { s }.to_string();
                    let side = if suffix { &mut d.suffixes } else { &mut d.prefixes };
                    side.by_add
                        .entry(zero(add).into())
                        .or_default()
                        .push(Affix { flag, cross, strip: zero(strip).into(), cond, cont });
                }
                "NEEDAFFIX" | "PSEUDOROOT" => d.need_affix = parse_flags(first, kind).first().copied(),
                "FORBIDDENWORD" => d.forbidden = parse_flags(first, kind).first().copied(),
                "NOSUGGEST" => d.no_suggest = parse_flags(first, kind).first().copied(),
                "KEEPCASE" => d.keep_case = parse_flags(first, kind).first().copied(),
                "ONLYINCOMPOUND" => d.only_compound = parse_flags(first, kind).first().copied(),
                "COMPOUNDMIN" => d.compound_min = first.parse().unwrap_or(3).max(1),
                "COMPOUNDRULE" if !header => d.compound_rules.push(compound_rule(first, kind)),
                "ICONV" | "OCONV" if !header => {
                    if let Some(&to) = args.get(1) {
                        let table = if key == "ICONV" { &mut d.iconv } else { &mut d.oconv };
                        table.add(first, to);
                    }
                }
                "TRY" => d.try_chars = first.chars().collect(),
                "REP" if !header => {
                    if let Some(to) = args.get(1) {
                        d.rep.push((first.replace('_', " "), to.replace('_', " ")));
                    }
                }
                "MAP" if !header => d.map.push(first.chars().filter(|c| !matches!(c, '(' | ')')).collect()),
                "COMPOUNDFLAG" | "COMPOUNDBEGIN" | "COMPOUNDMIDDLE" | "COMPOUNDEND" | "CIRCUMFIX" | "COMPLEXPREFIXES"
                | "CHECKSHARPS" | "IGNORE" => d.unsupported.push(key.to_string()),
                _ => {}
            }
        }
        d.unsupported.sort();
        d.unsupported.dedup();
        // The first line of a .dic is the number of entries.
        for (n, line) in dic.lines().enumerate() {
            let line = line.split('\t').next().unwrap_or("").trim_end();
            if line.is_empty() || (n == 0 && line.trim().parse::<usize>().is_ok()) {
                continue;
            }
            // Morphological fields ("po:noun") follow a space.
            let line = match line.find(" po:").or_else(|| line.find(" st:")) {
                Some(at) => &line[..at],
                None => line,
            };
            let slash = line.match_indices('/').map(|(i, _)| i).find(|i| *i > 0 && !line[..*i].ends_with('\\'));
            let (word, flags) = match slash {
                Some(at) => (&line[..at], flags_of(line[at + 1..].split(' ').next().unwrap_or(""), kind, &aliases)),
                None => (line, Flags::default()),
            };
            d.words.entry(word.replace("\\/", "/").into()).or_default().push(flags);
        }
        if d.words.is_empty() {
            return Err("사전(.dic)에 단어가 없습니다.".into());
        }
        Ok(d)
    }

    /// Words of the list, for telling which script the dictionary is for.
    pub fn sample(&self) -> impl Iterator<Item = &str> {
        self.words.keys().take(500).map(|w| &**w)
    }

    /// The word in the form the dictionary holds it.
    pub fn convert_in(&self, word: &str) -> String {
        self.iconv.apply(word)
    }

    pub fn convert_out(&self, word: &str) -> String {
        self.oconv.apply(word)
    }

    /// Looks up a converted word as written. `changed_case`: the caller has
    /// changed its case, which KEEPCASE words do not allow.
    pub fn lookup(&self, word: &str, changed_case: bool) -> Option<Found> {
        if let Some(entries) = self.words.get(word) {
            if entries.iter().any(|f| has(f, self.forbidden)) {
                return None;
            }
        }
        let barred = |f: &[Flag]| has(f, self.only_compound) || (changed_case && has(f, self.keep_case));
        let found = |f: &[Flag]| Some(if has(f, self.no_suggest) { Found::NoSuggest } else { Found::Word });
        if let Some(f) = self.words.get(word).into_iter().flatten().find(|f| !barred(f) && !has(f, self.need_affix)) {
            return found(f);
        }
        if let Some(f) = self.suffixed(word, None, &barred) {
            return found(f);
        }
        if let Some(f) = self.prefixed(word, &barred) {
            return found(f);
        }
        self.compound(word).then_some(Found::Word)
    }

    /// The stem `rule` makes `word` from, when `word` ends with its `add`.
    fn unsuffix(&self, word: &str, add: &str, rule: &Affix) -> Option<String> {
        let kept = &word[..word.len() - add.len()];
        if kept.is_empty() && rule.strip.is_empty() {
            return None;
        }
        let stem = format!("{kept}{}", rule.strip);
        let mut chars = stem.chars().rev();
        let fits = self.conditions[rule.cond].iter().rev().all(|p| chars.next().is_some_and(|c| p.matches(c)));
        fits.then_some(stem)
    }

    /// `word` as a stem with one or two suffixes. `prefix`: the flag of a
    /// prefix already taken off and the flags that prefix carries.
    fn suffixed<'a>(&'a self, word: &str, prefix: Option<(Flag, &[Flag])>, barred: &dyn Fn(&[Flag]) -> bool) -> Option<&'a [Flag]> {
        let with_prefix = |stem: &[Flag], cont: &[Flag]| match prefix {
            Some((p, carried)) => stem.contains(&p) || cont.contains(&p) || cont.iter().any(|c| carried.contains(c)),
            None => true,
        };
        for at in word.char_indices().map(|(i, _)| i).chain([word.len()]) {
            let add = &word[at..];
            for outer in self.suffixes.by_add.get(add).into_iter().flatten() {
                if (prefix.is_some() && !outer.cross) || has(&outer.cont, self.only_compound) {
                    continue;
                }
                let Some(base) = self.unsuffix(word, add, outer) else { continue };
                // One suffix. A suffix that needs another cannot stand alone.
                if !has(&outer.cont, self.need_affix) || prefix.is_some() {
                    let hit = self.words.get(base.as_str()).into_iter().flatten().find(|f| {
                        f.contains(&outer.flag) && !barred(f) && !has(f, self.forbidden) && with_prefix(f, &outer.cont)
                    });
                    if let Some(f) = hit {
                        return Some(f);
                    }
                }
                // Two: `outer` follows an inner suffix that allows it.
                for at in base.char_indices().map(|(i, _)| i).chain([base.len()]) {
                    let add = &base[at..];
                    for inner in self.suffixes.by_add.get(add).into_iter().flatten() {
                        if !inner.cont.contains(&outer.flag) || (prefix.is_some() && !inner.cross) {
                            continue;
                        }
                        let Some(stem) = self.unsuffix(&base, add, inner) else { continue };
                        let hit = self.words.get(stem.as_str()).into_iter().flatten().find(|f| {
                            f.contains(&inner.flag) && !barred(f) && !has(f, self.forbidden) && with_prefix(f, &inner.cont)
                        });
                        if let Some(f) = hit {
                            return Some(f);
                        }
                    }
                }
            }
        }
        None
    }

    fn prefixed<'a>(&'a self, word: &str, barred: &dyn Fn(&[Flag]) -> bool) -> Option<&'a [Flag]> {
        for at in word.char_indices().map(|(i, _)| i).chain([word.len()]) {
            for rule in self.prefixes.by_add.get(&word[..at]).into_iter().flatten() {
                let rest = &word[at..];
                if (rest.is_empty() && rule.strip.is_empty()) || has(&rule.cont, self.only_compound) {
                    continue;
                }
                let base = format!("{}{rest}", rule.strip);
                let mut chars = base.chars();
                if !self.conditions[rule.cond].iter().all(|p| chars.next().is_some_and(|c| p.matches(c))) {
                    continue;
                }
                if !has(&rule.cont, self.need_affix) {
                    let hit = self
                        .words
                        .get(base.as_str())
                        .into_iter()
                        .flatten()
                        .find(|f| f.contains(&rule.flag) && !barred(f) && !has(f, self.forbidden));
                    if let Some(f) = hit {
                        return Some(f);
                    }
                }
                if rule.cross {
                    if let Some(f) = self.suffixed(&base, Some((rule.flag, &rule.cont)), barred) {
                        return Some(f);
                    }
                }
            }
        }
        None
    }

    fn compound(&self, word: &str) -> bool {
        // Long runs are not numbers or the like; bound the search.
        if word.chars().count() > 40 {
            return false;
        }
        self.compound_rules.iter().any(|rule| {
            let mut budget = 2000;
            self.follows(word, rule, false, 0, &mut budget)
        })
    }

    /// Whether `rest` is made of words whose flags follow `rule`.
    /// `repeating`: the first element of `rule` has already matched.
    fn follows(&self, rest: &str, rule: &[(Flag, Count)], repeating: bool, parts: usize, budget: &mut u32) -> bool {
        let Some(&(flag, count)) = rule.first() else { return rest.is_empty() && parts > 1 };
        if (count != Count::One || repeating) && self.follows(rest, &rule[1..], false, parts, budget) {
            return true;
        }
        for (i, c) in rest.char_indices() {
            let end = i + c.len_utf8();
            if *budget == 0 {
                return false;
            }
            *budget -= 1;
            let part = &rest[..end];
            if part.chars().count() < self.compound_min {
                continue;
            }
            if !self.words.get(part).is_some_and(|e| e.iter().any(|f| f.contains(&flag))) {
                continue;
            }
            let (next, again) = if count == Count::Many { (rule, true) } else { (&rule[1..], false) };
            if self.follows(&rest[end..], next, again, parts + 1, budget) {
                return true;
            }
        }
        false
    }

    /// Edits of a converted word, likeliest first; not yet checked.
    pub fn edits(&self, word: &str, out: &mut Vec<String>) {
        for (from, to) in &self.rep {
            let (from, start, end) = (
                from.trim_start_matches('^').trim_end_matches('$'),
                from.starts_with('^'),
                from.ends_with('$'),
            );
            if from.is_empty() {
                continue;
            }
            for (i, m) in word.match_indices(from) {
                if (start && i != 0) || (end && i + m.len() != word.len()) {
                    continue;
                }
                out.push(format!("{}{to}{}", &word[..i], &word[i + m.len()..]));
            }
        }
        let chars: Vec<char> = word.chars().collect();
        let text = |c: &[char]| c.iter().collect::<String>();
        for i in 1..chars.len() {
            let mut c = chars.clone();
            c.swap(i - 1, i);
            out.push(text(&c));
        }
        for (i, ch) in chars.iter().enumerate() {
            for group in self.map.iter().filter(|g| g.contains(ch)) {
                for other in group.iter().filter(|o| *o != ch) {
                    let mut c = chars.clone();
                    c[i] = *other;
                    out.push(text(&c));
                }
            }
        }
        for i in 0..chars.len() {
            let mut c = chars.clone();
            c.remove(i);
            out.push(text(&c));
        }
        for i in 0..chars.len() {
            for t in self.try_chars.iter().filter(|t| **t != chars[i]) {
                let mut c = chars.clone();
                c[i] = *t;
                out.push(text(&c));
            }
        }
        for i in 0..=chars.len() {
            for t in &self.try_chars {
                let mut c = chars.clone();
                c.insert(i, *t);
                out.push(text(&c));
            }
        }
    }
}

fn parse_flags(text: &str, kind: FlagKind) -> Flags {
    match kind {
        FlagKind::Char => text.chars().map(|c| c as Flag).collect(),
        FlagKind::Long => {
            let chars: Vec<char> = text.chars().collect();
            chars.chunks_exact(2).map(|p| ((p[0] as Flag) << 16) | p[1] as Flag).collect()
        }
        FlagKind::Num => text.split(',').filter_map(|n| n.trim().parse().ok()).collect(),
    }
}

/// The flags of an entry: written out, or the number of an `AF` alias.
fn flags_of(text: &str, kind: FlagKind, aliases: &[Flags]) -> Flags {
    if aliases.is_empty() {
        return parse_flags(text, kind);
    }
    text.parse::<usize>().ok().and_then(|n| aliases.get(n.wrapping_sub(1))).cloned().unwrap_or_default()
}

/// `ab*c?`, or with long and number flags `(12)*(13)`.
fn compound_rule(text: &str, kind: FlagKind) -> Vec<(Flag, Count)> {
    let mut out: Vec<(Flag, Count)> = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '*' | '?' => {
                if let Some(last) = out.last_mut() {
                    last.1 = if c == '*' { Count::Many } else { Count::Optional };
                }
            }
            '(' => {
                let inner: String = chars.by_ref().take_while(|c| *c != ')').collect();
                out.extend(parse_flags(&inner, kind).first().map(|f| (*f, Count::One)));
            }
            c => out.push((c as Flag, Count::One)),
        }
    }
    out
}
