import type { BookInfo } from "./api";
import type { Tab } from "./appTypes";

type Snapshot = Pick<BookInfo, "needs_project" | "tables" | "path"> & Partial<Pick<BookInfo, "project_only">> | null;

/** XLSX would drop something, or the open file is already a project. */
export function needsProject(book: Snapshot): boolean {
  return !!book && (book.needs_project || book.tables.length > 0 || !!book.project_only?.length
    || /\.cellx$/i.test(book.path ?? ""));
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

/**
 * What 「CSV UTF-8 (현재 시트)」 writes: the sheet or data sheet on screen.
 * Null on a dashboard, or when the data view is not the one shown, rather than sheet 1.
 */
export function csvTarget(tab: Tab, dashboard: number | null, source: string | null): Tab | null {
  if (dashboard !== null) return null;
  return tab.kind === "sheet" || tab.name === source ? tab : null;
}

const FEATURE_LABELS: Record<string, string> = {
  "Data": "데이터 시트",
  "Formulas": "데이터 시트 수식",
  "Dashboard": "대시보드",
  "Timeline": "시간 표시 막대",
  "Data Model": "데이터 모델",
  "Solver": "해 찾기 모델",
  "Treemap": "트리맵 차트",
  "Connections": "연결",
  "Pipelines": "변환",
  "Reports": "보고서",
  "Project settings": "프로젝트 설정",
};

/** The Korean source text (for `tr`) of a `BookInfo.project_only` entry. */
export function projectFeatureLabel(id: string): string {
  return FEATURE_LABELS[id] ?? id;
}

export type LeaveAction = "close" | "wait" | "ask";

/**
 * Whether the window may close or the book be replaced now. A save, export or CSV in
 * progress blocks it whether or not the book is dirty: leaving would cut off the write.
 * `closing`: the user already confirmed, so the close goes through.
 */
export function leaveAction(state: { closing: boolean; saving: boolean; dirty: boolean }): LeaveAction {
  if (state.closing) return "close";
  if (state.saving) return "wait";
  return state.dirty ? "ask" : "close";
}
