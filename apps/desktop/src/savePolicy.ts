import type { BookInfo } from "./api";

type Snapshot = Pick<BookInfo, "needs_project" | "tables" | "path"> | null;

export function needsProject(book: Snapshot): boolean {
  return !!book && (book.needs_project || book.tables.length > 0);
}

/** null means ask for a destination, including when leaving the document. */
export function saveTarget(book: Snapshot): string | null {
  if (!book?.path) return null;
  if (/\.cellx$/i.test(book.path)) return book.path;
  return !needsProject(book) && /\.xlsx$/i.test(book.path) ? book.path : null;
}

export function defaultSavePath(book: Snapshot): string {
  if (needsProject(book)) {
    return (book?.path ?? "통합 문서1").replace(/\.[^./\\]+$/, "") + ".cellx";
  }
  return book?.path ?? "통합 문서1.xlsx";
}
