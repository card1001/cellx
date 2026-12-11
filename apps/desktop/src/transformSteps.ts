import type { AggregateFunction, CastType, ColumnKind, LetterCase, SqlPreview, TransformPreview, TransformStep } from "./api";
import { tr } from "./i18n";
import { conditionalDraft, describeConditional } from "./conditionalColumn";
import { describeExtract } from "./textExtract";
import { describeComputed } from "./computedColumn";
import { describePivot } from "./pivotColumn";

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
const includes = (list: string[], name: string) => list.some((item) => same(item, name));

/**
 * The column list for the final "select columns" step after the steps before
 * it: steps that add, replace or remove columns change what can be selected.
 * Without this, a split column's old name or an unpivoted column would be
 * selected after it no longer exists, and new columns (including a joined
 * table's columns) would be dropped.
 */
export function selectionAfterSteps(
  selected: string[],
  steps: TransformStep[],
  options: {
    /** All columns of the source table; join output names are checked against these. */
    sourceColumns?: string[];
    /** Columns of a table referenced by a join step. */
    tableColumns?: (table: string) => string[] | undefined;
  } = {},
): string[] {
  let result = [...selected];
  // Every column at this point, selected or not: a joined column is renamed
  // when it clashes with any of them, as the core does (`column_suffix`).
  let all = [...(options.sourceColumns ?? selected)];
  for (const step of steps) {
    switch (step.type) {
      case "join": {
        const right = (options.tableColumns?.(step.table) ?? []).filter((name) => name !== "_rid");
        const suffix = step.suffix.trim() || step.table;
        for (const column of right) {
          const name = includes(all, column) ? `${column}_${suffix}` : column;
          if (includes(all, name)) continue;
          all.push(name);
          if (!includes(result, name)) result.push(name);
        }
        break;
      }
      case "split_column":
        result = result.flatMap((name) => (same(name, step.column) ? step.output_columns : [name]));
        all = all.flatMap((name) => (same(name, step.column) ? step.output_columns : [name]));
        break;
      case "extract_text":
        if (!step.as_name) break;
        if (!includes(result, step.as_name)) result.push(step.as_name);
        if (!includes(all, step.as_name)) all.push(step.as_name);
        break;
      case "merge_columns":
      case "date_part":
      case "conditional_column":
      case "computed_column":
      case "window":
        if (!includes(result, step.as_name)) result.push(step.as_name);
        if (!includes(all, step.as_name)) all.push(step.as_name);
        break;
      case "unpivot_columns":
        result = result.filter((name) => !includes(step.columns, name));
        all = all.filter((name) => !includes(step.columns, name));
        for (const name of [step.name_column, step.value_column]) {
          if (!includes(result, name)) result.push(name);
          if (!includes(all, name)) all.push(name);
        }
        break;
      case "pivot_column": {
        const dropped = [step.column, ...(step.value_column ? [step.value_column] : [])];
        result = result.filter((name) => !includes(dropped, name));
        all = all.filter((name) => !includes(dropped, name));
        for (const name of step.values) {
          if (!includes(result, name)) result.push(name);
          if (!includes(all, name)) all.push(name);
        }
        break;
      }
      default:
        break;
    }
  }
  return result;
}

export type StepKind = TransformStep["type"];

/**
 * The step kinds the form builds, in the order it puts them in a pipeline
 * (group_by, pivot_column and window: at most one of them). A pipeline that keeps this order
 * with each kind at most once can be edited in the form; any other order,
 * a repeated step, or a kind the form has no fields for needs the step list.
 */
export const FORM_ORDER: StepKind[] = [
  "union", "remove_blank_rows", "cast_column", "fill_down", "filter", "join", "trim_column", "change_case", "extract_text", "replace_text", "split_column", "merge_columns",
  "date_part", "computed_column", "conditional_column", "fill_nulls", "remove_duplicates", "unpivot_columns", "group_by", "pivot_column", "window", "select_columns",
];

export function fitsForm(steps: TransformStep[]): boolean {
  let last = -1;
  for (const step of steps) {
    const index = FORM_ORDER.indexOf(step.type);
    if (index <= last) return false;
    // A condition built from and/or/not has no fields in the form.
    if (step.type === "conditional_column" && !conditionalDraft(step)) return false;
    last = index;
  }
  // The form puts no window or column selection after a grouping or a pivot, and not both of them.
  // The one exception is a share of total over a grouping's results.
  const grouping = steps.filter((s) => s.type === "group_by" || s.type === "pivot_column").length;
  const grouped = steps.some((s) => s.type === "group_by");
  return grouping === 0 || (grouping === 1 && !steps.some((s) =>
    s.type === "select_columns" || (s.type === "window" && !(grouped && s.function === "percent_of_total"))));
}

/** Group aggregate functions in the order the form lists them, with the Excel name each matches. */
export const AGGREGATE_FUNCTIONS: [AggregateFunction, string][] = [
  ["sum", "SUM"], ["count", "COUNT"], ["count_distinct", "COUNT DISTINCT"], ["average", "AVERAGE"],
  ["median", "MEDIAN"], ["min", "MIN"], ["max", "MAX"],
];

export const LETTER_CASES: LetterCase[] = ["upper", "lower", "proper"];

/** The name of a letter case the "change case" step converts to (Excel UPPER, LOWER, PROPER). */
export function letterCaseLabel(letterCase: LetterCase): string {
  switch (letterCase) {
    case "upper": return tr("대문자");
    case "lower": return tr("소문자");
    case "proper": return tr("단어 첫 글자만 대문자");
  }
}

export const CAST_TYPES: CastType[] = ["text", "integer", "big_int", "double", "boolean", "date", "timestamp"];

/** The name of a column type the "change type" step converts to. */
export function castTypeLabel(type: CastType): string {
  switch (type) {
    case "text": return tr("텍스트");
    case "integer": return tr("정수");
    case "big_int": return tr("큰 정수");
    case "double": return tr("실수");
    case "boolean": return tr("논리값");
    case "date": return tr("날짜");
    case "timestamp": return tr("날짜 시간");
  }
}

/** The name of a step kind, for the step list. */
export function stepKindLabel(kind: StepKind): string {
  switch (kind) {
    case "select_columns": return tr("출력 열");
    case "filter": return tr("필터");
    case "rename_column": return tr("이름 바꾸기");
    case "cast_column": return tr("형식 바꾸기");
    case "sort": return tr("정렬");
    case "limit": return tr("행 제한");
    case "skip": return tr("행 건너뛰기");
    case "add_index": return tr("인덱스 열");
    case "duplicate_column": return tr("열 복제");
    case "join": return tr("테이블 조인");
    case "union": return tr("UNION 데이터 결합");
    case "window": return tr("윈도 함수");
    case "group_by": return tr("그룹 및 집계");
    case "remove_duplicates": return tr("중복 제거");
    case "fill_nulls": return tr("NULL 값 채우기");
    case "trim_column": return tr("공백 제거");
    case "change_case": return tr("대/소문자");
    case "conditional_column": return tr("조건 열");
    case "computed_column": return tr("계산 열");
    case "extract_text": return tr("텍스트 추출");
    case "fill_down": return tr("아래로·위로 채우기");
    case "remove_blank_rows": return tr("빈 행 제거");
    case "replace_text": return tr("문자열 치환");
    case "split_column": return tr("열 분할");
    case "merge_columns": return tr("열 결합");
    case "date_part": return tr("날짜 부분");
    case "unpivot_columns": return tr("열 피벗 해제");
    case "pivot_column": return tr("열 피벗");
    case "sql": return "SQL";
  }
}

/** One line for a step in the step list: its kind and what it works on. */
export function describeStep(step: TransformStep): string {
  const list = (names: string[]) => names.join(", ");
  const detail = (() => {
    switch (step.type) {
      case "select_columns": return list(step.columns);
      case "filter": {
        const p = step.predicate;
        if (p.op === "is_null") return `${p.column} ${p.negated ? "IS NOT NULL" : "IS NULL"}`;
        if (p.op === "text_match") {
          const mode = { contains: tr("포함"), not_contains: tr("포함하지 않음"), starts_with: tr("시작 문자"), ends_with: tr("끝 문자") }[p.mode];
          return `${p.column} ${mode} "${p.text}"`;
        }
        if (p.op !== "compare") return "";
        const symbol = { equal: "=", not_equal: "≠", greater_than: ">", greater_than_or_equal: "≥", less_than: "<", less_than_or_equal: "≤" }[p.operator];
        return `${p.column} ${symbol} ${String(p.value.value)}`;
      }
      case "rename_column": return `${step.from} → ${step.to}`;
      case "cast_column": return `${step.column} → ${castTypeLabel(step.target)}`;
      case "sort": return list(step.keys.map((k) => k.column + (k.descending ? " ↓" : "")));
      case "limit": return String(step.rows);
      case "skip": return String(step.rows);
      case "add_index": return `${step.as_name} (${step.start}, +${step.increment})`;
      case "duplicate_column": return `${step.column} → ${step.as_name}`;
      case "join": return `${step.table} (${step.left_column} = ${step.right_column})`;
      case "union": return step.table + (step.all ? " (ALL)" : "");
      case "window": return step.function === "percent_of_total"
        ? `${tr("전체 대비 비율")} ${step.column ?? ""}${step.partition_by.length ? ` / ${list(step.partition_by)}` : ""} → ${step.as_name}`
        : `${step.function} → ${step.as_name}`;
      case "group_by": return `${list(step.columns)}${step.aggregates.length ? " → " + list(step.aggregates.map((a) => a.as_name)) : ""}`;
      case "remove_duplicates": return list(step.columns);
      case "fill_nulls": return step.column;
      case "trim_column": return step.column;
      case "change_case": return `${step.column} → ${letterCaseLabel(step.case)}`;
      case "conditional_column": return describeConditional(step);
      case "computed_column": return describeComputed(step);
      case "extract_text": return describeExtract(step);
      case "fill_down": return `${list(step.columns)} ${step.up ? "↑" : "↓"}`;
      case "remove_blank_rows": return step.columns.length ? list(step.columns) : tr("모든 열");
      case "replace_text": return `${step.column}: ${step.find} → ${step.replace}`;
      case "split_column": return `${step.column} → ${list(step.output_columns)}`;
      case "merge_columns": return `${list(step.columns)} → ${step.as_name}`;
      case "date_part": return `${step.column} → ${step.as_name}`;
      case "unpivot_columns": return `${list(step.columns)} → ${step.name_column}, ${step.value_column}`;
      case "pivot_column": return describePivot(step);
      case "sql": return sqlSummary(step.sql);
    }
  })();
  return detail ? `${stepKindLabel(step.type)}: ${detail}` : stepKindLabel(step.type);
}

/** A SQL step's statement on one line, cut to `max` characters. */
export function sqlSummary(sql: string, max = 60): string {
  const line = sql.replace(/\s+/g, " ").trim();
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

/** The step kinds the step list can add: the form's, then a SQL step (which has no form fields). */
export const LIST_KINDS: StepKind[] = [...FORM_ORDER, "sql"];

/** The list with the step at `index` moved by `delta` (−1 up, +1 down); unchanged at either end. */
export function moveStep<T>(steps: T[], index: number, delta: number): T[] {
  const target = index + delta;
  if (index < 0 || index >= steps.length || target < 0 || target >= steps.length) return steps;
  const next = [...steps];
  [next[index], next[target]] = [next[target], next[index]];
  return next;
}

/**
 * A pipeline preview shown in the SQL editor's grid. The pipeline preview has
 * no column types, so a column whose first non-empty value is a number or a
 * logical value is shown as one (numbers right-aligned), anything else as text.
 */
export function transformPreviewAsSql(preview: TransformPreview, elapsedMs: number): SqlPreview {
  const kindAt = (index: number): ColumnKind => {
    const first = preview.rows.map((row) => row[index]).find((value) => value && value.t !== "Empty");
    return first?.t === "Number" ? "Number" : first?.t === "Bool" ? "Bool" : "Text";
  };
  return {
    columns: preview.columns.map((name, index) => ({ name, sql_type: "", kind: kindAt(index) })),
    rows: preview.rows,
    truncated: preview.truncated,
    elapsed_ms: elapsedMs,
  };
}
