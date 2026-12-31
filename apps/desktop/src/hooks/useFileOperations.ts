import { useEffect, useRef, useState, type RefObject } from "react";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { api, errorText, isTauri, type BookInfo, type RecoveredFile } from "../api";
import type { Tab } from "../appTypes";
import type { SaveChoice } from "../components/FileDialogs";
import type { LostChoice } from "../components/LostOnSaveDialog";
import { DataSource, type SheetSource } from "../grid/sources";
import { getActiveLocale, tr } from "../i18n";
import type { useAppCommands } from "./useAppCommands";
import { csvTarget, defaultSavePath, leaveAction, needsProject, saveTarget } from "../savePolicy";

type FileOptions = Pick<ReturnType<typeof useAppCommands>, "run" | "runDataJob" | "say" | "fail"> & {
  infoRef: RefObject<BookInfo | null>;
  tabRef: RefObject<Tab>;
  sourceRef: RefObject<SheetSource | DataSource | null>;
  dashboardTab: number | null;
  resetBook: (info: BookInfo) => void;
  setInfo: (info: BookInfo) => void;
  /** A file was opened (for the recent files; also when it is the one already open). */
  opened: (path: string) => void;
};
import { refreshPictureSnapshots } from "../linkedPicture";

export function useFileOperations({ infoRef, tabRef, sourceRef, dashboardTab, resetBook, setInfo, opened, run, runDataJob, say, fail }: FileOptions) {
  const [savePrompt, setSavePrompt] = useState<{ name: string; resolve(c: SaveChoice): void } | null>(null);
  const [xlsxPrompt, setXlsxPrompt] = useState<{ tables: string[]; features: string[]; resolve(c: boolean | null): void } | null>(null);
  const [lostPrompt, setLostPrompt] = useState<{ lost: string[]; overwrites: boolean; resolve(c: LostChoice): void } | null>(null);
  /** Files whose losses the user has accepted: asked once per file. */
  const lossesAccepted = useRef(new Set<string>());
  const [recovered, setRecovered] = useState<RecoveredFile[]>([]);
  const [passwordPrompt, setPasswordPrompt] =
    useState<{ name: string; wrong: boolean; resolve(password: string | null): void } | null>(null);
  /** One save at a time: a second Ctrl+S or a close request during a save must not start another. */
  const saving = useRef(false);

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

  const sayRef = useRef(say);
  sayRef.current = say;
  const waitForSave = () => sayRef.current(tr("저장이 끝난 뒤 다시 시도하세요."), true);

  /**
   * Whether there are unsaved changes. The UI's copy lags an edit by a moment, and a book closed
   * in it would lose that edit, so a clean copy is checked with the core. A core too busy to
   * answer soon is working on the book: ask rather than lose it.
   */
  const isDirty = async (): Promise<boolean> => {
    if (infoRef.current?.dirty || !isTauri()) return !!infoRef.current?.dirty;
    const late = new Promise<boolean>((resolve) => window.setTimeout(() => resolve(true), 3000));
    return Promise.race([api.bookInfo().then((b) => b.dirty, () => true), late]);
  };

  /**
   * 「변경 내용을 저장하시겠습니까?」 before the open workbook goes away. False: stay.
   * New, open and recover also stay while a save or export is still writing.
   */
  const confirmLeave = async (): Promise<boolean> => {
    const cur = infoRef.current;
    const dirty = saving.current || (await isDirty());
    const action = leaveAction({ closing: false, saving: saving.current, dirty });
    if (action === "wait") {
      waitForSave();
      return false;
    }
    if (action === "close" || !cur) return true;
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
  const dirtyRef = useRef(isDirty);
  dirtyRef.current = isDirty;
  // Closing the window asks too.
  useEffect(() => {
    if (!isTauri()) return;
    const w = getCurrentWindow();
    let closing = false;
    const off = w.onCloseRequested(async (event) => {
      if (closing) return;
      const dirty = saving.current || (await dirtyRef.current());
      const action = leaveAction({ closing, saving: saving.current, dirty });
      if (action === "close") return;
      // Checked before dirty: a clean project's Save As or an export is still writing.
      event.preventDefault();
      if (action === "wait") {
        waitForSave();
        return;
      }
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

  /** Runs `open`, asking for the password as long as the file wants one. */
  const unlock = async (label: string, name: string, open: (password: string | null) => Promise<BookInfo>): Promise<BookInfo | null> => {
    let password: string | null = null;
    for (;;) {
      const result: { info: BookInfo } | { code: string } | null | undefined = await run(label, () =>
        open(password).then(
          (info) => ({ info }),
          (error) => {
            const code = errorText(error);
            if (code === "PASSWORD_REQUIRED" || code === "PASSWORD_WRONG") return { code };
            throw error;
          },
        ));
      if (!result) return null;
      if ("info" in result) return result.info;
      password = await new Promise<string | null>((resolve) =>
        setPasswordPrompt({ name, wrong: result.code === "PASSWORD_WRONG", resolve }));
      setPasswordPrompt(null);
      if (password === null) return null;
    }
  };

  const openRecovered = async (id: string) => {
    if (!(await confirmLeave())) return;
    const name = recovered.find((f) => f.id === id)?.name ?? "";
    const i = await unlock("복구 중", name, (password) => api.recoveryOpen(id, password));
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
    await load(path);
  };

  /** A file of the recent list: the same way in as 열기, after the same question. */
  const openRecent = async (path: string) => {
    const [found] = (await run("여는 중", () => api.filesExist([path]))) ?? [];
    if (found === false) return say(`${tr("파일 없음")}: ${path}`, true);
    if (found && (await confirmLeave())) await load(path);
  };

  const load = async (path: string) => {
    const t = performance.now();
    const i = await unlock("여는 중", path.split(/[\\/]/).pop() ?? path, (password) => api.openFile(path, password));
    if (!i) return;
    resetBook(i);
    opened(path);
    say(`${path} (${Math.round(performance.now() - t)} ms)`);
  };

  // A protected file given at start waits for its password.
  const openRef = useRef(load);
  openRef.current = load;
  useEffect(() => {
    if (!isTauri()) return;
    void api.takeLockedFile().then((path) => (path ? openRef.current(path) : undefined)).catch(fail);
  }, [fail]);

  /** The book as the backend has it now: the UI copy can predate an import or a data job. */
  /** Linked pictures of deleted cells, to tell about after saving as xlsx. */
  const brokenPictures = useRef(0);
  const latest = async (): Promise<BookInfo | null> => {
    const book = await run("저장 중", api.bookInfo);
    if (book) {
      // Saving goes on with the older image if one cannot be drawn.
      brokenPictures.current = await refreshPictureSnapshots(book.sheets, sourceRef.current?.font ?? ["Calibri", 11]).catch(() => 0);
    }
    if (book) setInfo(book);
    return book ?? null;
  };

  /** Runs one save; false while another is in progress. */
  const exclusive = async (job: () => Promise<boolean>): Promise<boolean> => {
    if (saving.current) return false;
    saving.current = true;
    try {
      return await job();
    } finally {
      saving.current = false;
    }
  };

  const exportCsv = async (path: string): Promise<void> => {
    const src = sourceRef.current;
    const target = csvTarget(tabRef.current, dashboardTab, src instanceof DataSource ? src.info.name : null);
    if (!target) {
      say(tr("CSV로 내보낼 시트를 먼저 여세요."), true);
      return;
    }
    const ok = target.kind === "sheet"
      ? await run("내보내는 중", () => api.exportSheetCsv(target.index, path).then(() => true))
      : src instanceof DataSource && await runDataJob("내보내는 중", () =>
          api.exportTable(target.name, path, getActiveLocale(), null, src.sort, src.filters).then(() => true));
    if (ok) say(`${tr("CSV로 내보냈습니다")}: ${path}`);
  };

  /** Returns whether it saved (an export or a CSV is not a save). */
  const askAndSave = async (current: BookInfo): Promise<boolean> => {
    const project = needsProject(current);
    const excel = { name: tr("Excel 통합 문서"), extensions: ["xlsx"] };
    const cellx = { name: tr("CellX 프로젝트 (데이터 시트 포함)"), extensions: ["cellx"] };
    const path = await saveDialog({
      defaultPath: defaultSavePath(current),
      filters: [
        ...(project ? [cellx, excel] : [excel, cellx]),
        ...(dashboardTab === null ? [{ name: tr("CSV UTF-8 (현재 시트)"), extensions: ["csv"] }] : []),
      ],
    });
    if (!path) return false;
    if (/\.csv$/i.test(path)) {
      // One sheet as text: the workbook's own file and unsaved state stay as they are.
      await exportCsv(path);
      return false;
    }
    if (!/\.(xlsx|cellx)$/i.test(path)) {
      say(tr("Excel 통합 문서 / CellX 프로젝트") + " (.xlsx / .cellx)", true);
      return false;
    }
    return saveTo(current, path);
  };

  const saveTo = async (current: BookInfo, path: string): Promise<boolean> => {
    const source = current.path ?? "";
    if (current.lost?.length && !lossesAccepted.current.has(source)) {
      const overwrites = path === source;
      const choice = await new Promise<LostChoice>((resolve) => setLostPrompt({ lost: current.lost ?? [], overwrites, resolve }));
      setLostPrompt(null);
      if (choice === "cancel") return false;
      lossesAccepted.current.add(source);
      if (choice === "saveAs") {
        const saved = await askAndSave(current);
        // Backing out of the file dialog is not an answer to the question.
        if (!saved) lossesAccepted.current.delete(source);
        return saved;
      }
    }
    const exportOnly = needsProject(current) && /\.xlsx$/i.test(path);
    let withData = false;
    if (exportOnly) {
      const tables = current.tables.map((t) => t.name);
      const choice = await new Promise<boolean | null>((resolve) =>
        setXlsxPrompt({ tables, features: current.project_only ?? [], resolve }));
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
    if (brokenPictures.current && /\.xlsx$/i.test(path)) say(tr("원본이 삭제된 연결된 그림은 마지막 모습의 그림으로 저장했습니다"), true);
    return !result.dirty;
  };

  /** Returns whether it saved. */
  const saveAs = (): Promise<boolean> => exclusive(async () => {
    const current = await latest();
    return current ? askAndSave(current) : false;
  });

  const save = (): Promise<boolean> => exclusive(async () => {
    const current = await latest();
    if (!current) return false;
    const target = saveTarget(current);
    return target ? saveTo(current, target) : askAndSave(current);
  });

  return { save, saveAs, newBook, openFile, openRecent, openRecovered, recovered, setRecovered, savePrompt, xlsxPrompt, lostPrompt, passwordPrompt };
}
