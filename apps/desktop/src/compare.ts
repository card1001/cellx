// Helpers for 검토 → 통합 문서 비교 and 수식 감사 (docs/design/workbook-compare.md).
import type { AuditFinding, CellDiff, CompareReport, DiffKind, FindingKind, RuleDiff, RuleKind, SheetDiff } from "./api";

export const DIFF_LABELS: Record<DiffKind, string> = {
  added: "추가",
  removed: "삭제",
  value_changed: "값 변경",
  formula_changed: "수식 변경",
  formula_to_constant: "수식→상수",
  constant_to_formula: "상수→수식",
  format_changed: "서식만 변경",
};

/** CSS class of a changed cell in the side-by-side grids. */
export const DIFF_CLASS: Record<DiffKind, string> = {
  added: "cmp-added",
  removed: "cmp-removed",
  value_changed: "cmp-value",
  formula_changed: "cmp-formula",
  formula_to_constant: "cmp-formula",
  constant_to_formula: "cmp-formula",
  format_changed: "cmp-format",
};

export const FORMAT_PART_LABELS: Record<string, string> = {
  num_fmt: "표시 형식",
  font: "글꼴",
  fill: "채우기",
  border: "테두리",
  alignment: "맞춤",
  quote_prefix: "따옴표 접두어",
};

export const FINDING_KINDS: FindingKind[] = [
  "ref_error",
  "missing_sheet",
  "error_value",
  "external_link",
  "inconsistent_formula",
  "constant_in_formula_run",
  "blank_reference",
];

export const FINDING_LABELS: Record<FindingKind, string> = {
  ref_error: "끊긴 참조 (#REF!)",
  missing_sheet: "없는 시트 참조",
  error_value: "오류 값",
  external_link: "다른 통합 문서 연결",
  inconsistent_formula: "일관되지 않은 수식",
  constant_in_formula_run: "상수로 덮인 수식",
  blank_reference: "빈 셀 참조",
};

export function colName(c: number): string {
  let s = "";
  for (let n = c; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s;
}

/** The cell a difference sits on, and on which side (`new` unless removed). */
export function diffAnchor(d: CellDiff): { side: "old" | "new"; row: number; col: number } {
  return d.new ? { side: "new", row: d.new.row, col: d.new.col ?? d.col } : { side: "old", row: d.old!.row, col: d.old!.col ?? d.col };
}

/** `row:col` of a difference on one side, to mark it in that side's grid. */
export function sideKey(d: CellDiff, side: "old" | "new"): string | null {
  const s = side === "old" ? d.old : d.new;
  return s ? `${s.row}:${s.col ?? d.col}` : null;
}

/** Differences shown in the list; format-only ones can be hidden. */
export function visibleDiffs(sheet: SheetDiff, formats: boolean): CellDiff[] {
  return formats ? sheet.cells : sheet.cells.filter((d) => d.kind !== "format_changed");
}

/** Number of listed cell differences in a sheet (format-only ones optional). */
export function sheetDiffCount(sheet: SheetDiff, formats: boolean): number {
  const c = sheet.counts;
  return c.added + c.removed + c.values + c.formulas + c.formula_to_constant + c.constant_to_formula + (formats ? c.formats : 0);
}

/** Every listed difference, in sheet order, for 다음/이전 차이. */
export function flatDiffs(report: CompareReport, formats: boolean): { sheet: number; diff: CellDiff }[] {
  return report.sheets.flatMap((s, sheet) => visibleDiffs(s, formats).map((diff) => ({ sheet, diff })));
}

export const RULE_KIND_LABELS: Record<RuleKind, string> = {
  name: "이름 정의",
  validation: "데이터 유효성",
  conditional_format: "조건부 서식",
};

export const RULE_CHANGE_LABELS: Record<RuleDiff["change"], string> = {
  added: "추가",
  removed: "삭제",
  changed: "변경",
};

/**
 * The row (or column) on the other side that lines up with `row` of side `from`, using
 * the comparison's paired-row runs. Rows past every run (below both sheets'
 * content) keep the offset of the last run; `unpaired` (the inserted rows
 * of the new side or the deleted rows of the old side) have none.
 */
export function pairedRow(runs: [number, number, number][], from: "old" | "new", row: number, unpaired: number[] = []): number | null {
  if (unpaired.includes(row)) return null;
  const [a, b] = from === "new" ? [1, 0] : [0, 1];
  for (const r of runs) {
    if (row >= r[a] && row < r[a] + r[2]) return r[b] + (row - r[a]);
  }
  const last = runs[runs.length - 1];
  if (!last) return row;
  if (row >= last[a] + last[2]) {
    const out = last[b] + (row - last[a]);
    return out >= 1 ? out : null;
  }
  return null;
}

/** Consecutive runs of rows (nulls skipped), to read each in one call. */
export function rowSegments(rows: (number | null)[]): [number, number][] {
  const out: [number, number][] = [];
  for (const r of rows) {
    if (r === null) continue;
    const last = out[out.length - 1];
    if (last && r === last[1] + 1) last[1] = r;
    else out.push([r, r]);
  }
  return out;
}

/** The first row and column of a window of `rows` × `cols` that shows (row, col) near its top left. */
export function windowStart(row: number, col: number, rows: number, cols: number): { row: number; col: number } {
  return { row: Math.max(1, row - Math.floor(rows / 3)), col: Math.max(1, col - Math.floor(cols / 4)) };
}

/** `'Sheet name'!B5`, as 이동 (goTo) reads it. */
export function sheetRef(sheet: string, cell: string): string {
  return `'${sheet.replace(/'/g, "''")}'!${cell}`;
}

/** Audit findings grouped by kind, in display order; empty kinds are left out. */
export function groupFindings(findings: AuditFinding[]): { kind: FindingKind; items: AuditFinding[] }[] {
  return FINDING_KINDS.map((kind) => ({ kind, items: findings.filter((f) => f.kind === kind) })).filter((g) => g.items.length > 0);
}
