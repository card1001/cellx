import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, errorText, SPREADSHEET_EXTENSIONS, type CombineSource } from "./api";
import { type Tab } from "./appTypes";
import { formatCount } from "./appUtils";
import { type ImportChoice } from "./components/DataDialogs";
import { type useAppCommands } from "./hooks/useAppCommands";
import { type useDialogController } from "./hooks/useDialogController";
import { tr, type Locale } from "./i18n";

type ImportOptions = Pick<ReturnType<typeof useAppCommands>, "runDataJob" | "say"> & {
  locale: Locale;
  setDialog: ReturnType<typeof useDialogController>["setDialog"];
  forgetTable(name: string): void;
  refreshInfo(): Promise<void>;
  switchTab(tab: Tab): void;
  invalidateSheets(): Promise<void>;
};

/** Single, combined and multi-file imports share file detection and dialog handling. */
export async function importDataFiles({
  locale, setDialog, say, runDataJob, forgetTable, refreshInfo, switchTab, invalidateSheets,
}: ImportOptions) {
  const selected = await openDialog({
    multiple: true,
    filters: [
      { name: tr("데이터 파일"), extensions: ["csv", "tsv", "txt", "parquet", ...SPREADSHEET_EXTENSIONS] },
      { name: tr("Excel·OpenDocument 통합 문서"), extensions: SPREADSHEET_EXTENSIONS },
    ],
  });
  if (!selected) return;
  const paths = (Array.isArray(selected) ? selected : [selected]).filter(Boolean);
  if (paths.length === 0) return;

  const imported: { name: string; rows: number }[] = [];
  const failed: { path: string; reason: string }[] = [];
  const started = performance.now();
  const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p;
  const describe = (p: string) => {
    const base = p.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, "") ?? "data";
    const ext = p.split(".").pop()?.toLowerCase() ?? "";
    const spreadsheet = (SPREADSHEET_EXTENSIONS as readonly string[]).includes(ext);
    return {
      suggested: base.replace(/[^\p{L}\p{N}_]/gu, "_").replace(/^(\d)/, "_$1"),
      spreadsheet,
      csv: !spreadsheet && ext !== "parquet",
    };
  };

  // Several files: offer to append them into one data sheet. The first
  // dialog names it; every file still gets its own encoding or sheet choice.
  if (paths.length > 1 && window.confirm(tr("선택한 파일을 하나의 데이터 시트로 합칠까요? 취소를 누르면 파일마다 따로 가져옵니다."))) {
    const files: CombineSource[] = [];
    let target: string | undefined;
    for (const path of paths) {
      const info = describe(path);
      const choice = await new Promise<ImportChoice | null>((resolve) =>
        setDialog({ kind: "importData", path, ...info, combineInto: target, resolve }),
      );
      if (!choice) {
        say(tr("사용자가 가져오기를 취소했습니다"));
        return;
      }
      target ??= choice.name;
      files.push({ path, encoding: choice.encoding, sheet: choice.sheet, header: choice.header });
    }
    try {
      const table = await runDataJob("가져오는 중", () => api.importCombined(files, target!, locale));
      if (!table) {
        say(tr("가져오기가 완료되지 않았습니다"));
        return;
      }
      forgetTable(table.name);
      await refreshInfo();
      switchTab({ kind: "data", name: table.name });
      await invalidateSheets();
      const elapsed = ((performance.now() - started) / 1000).toFixed(1);
      say(`${tr("합쳐서 가져왔습니다")}: ${table.name} · ${paths.length} ${tr("개 파일")} · ${formatCount(table.rows)} ${tr("행")} · ${elapsed} s`);
    } catch (error) {
      say(`${tr("가져오지 못했습니다")}: ${errorText(error)}`);
    }
    return;
  }

  // Import one file at a time: each file keeps its own encoding/sheet/header
  // choices, and a failure never prevents later selected files from importing.
  for (const path of paths) {
    const { suggested, csv, spreadsheet } = describe(path);
    const choice = await new Promise<ImportChoice | null>((resolve) =>
      setDialog({ kind: "importData", path, suggested, csv, spreadsheet, resolve }),
    );
    if (!choice) {
      failed.push({ path, reason: tr("사용자가 가져오기를 취소했습니다") });
      break;
    }

    try {
      const { name, encoding, sheet, header } = choice;
      const table = await runDataJob("가져오는 중", () =>
        spreadsheet ? api.importSpreadsheet(path, name, sheet, header) : api.importData(path, name, locale, encoding),
      );
      if (!table) {
        failed.push({ path, reason: tr("가져오기가 완료되지 않았습니다") });
        continue;
      }
      imported.push({ name: table.name, rows: table.rows });
      forgetTable(table.name);
    } catch (error) {
      failed.push({ path, reason: errorText(error) });
    }
  }

  if (imported.length > 0) {
    await refreshInfo();
    switchTab({ kind: "data", name: imported[imported.length - 1].name });
    await invalidateSheets();
  }
  const elapsed = ((performance.now() - started) / 1000).toFixed(1);
  const totalRows = imported.reduce((sum, item) => sum + item.rows, 0);
  const summary =
    paths.length === 1 && imported.length === 1
      ? `${tr("가져왔습니다")}: ${imported[0].name} · ${formatCount(totalRows)} ${tr("행")} · ${elapsed} s`
      : `${tr("가져오기 완료")}: ${imported.length}/${paths.length} · ${formatCount(totalRows)} ${tr("행")} · ${elapsed} s`;
  if (failed.length > 0) {
    say(`${summary}. ${tr("실패")}: ${failed.map((item) => `${fileName(item.path)} (${item.reason})`).join("; ")}`);
  } else {
    say(summary);
  }
}
