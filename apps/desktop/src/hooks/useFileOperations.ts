import { useEffect, useRef, useState, type RefObject } from "react";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, errorText, isTauri, type BookInfo, type RecoveredFile } from "../api";
import type { Tab } from "../appTypes";
import type { SaveChoice } from "../components/FileDialogs";
import { tr } from "../i18n";
import type { useAppCommands } from "./useAppCommands";
import { defaultSavePath, needsProject, saveTarget } from "../savePolicy";

type FileOptions = Pick<ReturnType<typeof useAppCommands>, "run" | "runDataJob" | "say" | "fail"> & {
  infoRef: RefObject<BookInfo | null>;
  tab: Tab;
  resetBook: (info: BookInfo) => void;
  setInfo: (info: BookInfo) => void;
};

export function useFileOperations({ infoRef, tab, resetBook, setInfo, run, runDataJob, say, fail }: FileOptions) {
  const [savePrompt, setSavePrompt] = useState<{ name: string; resolve(c: SaveChoice): void } | null>(null);
  const [xlsxPrompt, setXlsxPrompt] = useState<{ tables: string[]; resolve(c: boolean | null): void } | null>(null);
  const [recovered, setRecovered] = useState<RecoveredFile[]>([]);

  useEffect(() => {
    if (!isTauri()) return;
    void api.recoveryList().then(setRecovered).catch(fail);
  }, [fail]);

  // 자동 복구 저장: every 3 minutes while there are unsaved changes.
  useEffect(() => {
    if (!isTauri()) return;
    const id = window.setInterval(() => {
      if (infoRef.current?.dirty) {
        void api.autosave().catch((error) => {
          // A failed recovery write must be visible; silently swallowing it
          // would give the user a false sense that unsaved work is protected.
          fail(`자동 복구 파일을 저장하지 못했습니다: ${errorText(error)}`);
        });
      }
    }, 3 * 60 * 1000);
    return () => window.clearInterval(id);
  }, [infoRef, fail]);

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

  // The window listener lives for the window lifetime, but must use the latest tab and commands.
  const leaveRef = useRef(confirmLeave);
  leaveRef.current = confirmLeave;
  // Closing the window asks too.
  useEffect(() => {
    if (!isTauri()) return;
    const w = getCurrentWindow();
    let closing = false;
    const off = w.onCloseRequested(async (event) => {
      if (closing || !infoRef.current?.dirty) return;
      event.preventDefault();
      if (await leaveRef.current()) {
        closing = true;
        await w.destroy();
      }
    });
    return () => {
      void off.then((f) => f());
    };
  }, []);

  const newBook = async () => {
    if (!(await confirmLeave())) return;
    const i = await run("새 문서", api.newBook);
    if (i) resetBook(i);
  };

  const openRecovered = async (id: string) => {
    if (!(await confirmLeave())) return;
    const i = await run("복구 중", () => api.recoveryOpen(id));
    if (!i) return;
    resetBook(i);
    setRecovered((list) => list.filter((f) => f.id !== id));
    say("복구한 파일입니다. 확인한 뒤 저장하세요.");
  };

  const openFile = async () => {
    if (!(await confirmLeave())) return;
    const path = await openDialog({
      multiple: false,
      filters: [
        { name: tr("Excel 통합 문서 / CellX 프로젝트"), extensions: ["xlsx", "cellx"] },
        { name: tr("모든 파일"), extensions: ["*"] },
      ],
    });
    if (!path || Array.isArray(path)) return;
    const t = performance.now();
    const i = await run("여는 중", () => api.openFile(path));
    if (!i) return;
    resetBook(i);
    say(`${path} (${Math.round(performance.now() - t)} ms)`);
  };

  /** Returns whether it saved. */
  const saveAs = async (): Promise<boolean> => {
    const current = infoRef.current;
    const project = needsProject(current);
    const excel = { name: tr("Excel 통합 문서"), extensions: ["xlsx"] };
    const cellx = { name: tr("CellX 프로젝트 (데이터 시트 포함)"), extensions: ["cellx"] };
    const path = await saveDialog({
      defaultPath: defaultSavePath(current),
      filters: [
        ...(project ? [cellx, excel] : [excel, cellx]),
        { name: tr("CSV UTF-8 (현재 시트)"), extensions: ["csv"] },
      ],
    });
    if (!path) return false;
    if (path.toLowerCase().endsWith(".csv")) {
      // One sheet as text: the workbook's own file and unsaved state stay as they are.
      const sheet = tab.kind === "sheet" ? tab.index : 0;
      const ok = await run("내보내는 중", () => api.exportSheetCsv(sheet, path));
      if (ok !== undefined) say(`${tr("CSV로 내보냈습니다")}: ${path}`);
      return false;
    }
    return saveTo(path);
  };

  const saveTo = async (path: string): Promise<boolean> => {
    const current = infoRef.current;
    const exportOnly = needsProject(current) && /\.xlsx$/i.test(path);
    let withData = false;
    if (exportOnly) {
      const tables = current?.tables.map(t => t.name) ?? [];
      const choice = await new Promise<boolean | null>((resolve) => setXlsxPrompt({ tables, resolve }));
      setXlsxPrompt(null);
      if (choice === null) return false;
      withData = choice;
    }
    const result = withData
      ? await runDataJob("저장 중", () => api.saveXlsxWithDataSheets(path))
      : await run("저장 중", () => api.saveFile(path, exportOnly));
    if (!result) return false;
    setInfo(result);
    if (exportOnly) {
      say(tr("XLSX로 내보냈습니다. 프로젝트를 보존하려면 .cellx로 저장하세요."));
      return false; // An export must never authorize closing/replacing the current book.
    }
    say(`저장했습니다: ${path}`);
    return true;
  };

  const save = async (): Promise<boolean> => {
    const target = saveTarget(infoRef.current);
    return target ? saveTo(target) : saveAs();
  };

  return { save, saveAs, newBook, openFile, openRecovered, recovered, setRecovered, savePrompt, xlsxPrompt };
}
