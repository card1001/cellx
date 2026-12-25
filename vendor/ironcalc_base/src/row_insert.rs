//! CellX: moving cells for inserted and deleted rows, columns and cells without
//! writing every formula out as text and parsing it back. IronCalc keeps
//! formulas in a relative form, so a formula that moves with its row is still
//! right as it is; only references that cross the shift need new coordinates,
//! and those are worked out on the parsed formula (see [`CellShift`]).

use crate::cell_shift::CellShift;
use crate::cf_types::ConditionalFormatting;
use crate::expressions::parser::static_analysis::run_static_analysis_on_node;
use crate::expressions::parser::stringify::{to_english_string, to_rc_format};
use crate::expressions::parser::Node;
use crate::expressions::lexer::LexerMode;
use crate::expressions::token::Error;
use crate::expressions::types::CellReferenceRC;
use crate::expressions::utils::{number_to_column, parse_reference_a1};
use crate::language::get_default_language;
use crate::locale::get_default_locale;
use crate::model::Model;
use crate::types::{Cell, DefinedName, Link, MergedCell, Table};
use bitcode::{Decode, Encode};
use std::collections::HashMap;

/// A formula as it was: (sheet, row, column, R1C1 text).
pub(crate) type FormulaBefore = (u32, i32, i32, String);

/// What the inverse of a shift does not bring back exactly, as it was: names,
/// tables, conditional formats, links and merged cells (`None`: they did not
/// change).
#[derive(Clone, Default, Encode, Decode)]
pub(crate) struct Structure {
    names: Option<Vec<DefinedName>>,
    tables: Option<HashMap<String, Table>>,
    formats: Vec<(u32, Vec<ConditionalFormatting>)>,
    links: Option<(u32, HashMap<(i32, i32), Link>)>,
    merged: Option<(u32, Vec<MergedCell>)>,
}

/// A shift on `sheet`, seen from a formula at `old` that is now at `new`.
struct Ctx<'a> {
    sheet: u32,
    shift: &'a CellShift,
    old: (i32, i32),
    new: (i32, i32),
}

impl Ctx<'_> {
    fn absolute(&self, (abs_row, row): (bool, i32), (abs_column, column): (bool, i32)) -> (i32, i32) {
        (
            if abs_row { row } else { row + self.old.0 },
            if abs_column { column } else { column + self.old.1 },
        )
    }

    fn relative(&self, abs_row: bool, abs_column: bool, (row, column): (i32, i32)) -> (i32, i32) {
        (
            if abs_row { row } else { row - self.new.0 },
            if abs_column { column } else { column - self.new.1 },
        )
    }
}

/// The formula with its references displaced, or `None` when nothing in it
/// changes. A reference to deleted cells becomes `#REF!`.
fn displace(node: &Node, ctx: &Ctx) -> Option<Node> {
    use Node::*;
    let one = |n: &Node| displace(n, ctx);
    let boxed = |n: &Node| one(n).map(Box::new);
    let pair = |l: &Node, r: &Node| -> Option<(Box<Node>, Box<Node>)> {
        let (a, b) = (one(l), one(r));
        if a.is_none() && b.is_none() {
            return None;
        }
        Some((
            Box::new(a.unwrap_or_else(|| l.clone())),
            Box::new(b.unwrap_or_else(|| r.clone())),
        ))
    };
    let list = |args: &[Node]| -> Option<Vec<Node>> {
        let changed: Vec<Option<Node>> = args.iter().map(one).collect();
        if changed.iter().all(Option::is_none) {
            return None;
        }
        Some(
            changed
                .into_iter()
                .zip(args)
                .map(|(c, a)| c.unwrap_or_else(|| a.clone()))
                .collect(),
        )
    };
    match node {
        ReferenceKind {
            sheet_name,
            sheet_index,
            absolute_row,
            absolute_column,
            row,
            column,
            structured,
        } => {
            let at = ctx.absolute((*absolute_row, *row), (*absolute_column, *column));
            let to = if *sheet_index == ctx.sheet { ctx.shift.cell(at.0, at.1) } else { Some(at) };
            let Some(to) = to else { return Some(ErrorKind(Error::REF)) };
            let (r, c) = ctx.relative(*absolute_row, *absolute_column, to);
            (r != *row || c != *column).then(|| ReferenceKind {
                sheet_name: sheet_name.clone(),
                sheet_index: *sheet_index,
                absolute_row: *absolute_row,
                absolute_column: *absolute_column,
                row: r,
                column: c,
                structured: structured.clone(),
            })
        }
        RangeKind {
            sheet_name,
            sheet_index,
            absolute_row1,
            absolute_column1,
            row1,
            column1,
            absolute_row2,
            absolute_column2,
            row2,
            column2,
            structured,
        } => {
            let a = ctx.absolute((*absolute_row1, *row1), (*absolute_column1, *column1));
            let b = ctx.absolute((*absolute_row2, *row2), (*absolute_column2, *column2));
            let to = if *sheet_index == ctx.sheet { ctx.shift.range((a.0, a.1, b.0, b.1)) } else { Some((a.0, a.1, b.0, b.1)) };
            let Some((r0, c0, r1, c1)) = to else { return Some(ErrorKind(Error::REF)) };
            let (r1, c1, r2, c2) = {
                let (a, b) = (ctx.relative(*absolute_row1, *absolute_column1, (r0, c0)), ctx.relative(*absolute_row2, *absolute_column2, (r1, c1)));
                (a.0, a.1, b.0, b.1)
            };
            (r1 != *row1 || r2 != *row2 || c1 != *column1 || c2 != *column2).then(|| RangeKind {
                sheet_name: sheet_name.clone(),
                sheet_index: *sheet_index,
                absolute_row1: *absolute_row1,
                absolute_column1: *absolute_column1,
                row1: r1,
                column1: c1,
                absolute_row2: *absolute_row2,
                absolute_column2: *absolute_column2,
                row2: r2,
                column2: c2,
                structured: structured.clone(),
            })
        }
        // Wrong references are written out unchanged by `stringify`; relative
        // ones still keep pointing at the same place.
        WrongReferenceKind { .. } | WrongRangeKind { .. } => None,
        OpRangeKind { left, right } => pair(left, right).map(|(left, right)| OpRangeKind { left, right }),
        OpConcatenateKind { left, right } => {
            pair(left, right).map(|(left, right)| OpConcatenateKind { left, right })
        }
        OpIntersectKind { left, right } => {
            pair(left, right).map(|(left, right)| OpIntersectKind { left, right })
        }
        OpUnionKind { left, right } => pair(left, right).map(|(left, right)| OpUnionKind { left, right }),
        OpSumKind { kind, left, right } => pair(left, right).map(|(left, right)| OpSumKind {
            kind: kind.clone(),
            left,
            right,
        }),
        OpProductKind { kind, left, right } => {
            pair(left, right).map(|(left, right)| OpProductKind {
                kind: kind.clone(),
                left,
                right,
            })
        }
        OpPowerKind { left, right } => pair(left, right).map(|(left, right)| OpPowerKind { left, right }),
        CompareKind { kind, left, right } => pair(left, right).map(|(left, right)| CompareKind {
            kind: kind.clone(),
            left,
            right,
        }),
        UnaryKind { kind, right } => boxed(right).map(|right| UnaryKind {
            kind: kind.clone(),
            right,
        }),
        FunctionKind { kind, args } => list(args).map(|args| FunctionKind {
            kind: kind.clone(),
            args,
        }),
        NamedFunctionKind { id, name, args } => list(args).map(|args| NamedFunctionKind {
            id: *id,
            name: name.clone(),
            args,
        }),
        LambdaDefKind { parameters, body } => boxed(body).map(|body| LambdaDefKind {
            parameters: parameters.clone(),
            body,
        }),
        LambdaCallKind { lambda, args } => {
            let l = one(lambda);
            let a = list(args);
            if l.is_none() && a.is_none() {
                return None;
            }
            Some(LambdaCallKind {
                lambda: Box::new(l.unwrap_or_else(|| (**lambda).clone())),
                args: a.unwrap_or_else(|| args.clone()),
            })
        }
        ImplicitIntersection { automatic, child } => boxed(child).map(|child| ImplicitIntersection {
            automatic: *automatic,
            child,
        }),
        SpillRangeOperator { child } => boxed(child).map(|child| SpillRangeOperator { child }),
        BooleanKind(_) | NumberKind(_) | StringKind(_) | ArrayKind(_) | DefinedNameKind(_)
        | TableNameKind(_) | NamedVariableKind { .. } | ErrorKind(_) | ParseErrorKind { .. }
        | EmptyArgKind => None,
    }
}

impl Model<'_> {
    /// CellX: puts whole cells in place (`None` removes the cell). See
    /// `UserModel::set_cells`.
    pub(crate) fn put_cells(
        &mut self,
        sheet: u32,
        cells: impl Iterator<Item = (i32, i32, Option<Cell>)>,
    ) -> Result<(), String> {
        let data = &mut self.workbook.worksheet_mut(sheet)?.sheet_data;
        for (row, column, cell) in cells {
            match cell {
                Some(cell) => {
                    data.set_cell(row, column, cell);
                }
                None => {
                    data.remove_cell(row, column);
                }
            }
        }
        Ok(())
    }

    /// Moves the cells of a shift: away from the inserted cells, or up to
    /// where the deleted ones were. Plain cells and formulas move as they are;
    /// array formulas go through `move_cell`.
    pub(crate) fn move_band(&mut self, sheet: u32, shift: &CellShift) -> Result<(), String> {
        let mut rows = self.workbook.worksheet(sheet)?.sheet_data.rows();
        if shift.columns {
            rows.retain(|r| (shift.first..=shift.last).contains(r));
        } else {
            rows.retain(|r| *r >= shift.at);
            if shift.count > 0 {
                rows.reverse();
            }
        }
        let (first, last) = if shift.columns { (shift.at, shift.end()) } else { (shift.first, shift.last) };
        for r in rows {
            if shift.whole() && !shift.columns && shift.index(r).is_none() {
                self.workbook.worksheet_mut(sheet)?.sheet_data.remove_row(r);
                continue;
            }
            let mut cells: Vec<(i32, Cell)> = self
                .workbook
                .worksheet(sheet)?
                .sheet_data
                .cells_in_row_between(r, first, last)
                .map(|(c, cell)| (c, cell.into_owned()))
                .collect();
            if shift.columns && shift.count > 0 {
                cells.reverse();
            }
            for (c, cell) in cells {
                match (shift.cell(r, c), &cell) {
                    (Some((row, column)), Cell::ArrayFormula { .. } | Cell::SpillCell { .. }) => {
                        self.move_cell(sheet, r, c, row, column)?;
                    }
                    (to, _) => {
                        let data = &mut self.workbook.worksheet_mut(sheet)?.sheet_data;
                        data.remove_cell(r, c);
                        if let Some((row, column)) = to {
                            data.set_cell(row, column, cell);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Displaces every formula, name and conditional format of the workbook
    /// for cells moved with `move_band`. Returns the formulas that the inverse
    /// shift would not turn back into what they were, as they were.
    pub(crate) fn displace_references(&mut self, sheet: u32, shift: &CellShift) -> Result<Vec<FormulaBefore>, String> {
        let back = shift.inverse();
        let mut lost = Vec::new();
        for s in 0..self.workbook.worksheets.len() as u32 {
            let worksheet = self.workbook.worksheet(s)?;
            if worksheet.shared_formulas.is_empty() {
                continue;
            }
            let found: Vec<(i32, i32, i32, bool)> = worksheet
                .sheet_data
                .cells()
                .filter_map(|(r, c, cell)| match &*cell {
                    Cell::CellFormula { f, .. } => Some((r, c, *f, false)),
                    Cell::ArrayFormula { f, .. } => Some((r, c, *f, true)),
                    _ => None,
                })
                .collect();
            for (r, c, f, array) in found {
                let Some(node) = self.parsed_formulas[s as usize].get(f as usize).map(|p| p.0.clone()) else {
                    continue;
                };
                let new = (r, c);
                let was = if s == sheet { shift.origin(r, c) } else { new };
                // An array formula was entered anew at its new place: it reads
                // the cells it read before, from there.
                let old = if array { new } else { was };
                let Some(moved) = displace(&node, &Ctx { sheet, shift, old, new }) else { continue };
                if displace(&moved, &Ctx { sheet, shift: &back, old: new, new: old }).as_ref().unwrap_or(&moved) != &*node {
                    let still = CellShift::lines(false, 1, 0);
                    let there = displace(&node, &Ctx { sheet, shift: &still, old, new: was });
                    lost.push((s, was.0, was.1, to_rc_format(there.as_ref().unwrap_or(&node))));
                }
                self.point_formula(s, r, c, moved)?;
            }
        }
        self.displace_formats(sheet, shift);
        self.displace_names(sheet, shift);
        self.displace_tables(sheet, shift)?;
        Ok(lost)
    }

    /// Gives a formula cell (an array formula keeps its area) another formula.
    fn point_formula(&mut self, sheet: u32, row: i32, column: i32, node: Node) -> Result<(), String> {
        // A range that grew has new dimensions.
        let static_result = run_static_analysis_on_node(&node);
        let index = self.shared_formula_index(sheet, node, static_result)?;
        if let Some(Cell::CellFormula { f, .. } | Cell::ArrayFormula { f, .. }) =
            self.workbook.worksheet_mut(sheet)?.sheet_data.cell_mut(row, column)
        {
            *f = index;
        }
        Ok(())
    }

    /// Runs `f` with the parser reading formulas as they are stored: English,
    /// in A1 or R1C1 form.
    fn with_stored_syntax<T>(&mut self, mode: LexerMode, f: impl FnOnce(&mut Self) -> T) -> T {
        let (locale, language) = (self.locale, self.language);
        self.parser.set_locale(get_default_locale());
        self.parser.set_language(get_default_language());
        self.parser.set_lexer_mode(mode);
        let out = f(self);
        self.parser.set_lexer_mode(LexerMode::A1);
        self.parser.set_locale(locale);
        self.parser.set_language(language);
        out
    }

    /// Conditional formats: their areas go with the cells of `sheet`, and the
    /// formulas of all of them with what they read.
    fn displace_formats(&mut self, sheet: u32, shift: &CellShift) {
        for s in 0..self.workbook.worksheets.len() as u32 {
            let old = std::mem::take(&mut self.workbook.worksheets[s as usize].conditional_formatting);
            if old.is_empty() {
                continue;
            }
            let name = self.workbook.worksheets[s as usize].get_name();
            let new = self.with_stored_syntax(LexerMode::A1, |model| {
                old.into_iter()
                    .filter_map(|cf| model.displace_format(s, &name, cf, sheet, shift))
                    .collect()
            });
            self.workbook.worksheets[s as usize].conditional_formatting = new;
        }
    }

    /// One conditional format, or `None` when all its cells are deleted.
    fn displace_format(
        &mut self,
        own: u32,
        own_name: &str,
        mut cf: ConditionalFormatting,
        sheet: u32,
        shift: &CellShift,
    ) -> Option<ConditionalFormatting> {
        let Some(old) = parse_areas(&cf.range) else { return Some(cf) };
        let new: Vec<_> = if own == sheet { old.iter().flat_map(|r| shift.carry(*r)).collect() } else { old.clone() };
        let first = new.first()?;
        // The formulas are written for the top left cell of all areas together.
        let corner = |areas: &[crate::cell_shift::Rect]| {
            areas.iter().map(|r| (r.0, r.1)).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1))).unwrap_or((1, 1))
        };
        let at = |(row, column): (i32, i32)| CellReferenceRC { sheet: own_name.to_string(), row, column };
        let (before, after) = (at(corner(&old)), at(corner(&new)));
        // Any cell that is still there says how the formulas move.
        let now = (first.0, first.1);
        let was = if own == sheet { shift.origin(now.0, now.1) } else { now };
        if new != old {
            cf.range = new.iter().map(|r| area_name(*r)).collect::<Vec<_>>().join(" ");
        }
        cf.cf_rule = crate::actions::map_cf_rule_formulas(cf.cf_rule, &mut |formula| {
            let trimmed = formula.trim();
            let (sign, body) = trimmed.strip_prefix('=').map_or(("", trimmed), |b| ("=", b));
            let node = self.parser.parse(body, &before);
            let moved = displace(&node, &Ctx { sheet, shift, old: was, new: now });
            if matches!(node, Node::ParseErrorKind { .. }) || moved.is_none() && (before.row, before.column) == (after.row, after.column) {
                return formula;
            }
            format!("{sign}{}", to_english_string(moved.as_ref().unwrap_or(&node), &after))
        });
        Some(cf)
    }

    /// Defined names follow the cells they stand for.
    fn displace_names(&mut self, sheet: u32, shift: &CellShift) {
        let context = self.defined_name_context();
        let here = (context.row, context.column);
        let names = std::mem::take(&mut self.workbook.defined_names);
        let mut changed = false;
        self.workbook.defined_names = self.with_stored_syntax(LexerMode::A1, |model| {
            names
                .into_iter()
                .map(|mut name| {
                    let (sign, body) = name.formula.strip_prefix('=').map_or(("", name.formula.as_str()), |b| ("=", b));
                    let node = model.parser.parse(body, &context);
                    if let Some(moved) = displace(&node, &Ctx { sheet, shift, old: here, new: here }) {
                        name.formula = format!("{sign}{}", to_english_string(&moved, &context));
                        changed = true;
                    }
                    name
                })
                .collect()
        });
        if changed {
            self.reread_names();
        }
    }

    /// Tables follow their cells and grow or shrink with them; one whose cells
    /// are all deleted is gone.
    fn displace_tables(&mut self, sheet: u32, shift: &CellShift) -> Result<(), String> {
        let name = self.workbook.worksheet(sheet)?.get_name();
        let mut changed = false;
        self.workbook.tables.retain(|_, table| {
            let Some(old) = (table.sheet_name == name).then(|| parse_areas(&table.reference)).flatten() else { return true };
            let [old] = old[..] else { return true };
            let Some(new) = shift.range(old) else {
                changed = true;
                return false;
            };
            if new != old {
                table.reference = area_name(new);
                changed = true;
            }
            true
        });
        if changed {
            self.restructure(None, None);
        }
        Ok(())
    }

    /// The parsed formulas hold what the names in them stand for.
    fn reread_names(&mut self) {
        let names = self.workbook.get_defined_names_with_scope();
        self.parser.set_worksheets_and_names(self.workbook.get_worksheet_names(), names);
        self.parsed_formulas = vec![];
        self.parse_formulas();
        self.parsed_defined_names = HashMap::new();
        self.parse_defined_names();
    }

    /// What `restore_structure` puts back after a shift on `sheet` is undone.
    pub(crate) fn structure(&self, sheet: u32) -> Result<Structure, String> {
        let worksheet = self.workbook.worksheet(sheet)?;
        Ok(Structure {
            names: Some(self.workbook.defined_names.clone()),
            tables: Some(self.workbook.tables.clone()),
            formats: self
                .workbook
                .worksheets
                .iter()
                .enumerate()
                .filter(|(_, w)| !w.conditional_formatting.is_empty())
                .map(|(i, w)| (i as u32, w.conditional_formatting.clone()))
                .collect(),
            links: Some((sheet, worksheet.links.clone())),
            merged: Some((sheet, worksheet.merged_cells.clone())),
        })
    }

    /// Forgets the parts of `before` that are still as they were. Returns
    /// whether anything is left.
    pub(crate) fn keep_changed(&self, before: &mut Structure) -> bool {
        let sheet = |s: u32| self.workbook.worksheets.get(s as usize);
        before.names.take_if(|n| *n == self.workbook.defined_names);
        before.tables.take_if(|t| *t == self.workbook.tables);
        before.links.take_if(|(s, l)| sheet(*s).is_some_and(|w| w.links == *l));
        before.merged.take_if(|(s, m)| sheet(*s).is_some_and(|w| w.merged_cells == *m));
        before.formats.retain(|(s, f)| sheet(*s).is_some_and(|w| w.conditional_formatting != *f));
        before.names.is_some() || before.tables.is_some() || before.links.is_some() || before.merged.is_some() || !before.formats.is_empty()
    }

    /// Puts names, conditional formats, links and merged cells back, then the
    /// formulas `displace_references` said would not come back by themselves.
    pub(crate) fn restore_structure(&mut self, before: &Structure, formulas: &[FormulaBefore]) -> Result<(), String> {
        if let Some(names) = &before.names {
            self.workbook.defined_names = names.clone();
            self.reread_names();
        }
        if let Some(tables) = &before.tables {
            self.workbook.tables = tables.clone();
            self.restructure(None, None);
        }
        for (s, formats) in &before.formats {
            self.workbook.worksheet_mut(*s)?.conditional_formatting = formats.clone();
        }
        if let Some((s, links)) = &before.links {
            self.workbook.worksheet_mut(*s)?.links = links.clone();
        }
        if let Some((s, merged)) = &before.merged {
            self.workbook.worksheet_mut(*s)?.merged_cells = merged.clone();
        }
        self.restore_formulas(formulas)
    }

    /// Puts formulas back as they were stored.
    pub(crate) fn restore_formulas(&mut self, formulas: &[FormulaBefore]) -> Result<(), String> {
        self.with_stored_syntax(LexerMode::R1C1, |model| {
            for (s, r, c, text) in formulas {
                let context = CellReferenceRC { sheet: model.workbook.worksheet(*s)?.get_name(), row: 1, column: 1 };
                let node = model.parser.parse(text, &context);
                model.point_formula(*s, *r, *c, node)?;
            }
            Ok(())
        })
    }
}

/// The areas of a `sqref`; `None` when one cannot be read.
fn parse_areas(sqref: &str) -> Option<Vec<crate::cell_shift::Rect>> {
    sqref
        .split_whitespace()
        .map(|part| {
            let (a, b) = part.split_once(':').unwrap_or((part, part));
            let (a, b) = (parse_reference_a1(&a.to_uppercase())?, parse_reference_a1(&b.to_uppercase())?);
            Some((a.row.min(b.row), a.column.min(b.column), a.row.max(b.row), a.column.max(b.column)))
        })
        .collect()
}

fn area_name((r0, c0, r1, c1): crate::cell_shift::Rect) -> String {
    let cell = |r: i32, c: i32| format!("{}{r}", number_to_column(c).unwrap_or_default());
    if (r0, c0) == (r1, c1) { cell(r0, c0) } else { format!("{}:{}", cell(r0, c0), cell(r1, c1)) }
}
