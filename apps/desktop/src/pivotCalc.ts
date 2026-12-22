// 계산 필드 of a pivot in its dialog. Formulas are checked by the core (checkPivotCalculated).
import type { PivotCalcField, PivotDef } from "./api";
import { removeValue } from "./pivotValues";

const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

export function isCalculated(def: PivotDef, field: string): boolean {
  return (def.calculated ?? []).some((c) => same(c.name, field));
}

/** A field as formulas name it: quoted unless it is a plain word. */
export function fieldInFormula(name: string): string {
  return /^\p{L}[\p{L}_]*$/u.test(name) ? name : `'${name.replace(/'/g, "''")}'`;
}

/** Follows a renamed field in a formula, leaving functions and text alone. */
export function renameInFormula(formula: string, from: string, to: string): string {
  return formula.replace(/"(?:[^"]|"")*"|'((?:[^']|'')*)'|[\p{L}_][\p{L}\p{N}_.]*(?!\s*\(|[\p{L}\p{N}_.])/gu, (token, quoted?: string) => {
    if (token.startsWith('"')) return token;
    return same(quoted === undefined ? token : quoted.replace(/''/g, "'"), from) ? `'${to.replace(/'/g, "''")}'` : token;
  });
}

/** Adds a calculated field, as a value too, or changes the one called `old`, wherever it is used. */
export function putCalculated(def: PivotDef, old: string | null, field: PivotCalcField): PivotDef {
  const list = def.calculated ?? [];
  const next = { ...field, name: field.name.trim() };
  if (old === null) return { ...def, calculated: [...list, next], values: [...def.values, { field: next.name, agg: "Sum" }] };
  const renamed = old !== next.name;
  return {
    ...def,
    calculated: list.map((c) => (same(c.name, old) ? next : renamed ? { ...c, formula: renameInFormula(c.formula, old, next.name) } : c)),
    values: renamed ? def.values.map((v) => (!v.measure && same(v.field, old) ? { ...v, field: next.name } : v)) : def.values,
  };
}

/** Takes a field's values off the pivot; the row order follows the values left. */
export function removeFieldValues(def: PivotDef, field: string): PivotDef {
  return def.values.reduceRight((d, v, i) => (!v.measure && same(v.field, field) ? removeValue(d, i) : d), def);
}

export function deleteCalculated(def: PivotDef, name: string): PivotDef {
  return { ...removeFieldValues(def, name), calculated: (def.calculated ?? []).filter((c) => !same(c.name, name)) };
}
