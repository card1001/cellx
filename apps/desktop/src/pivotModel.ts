/** Data model pivot fields are named `table[column]` (see extras.rs `model_field`). */
export function parseModelField(field: string): { table: string; column: string } | null {
  const m = /^\s*(?:'((?:[^']|'')+)'|([^'\[\]]+?))\s*\[((?:[^\]]|\]\])+)\]\s*$/.exec(field);
  if (!m) return null;
  return { table: m[1] !== undefined ? m[1].replace(/''/g, "'") : m[2], column: m[3].replace(/\]\]/g, "]") };
}

/** The dialog's field list: grouped by table, in the order the fields come. */
export function groupModelFields(fields: string[]): { table: string; fields: { field: string; label: string }[] }[] {
  const groups = new Map<string, { field: string; label: string }[]>();
  for (const field of fields) {
    const p = parseModelField(field);
    const table = p?.table ?? "";
    const list = groups.get(table) ?? [];
    list.push({ field, label: p?.column ?? field });
    groups.set(table, list);
  }
  return [...groups].map(([table, list]) => ({ table, fields: list }));
}
