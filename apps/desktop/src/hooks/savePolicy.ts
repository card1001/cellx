import type { Tab } from "../appTypes";
import type { BookInfo } from "../api";

type Book = Pick<BookInfo, "path" | "tables" | "project_only">;

export function needsProject(book: Book): boolean {
  return !!book.project_only?.length || !!book.tables.length || /\.cellx$/i.test(book.path ?? "");
}

export function defaultPath(book: Book): string {
  if (!needsProject(book)) return book.path ?? "통합 문서1.xlsx";
  return book.path?.replace(/\.xlsx$/i, ".cellx") ?? "통합 문서1.cellx";
}

export function csvTarget(tab: Tab, dashboard: number | null, source: string | null): Tab | null {
  if (dashboard !== null) return null;
  return tab.kind === "sheet" || tab.name === source ? tab : null;
}
