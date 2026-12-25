//! Inserting and deleting cells against a slow and simple model of what Excel
//! does, with random edits; every edit is also undone and redone.

use std::collections::BTreeMap;

use cellx_core::cell_move::ShiftHow;
use cellx_core::workbook::CellRange;
use cellx_core::Workbook;

const ROWS: i32 = 14;
const COLS: i32 = 9;

struct Rng(u64);

impl Rng {
    /// A number from `a` to `b`, both included.
    fn pick(&mut self, a: i32, b: i32) -> i32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        a + (self.0 % (b - a + 1) as u64) as i32
    }
}

type Rect = (i32, i32, i32, i32);

/// A reference in a formula; `None` once its cells are deleted.
#[derive(Clone, Debug)]
struct Ref {
    sheet: usize,
    area: Option<Rect>,
    dollar: (bool, bool),
    /// Written as one cell, not as `A1:A1`.
    single: bool,
}

#[derive(Clone, Debug)]
enum Content {
    Number(i32),
    /// `=SUM(area)+cell*2`
    Formula(Ref, Ref),
}

type Sheet = BTreeMap<(i32, i32), Content>;

fn col_name(c: i32) -> char {
    (b'A' + c as u8 - 1) as char
}

impl Ref {
    fn text(&self, own: usize) -> String {
        let Some((r0, c0, r1, c1)) = self.area else { return "#REF!".into() };
        let d = |b: bool| if b { "$" } else { "" };
        let cell = |r: i32, c: i32| format!("{}{}{}{r}", d(self.dollar.0), col_name(c), d(self.dollar.1));
        let sheet = if self.sheet == own { String::new() } else { format!("Sheet{}!", self.sheet + 1) };
        if self.single { format!("{sheet}{}", cell(r0, c0)) } else { format!("{sheet}{}:{}", cell(r0, c0), cell(r1, c1)) }
    }
}

impl Content {
    fn text(&self, own: usize) -> String {
        match self {
            Content::Number(n) => n.to_string(),
            Content::Formula(a, b) => format!("=SUM({})+{}*2", a.text(own), b.text(own)),
        }
    }
}

/// One edit: the selected cells, what to do and which way the others go.
#[derive(Clone, Copy, Debug)]
struct Edit {
    sheet: usize,
    area: Rect,
    insert: bool,
    sideways: bool,
}

impl Edit {
    /// Where one cell goes, by the rule everybody knows from Excel's dialog.
    fn cell(&self, r: i32, c: i32) -> Option<(i32, i32)> {
        let (r0, c0, r1, c1) = self.area;
        let (h, w) = (r1 - r0 + 1, c1 - c0 + 1);
        let sign = if self.insert { 1 } else { -1 };
        if self.sideways {
            if !(r0..=r1).contains(&r) || c < c0 {
                Some((r, c))
            } else if !self.insert && c <= c1 {
                None
            } else {
                Some((r, c + sign * w))
            }
        } else if !(c0..=c1).contains(&c) || r < r0 {
            Some((r, c))
        } else if !self.insert && r <= r1 {
            None
        } else {
            Some((r + sign * h, c))
        }
    }

    /// A range follows if all the lines it crosses move alike: then it is what
    /// its cells still span.
    fn area(&self, (r0, c0, r1, c1): Rect) -> Option<Rect> {
        let e = self.area;
        let inside = if self.sideways { r0 >= e.0 && r1 <= e.2 } else { c0 >= e.1 && c1 <= e.3 };
        if !inside {
            return Some((r0, c0, r1, c1));
        }
        let cells: Vec<(i32, i32)> = (r0..=r1).flat_map(|r| (c0..=c1).map(move |c| (r, c))).filter_map(|(r, c)| self.cell(r, c)).collect();
        Some((
            cells.iter().map(|x| x.0).min()?,
            cells.iter().map(|x| x.1).min()?,
            cells.iter().map(|x| x.0).max()?,
            cells.iter().map(|x| x.1).max()?,
        ))
    }

    fn apply(&self, sheets: &[Sheet; 2]) -> [Sheet; 2] {
        let mut out = [Sheet::new(), Sheet::new()];
        for (s, cells) in sheets.iter().enumerate() {
            for ((r, c), content) in cells {
                let to = if s == self.sheet { self.cell(*r, *c) } else { Some((*r, *c)) };
                let follow = |x: &Ref| Ref { area: if x.sheet == self.sheet { x.area.and_then(|a| self.area(a)) } else { x.area }, ..x.clone() };
                let content = match content {
                    Content::Number(n) => Content::Number(*n),
                    Content::Formula(a, b) => Content::Formula(follow(a), follow(b)),
                };
                if let Some(to) = to {
                    out[s].insert(to, content);
                }
            }
        }
        out
    }
}

fn random_area(rng: &mut Rng, most: i32) -> Rect {
    let (r, c) = (rng.pick(1, ROWS), rng.pick(1, COLS));
    (r, c, (r + rng.pick(0, most)).min(ROWS), (c + rng.pick(0, most)).min(COLS))
}

/// Everything of the sheets that has to come back: input, value and format of
/// each cell, and what lies on the cells.
fn dump(wb: &Workbook) -> Vec<String> {
    let mut out = Vec::new();
    for s in 0..2u32 {
        for r in 1..=60 {
            for c in 1..=40 {
                let input = wb.input(s, r, c).unwrap();
                let style = wb.model().get_cell_style_index(s, r, c).unwrap();
                if !input.is_empty() || style != 0 {
                    out.push(format!("{s}/{r}/{c} {input} = {} [{style}]", wb.model().get_formatted_cell_value(s, r, c).unwrap()));
                }
            }
        }
        let w = wb.model().workbook.worksheet(s).unwrap();
        out.push(format!("{:?} {:?} {:?}", w.conditional_formatting, w.merged_cells, wb.validations(s)));
        out.push(format!("{:?}", w.links.iter().collect::<BTreeMap<_, _>>()));
    }
    out.push(format!("{:?}", wb.names()));
    out
}

fn book(rng: &mut Rng) -> (Workbook, [Sheet; 2]) {
    let mut wb = Workbook::new().unwrap();
    wb.add_sheet().unwrap();
    let mut sheets = [Sheet::new(), Sheet::new()];
    for s in 0..2 {
        for r in 1..=ROWS {
            for c in 1..=COLS {
                let content = match rng.pick(0, 9) {
                    0..=3 => Content::Number(rng.pick(1, 99)),
                    4..=6 => {
                        let mut reference = |most| {
                            let area = random_area(rng, most);
                            Ref { single: (area.0, area.1) == (area.2, area.3), sheet: if rng.pick(0, 3) == 0 { 1 - s } else { s }, area: Some(area), dollar: (rng.pick(0, 3) == 0, rng.pick(0, 3) == 0) }
                        };
                        let (a, b) = (reference(5), reference(0));
                        Content::Formula(a, b)
                    }
                    _ => continue,
                };
                sheets[s].insert((r, c), content);
            }
        }
        let cells: Vec<(i32, i32, String)> = sheets[s].iter().map(|((r, c), x)| (*r, *c, x.text(s))).collect();
        wb.set_inputs(s as u32, &cells).unwrap();
    }
    for _ in 0..4 {
        let a = random_area(rng, 4);
        wb.set_style(0, CellRange { r0: a.0, c0: a.1, r1: a.2, c1: a.3 }, "font.b", "true").unwrap();
    }
    for i in 0..5 {
        let (r0, c0, r1, c1) = random_area(rng, 4);
        let f = if (r0, c0) == (r1, c1) { format!("Sheet1!$A${}", r0) } else { format!("Sheet1!${}${r0}:${}${r1}", col_name(c0), col_name(c1)) };
        wb.add_name(&format!("이름{i}"), None, &f).unwrap();
        wb.set_link(0, r0, c0, "https://example.com", false, None).unwrap();
        sheets[0].entry((r0, c0)).or_insert(Content::Number(0));
        let now = wb.input(0, r0, c0).unwrap();
        if now == "https://example.com" || now.is_empty() {
            wb.set_input(0, r0, c0, "0").unwrap();
        }
    }
    (wb, sheets)
}

fn compare(wb: &Workbook, sheets: &[Sheet; 2], what: &str) {
    for (s, cells) in sheets.iter().enumerate() {
        for r in 1..=60 {
            for c in 1..=26 {
                let want = cells.get(&(r, c)).map(|x| x.text(s)).unwrap_or_default();
                assert_eq!(wb.input(s as u32, r, c).unwrap(), want, "{what}: Sheet{} {}{r}", s + 1, col_name(c));
            }
        }
    }
}

#[test]
fn random_edits_match_the_simple_model_and_undo() {
    let mut done = 0;
    for seed in 1..=25u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let (mut wb, mut sheets) = book(&mut rng);
        compare(&wb, &sheets, "start");
        let first = dump(&wb);
        let mut names: Vec<Option<Rect>> = wb.names().iter().map(|n| rect_of(&n.formula)).collect();
        for step in 0..12 {
            let edit = Edit { sheet: rng.pick(0, 3) as usize / 3, area: random_area(&mut rng, 3), insert: rng.pick(0, 1) == 0, sideways: rng.pick(0, 1) == 0 };
            let what = format!("seed {seed} step {step} {edit:?}");
            // The cells the model holds stay on what `compare` looks at.
            let next = edit.apply(&sheets);
            if next.iter().flat_map(|s| s.keys()).any(|(r, c)| *r > 50 || *c > 25) {
                continue;
            }
            let before = dump(&wb);
            let (r0, c0, r1, c1) = edit.area;
            let how = if edit.sideways { ShiftHow::Horizontal } else { ShiftHow::Vertical };
            wb.move_cells(edit.sheet as u32, &[CellRange { r0, c0, r1, c1 }], edit.insert, how).unwrap_or_else(|e| panic!("{what}: {e}"));
            compare(&wb, &next, &what);
            if edit.sheet == 0 {
                names = names.iter().map(|n| n.and_then(|a| edit.area(a))).collect();
            }
            let now: Vec<Option<Rect>> = wb.names().iter().map(|n| rect_of(&n.formula)).collect();
            assert_eq!(now, names, "{what}: names");
            let after = dump(&wb);
            wb.undo().unwrap();
            assert_eq!(dump(&wb), before, "{what}: undo");
            wb.redo().unwrap();
            assert_eq!(dump(&wb), after, "{what}: redo");
            // What was computed on the way is what a new workbook computes.
            wb.recalc().unwrap();
            assert_eq!(dump(&wb), after, "{what}: recalculated");
            sheets = next;
            done += 1;
        }
        while wb.can_undo() && dump(&wb) != first {
            wb.undo().unwrap();
        }
        assert_eq!(dump(&wb), first, "seed {seed}: all undone");
    }
    assert!(done > 150, "{done}");
}

/// `Sheet1!$A$1:$B$2` → its corners.
fn rect_of(formula: &str) -> Option<Rect> {
    if formula.contains("#REF!") {
        return None;
    }
    let body = formula.trim_start_matches('=').rsplit('!').next()?.replace('$', "");
    let cell = |t: &str| {
        let letters = t.trim_end_matches(|c: char| c.is_ascii_digit());
        let col = letters.bytes().fold(0, |n, b| n * 26 + (b - b'A' + 1) as i32);
        (t[letters.len()..].parse::<i32>().unwrap(), col)
    };
    let (a, b) = body.split_once(':').unwrap_or((&body, &body));
    let (a, b) = (cell(a), cell(b));
    Some((a.0, a.1, b.0, b.1))
}

/// A million cells in the way: `cargo test --release --test shift_cells -- --ignored --nocapture`.
#[test]
#[ignore = "timing, run by hand"]
fn a_million_cells() {
    use std::time::Instant;
    let mut wb = Workbook::new().unwrap();
    let rows = 250_000;
    let mut cells = Vec::new();
    for r in 1..=rows {
        cells.push((r, 1, r.to_string()));
        cells.push((r, 2, format!("=A{r}*2")));
        cells.push((r, 3, format!("=SUM(A${}:A{r})", (r - 3).max(1))));
        cells.push((r, 4, "글".to_string()));
    }
    wb.set_inputs(0, &cells).unwrap();
    for (what, insert, area) in [("insert", true, (10, 1, 12, 1)), ("delete", false, (10, 1, 12, 4)), ("insert right", true, (10, 1, 5000, 1))] {
        let (r0, c0, r1, c1) = area;
        let how = if c1 == 1 && r1 > 100 { ShiftHow::Horizontal } else { ShiftHow::Vertical };
        let t = Instant::now();
        wb.move_cells(0, &[CellRange { r0, c0, r1, c1 }], insert, how).unwrap();
        println!("{what}: {:?}", t.elapsed());
        let t = Instant::now();
        wb.undo().unwrap();
        println!("{what}, undone: {:?}", t.elapsed());
    }
    let t = Instant::now();
    wb.insert_rows(0, 10, 3).unwrap();
    println!("whole rows, to compare: {:?}", t.elapsed());
}
