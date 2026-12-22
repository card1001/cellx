// The App side of 홈 → 셀 스타일.
import { api, type Range, type RecalcStats } from "./api";
import type { CellStyleActions } from "./components/CellStyles";

interface Host {
  /** The active sheet, or null on a data sheet or dashboard. */
  sheet(): number | null;
  cell(): { r: number; c: number };
  ranges(): Range[];
  ask(title: string, label: string, value?: string): Promise<string | null>;
  confirm(message: string): boolean;
  run(label: string, fn: () => Promise<RecalcStats>): Promise<void>;
  query<T>(label: string, fn: () => Promise<T>): Promise<T | undefined>;
  say(message: string, error?: boolean): void;
}

export function cellStyleActions(host: Host): CellStyleActions {
  const onSheet = (fn: (sheet: number) => unknown) => {
    const sheet = host.sheet();
    if (sheet === null) return host.say("데이터 시트에는 서식을 적용할 수 없습니다", true);
    void fn(sheet);
  };
  const edit = (fn: () => Promise<RecalcStats>) => host.run("셀 스타일", fn);
  return {
    load: async () => {
      const sheet = host.sheet();
      const { r, c } = host.cell();
      return sheet === null ? undefined : host.query("셀 스타일", () => api.cellStyleGallery(sheet, r, c));
    },
    apply: (name) => onSheet((s) => edit(() => api.applyCellStyle(s, host.ranges(), name))),
    create: () =>
      onSheet(async (s) => {
        const { r, c } = host.cell();
        const name = await host.ask("새 셀 스타일", "스타일 이름");
        if (name?.trim()) await edit(() => api.createCellStyle(s, r, c, name));
      }),
    update: (name) =>
      onSheet((s) => {
        const { r, c } = host.cell();
        return edit(() => api.updateCellStyle(s, r, c, name));
      }),
    rename: (name) =>
      onSheet(async () => {
        const next = await host.ask("셀 스타일 이름 바꾸기", "스타일 이름", name);
        if (next?.trim()) await edit(() => api.renameCellStyle(name, next));
      }),
    remove: (name) =>
      onSheet(async () => {
        if (host.confirm("이 셀 스타일을 삭제할까요? 사용하는 셀은 표준 스타일이 됩니다.")) await edit(() => api.deleteCellStyle(name));
      }),
  };
}
