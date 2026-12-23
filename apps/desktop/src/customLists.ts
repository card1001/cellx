// 사용자 지정 목록: 앱 설정이라 화면(localStorage)이 보관하고, 켤 때와 바꿀 때마다
// Rust에 넘긴다. 자동 채우기·정렬·피벗이 그 목록을 따른다.
import { invoke } from "@tauri-apps/api/core";
import type { Range } from "./api";

export interface CustomLists {
  built_in: string[][];
  user: string[][];
}

const KEY = "cellx.customLists";
let current: CustomLists = { built_in: [], user: [] };

export function storedLists(): string[][] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    if (Array.isArray(saved)) return saved.filter((l): l is string[] => Array.isArray(l) && l.every((e) => typeof e === "string"));
  } catch { /* Storage is optional. */ }
  return [];
}

export const customLists = () => current;

/** Hands the user's lists to the core; returns what is in use there. */
export async function applyLists(user: string[][]): Promise<CustomLists> {
  current = await invoke<CustomLists>("set_custom_lists", { lists: user });
  return current;
}

export const loadLists = () => applyLists(storedLists());

export async function saveLists(user: string[][]): Promise<CustomLists> {
  const lists = await applyLists(user);
  try {
    localStorage.setItem(KEY, JSON.stringify(lists.user));
  } catch { /* Session only. */ }
  return lists;
}

/** The lists the open project file brought. */
export const fileLists = (): Promise<string[][]> =>
  Promise.resolve(invoke<string[][] | undefined>("file_custom_lists")).then((l) => l ?? [], () => []);

export const sameList = (a: string[], b?: string[]) => !!b && a.length === b.length && a.every((e, i) => e === b[i]);

/** Each list once, in the order given. */
export function mergeLists(...groups: string[][][]): string[][] {
  const out: string[][] = [];
  for (const list of groups.flat()) if (!out.some((l) => sameList(l, list))) out.push(list);
  return out;
}

/** Typed entries: one per line, or separated by commas. */
export function parseEntries(text: string): string[] {
  return text.split(/[\n,]/).map((e) => e.trim()).filter(Boolean);
}

export function listLabel(list: string[]): string {
  const text = list.join(", ");
  return text.length > 40 ? `${text.slice(0, 40)}…` : text;
}

export const listFromRange = (sheet: number, range: Range) => invoke<string[]>("custom_list_from_range", { sheet, range });
