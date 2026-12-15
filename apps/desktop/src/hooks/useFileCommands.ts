import { useEffect, useRef, useState, type RefObject } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import { api, isTauri, type BookInfo } from "../api";
import type { Tab } from "../appTypes";
import type { SaveChoice } from "../components/FileDialogs";
import { DataSource, type SheetSource } from "../grid/sources";
import { getActiveLocale, tr } from "../i18n";
import type { useAppCommands } from "./useAppCommands";
import { needsProject, defaultPath, csvTarget } from "./savePolicy";

type Options = Pick<ReturnType<typeof useAppCommands>, "say" | "run" | "runDataJob"> & {
  infoRef: RefObject<BookInfo | null>;
  tabRef: RefObject<Tab>;
  sourceRef: RefObject<SheetSource | DataSource | null>;
  dashboardTab: number | null;
  setInfo(i: BookInfo): void;
};

export function useFileCommands({ infoRef, tabRef, sourceRef, dashboardTab, setInfo, run, runDataJob, say }: Options) {
  const [savePrompt, setSavePrompt] = useState<{ name: string; resolve(c: SaveChoice): void } | null>(null);
  const [xlsxPrompt, setXlsxPrompt] = useState<{ tables: string[]; features: string[]; resolve(c: boolean | null): void } | null>(null);
  const saving = useRef(false);

  async function persist(as: boolean): Promise<boolean> {
    if (saving.current) return false;
    saving.current = true;
    try {
      const book = await run("저장 중", api.bookInfo);
      if (!book) return false;
      const project = needsProject(book);
      const excel = { name: tr("Excel 통합 문서"), extensions: ["xlsx"] };
      const native = { name: tr("CellX 프로젝트 (데이터 시트 포함)"), extensions: ["cellx"] };
      const ask = as || !book.path || (project && !/\.cellx$/i.test(book.path));
      const path = ask ? await saveDialog({
        defaultPath: defaultPath(book),
        filters: [
          ...(project ? [native, excel] : [excel, native]),
          ...(dashboardTab === null ? [{ name: tr("CSV UTF-8 (현재 시트)"), extensions: ["csv"] }] : []),
        ],
      }) : book.path;
      if (!path) return false;
      if (/\.csv$/i.test(path)) {
        const src = sourceRef.current;
        const target = csvTarget(tabRef.current, dashboardTab, src instanceof DataSource ? src.info.name : null);
        if (!target) return false;
        const ok = target.kind === "sheet"
          ? await run("내보내는 중", () => api.exportSheetCsv(target.index, path).then(() => true))
          : src instanceof DataSource && await runDataJob("내보내는 중", () =>
              api.exportTable(target.name, path, getActiveLocale(), null, src.sort, src.filters).then(() => true));
        if (ok) say(`${tr("CSV로 내보냈습니다")}: ${path}`);
        return false;
      }
      if (!/\.(xlsx|cellx)$/i.test(path)) {
        say(tr("Excel 통합 문서 / CellX 프로젝트") + " (.xlsx / .cellx)", true);
        return false;
      }
      const snapshot = project && /\.xlsx$/i.test(path);
      let withData = false;
      if (snapshot) {
        const tables = book.tables.map((t) => t.name);
        const choice = await new Promise<boolean | null>((resolve) =>
          setXlsxPrompt({ tables, features: book.project_only ?? [], resolve }));
        setXlsxPrompt(null);
        if (choice === null) return false;
        withData = choice;
      }
      const result = withData
        ? await runDataJob("저장 중", () => api.saveXlsxWithDataSheets(path))
        : await run("저장 중", () => api.saveFile(path));
      if (!result) return false;
      setInfo(result);
      say(`${tr(snapshot ? "내보냈습니다" : "저장했습니다")}: ${path}`);
      return !snapshot && !result.dirty;
    } finally {
      saving.current = false;
    }
  }

  const save = () => persist(false);
  const saveAs = () => persist(true);
  /** 「변경 내용을 저장하시겠습니까?」 before the open workbook goes away. False: stay. */
  const confirmLeave = async (): Promise<boolean> => {
    const cur = infoRef.current;
    if (!cur?.dirty) return true;
    const name = cur.path?.split(/[\\/]/).pop() ?? "통합 문서1";
    const choice = await new Promise<SaveChoice>((resolve) => setSavePrompt({ name, resolve }));
    setSavePrompt(null);
    if (choice === "cancel") return false;
    if (choice === "discard") return true;
    return save();
  };

  // Closing the window asks too.
  const leave = useRef(confirmLeave);
  leave.current = confirmLeave;
  useEffect(() => {
    if (!isTauri()) return;
    const w = getCurrentWindow();
    let closing = false;
    const off = w.onCloseRequested(async (event) => {
      if (closing || !infoRef.current?.dirty) return;
      event.preventDefault();
      if (saving.current) return;
      if (await leave.current()) {
        closing = true;
        await w.destroy();
      }
    });
    return () => {
      void off.then((f) => f());
    };
  }, []);

  return { save, saveAs, confirmLeave, savePrompt, xlsxPrompt };
}
