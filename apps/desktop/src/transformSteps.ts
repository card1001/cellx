import type { TransformStep } from "./api";

const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
const includes = (list: string[], name: string) => list.some((item) => same(item, name));

/**
 * The column list for the final "select columns" step after the steps before
 * it: steps that add, replace or remove columns change what can be selected.
 * Without this, a split column's old name or an unpivoted column would be
 * selected after it no longer exists, and new columns would be dropped.
 */
export function selectionAfterSteps(selected: string[], steps: TransformStep[]): string[] {
  let result = [...selected];
  for (const step of steps) {
    switch (step.type) {
      case "split_column":
        result = result.flatMap((name) => (same(name, step.column) ? step.output_columns : [name]));
        break;
      case "merge_columns":
      case "date_part":
      case "window":
        if (!includes(result, step.as_name)) result.push(step.as_name);
        break;
      case "unpivot_columns":
        result = result.filter((name) => !includes(step.columns, name));
        for (const name of [step.name_column, step.value_column]) {
          if (!includes(result, name)) result.push(name);
        }
        break;
      default:
        break;
    }
  }
  return result;
}
