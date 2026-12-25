// 최근 파일: 앱 설정이라 화면(localStorage)이 이 PC에만 보관한다.

const KEY = "cellx.recentFiles";
export const MAX_RECENT = 50;
const MAX_PINNED = 100;

export interface RecentFile {
  path: string;
  pinned: boolean;
}

export interface Recent {
  /** How many unpinned files are kept; 0 turns the list off. */
  limit: number;
  /** Pinned files first, then the most recently used. */
  files: RecentFile[];
}

export const EMPTY_RECENT: Recent = { limit: 10, files: [] };

function tidy(limit: number, files: RecentFile[]): Recent {
  if (limit === 0) return { limit, files: [] };
  return { limit, files: [...files.filter((f) => f.pinned).slice(0, MAX_PINNED), ...files.filter((f) => !f.pinned).slice(0, limit)] };
}

export function clampLimit(n: number): number {
  return Number.isFinite(n) ? Math.min(Math.max(Math.trunc(n), 0), MAX_RECENT) : EMPTY_RECENT.limit;
}

export function parseRecent(saved: string | null): Recent {
  try {
    const v = JSON.parse(saved ?? "null") as Partial<Recent> | null;
    if (!v) return EMPTY_RECENT;
    const files = (Array.isArray(v.files) ? v.files : []).filter((f): f is RecentFile => typeof f?.path === "string" && f.path !== "");
    return tidy(clampLimit(Number(v.limit ?? EMPTY_RECENT.limit)), files.map((f) => ({ path: f.path, pinned: f.pinned === true })));
  } catch {
    return EMPTY_RECENT;
  }
}

export function loadRecent(): Recent {
  try {
    return parseRecent(localStorage.getItem(KEY));
  } catch {
    return EMPTY_RECENT;
  }
}

export function storeRecent(recent: Recent): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(recent));
  } catch {
    // The list lasts until the app closes.
  }
}

/** A file was opened or saved. */
export function remember(recent: Recent, path: string): Recent {
  const known = recent.files.find((f) => f.path === path);
  const rest = recent.files.filter((f) => f.path !== path);
  return tidy(recent.limit, [{ path, pinned: known?.pinned ?? false }, ...rest]);
}

export const forget = (recent: Recent, path: string): Recent => tidy(recent.limit, recent.files.filter((f) => f.path !== path));

export const togglePin = (recent: Recent, path: string): Recent =>
  tidy(recent.limit, recent.files.map((f) => (f.path === path ? { ...f, pinned: !f.pinned } : f)));

export const clearRecent = (recent: Recent): Recent => ({ ...recent, files: [] });

export const setLimit = (recent: Recent, limit: number): Recent => tidy(clampLimit(limit), recent.files);

/** The file name and the folder of a path written either way. */
export function splitPath(path: string): [string, string] {
  const at = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return [path.slice(at + 1), path.slice(0, Math.max(at, 0))];
}
