// Helpers of the relationships dialog.
import type { ColumnInfo } from "./api";

/** `sales[cid]`, the way the data model writes a column. */
export function relationshipEnd(table: string, column: string): string {
  return `${table}[${column}]`;
}

/** Columns of the one-side table that can be the key for `from`: the same kind
 * of value (as the engine requires), a column of the same name first. */
export function keyColumns(columns: ColumnInfo[], from: ColumnInfo | undefined): ColumnInfo[] {
  if (!from) return [];
  const same = (c: ColumnInfo) => c.name.toLowerCase() === from.name.toLowerCase();
  return columns
    .filter((c) => c.kind === from.kind && c.kind !== "Other")
    .sort((a, b) => Number(same(b)) - Number(same(a)));
}
