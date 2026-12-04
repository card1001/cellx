import type { TransformStep } from "./api";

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
      case "merge_columns":
      case "date_part":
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
      default:
        break;
    }
  }
  return result;
}
