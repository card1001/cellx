// The values of a pivot in its dialog: 값 표시 형식, and one field shown twice.
import type { PivotDef, ShowAs } from "./api";

/** Choices of 값 표시 형식; a running total is one choice per row or column field. */
export const SHOW_AS: [Exclude<ShowAs["kind"], "RunningTotal">, string][] = [
  ["PercentOfTotal", "총합계 비율"],
  ["PercentOfColumn", "열 합계 비율"],
  ["PercentOfRow", "행 합계 비율"],
  ["PercentOfParentRow", "상위 행 합계 비율"],
  ["PercentOfParentColumn", "상위 열 합계 비율"],
];

/** The fields a running total can run along. */
export function baseFields(def: PivotDef): string[] {
  return [...def.rows, ...(def.columns ? [def.columns] : [])];
}

/** A select's value for a setting, and back. */
export function showAsKey(showAs: ShowAs | null | undefined): string {
  if (!showAs) return "";
  return showAs.kind === "RunningTotal" ? `run:${showAs.field}` : showAs.kind;
}

export function showAsFromKey(key: string): ShowAs | null {
  if (key.startsWith("run:")) return { kind: "RunningTotal", field: key.slice(4) };
  const kind = SHOW_AS.find(([k]) => k === key)?.[0];
  return kind ? { kind } : null;
}

export function setShowAs(def: PivotDef, index: number, key: string): PivotDef {
  return { ...def, values: def.values.map((v, i) => (i === index ? { ...v, show_as: showAsFromKey(key) } : v)) };
}

/** Puts a copy of a value right after it, to show it as something else too. */
export function duplicateValue(def: PivotDef, index: number): PivotDef {
  const values = [...def.values.slice(0, index + 1), { ...def.values[index], show_as: null }, ...def.values.slice(index + 1)];
  const sort = def.sort && def.sort.value > index ? { ...def.sort, value: def.sort.value + 1 } : def.sort;
  return { ...def, values, sort };
}

/** Removes a value; the row order, which names a value by position, follows. */
export function removeValue(def: PivotDef, index: number): PivotDef {
  let sort = def.sort;
  if (sort && sort.value === index) sort = null;
  else if (sort && sort.value > index) sort = { ...sort, value: sort.value - 1 };
  return { ...def, values: def.values.filter((_, i) => i !== index), sort };
}

/** Running totals along a field that left the rows and columns show the value again. */
export function dropLostBases(def: PivotDef): PivotDef {
  const bases = baseFields(def);
  const lost = (s: ShowAs | null | undefined) => s?.kind === "RunningTotal" && !bases.includes(s.field);
  return def.values.some((v) => lost(v.show_as)) ? { ...def, values: def.values.map((v) => (lost(v.show_as) ? { ...v, show_as: null } : v)) } : def;
}
