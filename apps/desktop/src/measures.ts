// Helpers of data model measures in the dialogs.
import type { Measure, PivotDef } from "./api";

type PivotValue = PivotDef["values"][number];

export function measureValue(name: string): PivotValue {
  return { field: name, agg: "Sum", measure: name };
}

/** Adds or removes a measure among a pivot's values. */
export function toggleMeasure(def: PivotDef, name: string, on: boolean): PivotDef {
  const values = def.values.filter((v) => v.measure !== name);
  // The row order refers to a value by position.
  return { ...def, values: on ? [...values, measureValue(name)] : values, sort: on ? def.sort : null };
}

/** Measures grouped by home table, in the order the tables first appear. */
export function groupMeasures(measures: Measure[]): { table: string; measures: Measure[] }[] {
  const groups = new Map<string, Measure[]>();
  for (const m of measures) groups.set(m.table, [...(groups.get(m.table) ?? []), m]);
  return [...groups].map(([table, list]) => ({ table, measures: list }));
}
