// 시트 그룹 (Excel's grouped sheets). The group is view state: nothing of it
// is saved, and every edit carries the grouped sheets to the core, which
// applies it to all of them as one undo step or not at all.
//
// `withSheetGroup` wraps the commands so that no call site can change one
// sheet silently while several are selected: a command is sent to the group,
// passes as it is (it only reads, or concerns the workbook), or is refused.
import { tr } from "./i18n";

/** Grouped sheet indices (empty, or two and more). */
let current: number[] = [];
let listener: { refused(message: string): void; edited(sheets: number[]): void } | null = null;

export const setSheetGroup = (sheets: number[]) => {
  current = sheets.length > 1 ? sheets : [];
};
export const sheetGroup = () => current;
export const onSheetGroup = (l: typeof listener) => {
  listener = l;
};

/** Runs `fn` with the group as it was when its edit was entered. Only the commands `fn` sends at once see it. */
export function withGroup<T>(sheets: number[], fn: () => T): T {
  const now = current;
  current = sheets;
  try {
    return fn();
  } finally {
    current = now;
  }
}

/** Commands that read, or that concern the workbook and not some sheet's cells or objects. */
const PASS = new Set(
  (
    "inspectDocument removeInspected bookInfo newBook openFile exportSheetCsv saveFile saveXlsxWithDataSheets functionNames addSheet renameSheet " +
    "layout viewport tracePrecedents traceDependents shapes sparklines sparklineGroups slicers pivotDateFields dataTableAt watches forecastInfo scenarios " +
    "protectBook setDate1904 setIteration unprotectBook customViews formulaSteps formulaDependencyGraph cellDetail selectionStats navigateEdge " +
    "currentRegion autosumFormula find findAll cellStyleGallery goToSpecial copyRanges copy clearClipboard seriesDefaults undo memos commentThreads " +
    "autosave recoveryList recoveryOpen recoveryDiscard pictures pictureData charts chartData conditionalFormats pivotFields pivotFieldValues listPivots " +
    "dashboards dashboardView dashboardFilterColumns dashboardFilterValues qualityRules pivotAt checkPivotCalculated pivotCell pivotToggles autoFilter " +
    "filterValues filterColors rangeColors validationAt formulaProblem validateInput listItems names addName updateName deleteName linkAt openLink " +
    "printPage savePng outline tablesOn protection pageSetup redo importData importSpreadsheet importCombined spreadsheetSheets previewDataFile " +
    "sqlPreview sqlExplain sqlExplainStep sqlRecipe sqlFunctions aiModels aiAsk profileDataTable checkDataQuality powerQueries transformPipelines " +
    "previewTransform getTransformJob listTransformJobs cancelTransformJob dataConnectors listReports previewReportPath reportHistory reportOsTask " +
    "checkReportOsTask reportSchedules hasWebhookAddress dataConnectorStatuses cancelConnectorFetch dataPage dataPageAfterRid dataPageAfterSort " +
    "exportTable compareWorkbooks compareCells compareExport compareClose auditFormulas relationships suggestRelationships measures measurePreview " +
    "setFilePassword takeLockedFile filesExist dataJobProgress cancelDataJob createCellStyle updateCellStyle renameCellStyle deleteCellStyle addWatches deleteWatches saveDashboard deleteDashboard " +
    "moveDashboard setQualityRules sqlToTable saveQualityFailures applyPowerQueries saveTransformPipeline deleteTransformPipeline executeTransformPipeline " +
    "startTransformJob saveReports runReport cancelReportRun saveReportOsTask enableReportSchedule disableReportSchedule setWebhookAddress " +
    "deleteWebhookAddress sendWebhookTest saveDbConnector saveApiConnector setConnectorRefresh saveDataConnector refreshDataConnector deleteDataConnector " +
    "updateDataCell dropTable addRelationship deleteRelationship saveMeasure deleteMeasure columnEntries"
  ).split(" "),
);

type Args = any[];
interface Fan {
  /** The sheet the call is about. */
  sheet(a: Args): number | null;
  /** The core's `GroupEdit` or `GroupTabs`. */
  edit(a: Args): Record<string, unknown>;
  /** What the single-sheet command would have returned. */
  result?(out: { stats: unknown; count: number; range: unknown }): unknown;
  tabs?: boolean;
}

const stats = (o: { stats: unknown }) => o.stats;
const nothing = () => undefined;
const first = (a: Args) => a[0] as number;
const cells = (edit: Fan["edit"], result: Fan["result"] = stats): Fan => ({ sheet: first, edit, result });
const tab = (edit: Fan["edit"]): Fan => ({ sheet: first, edit, tabs: true });
const format = (op: string): Fan => cells(([, ranges]) => ({ op, ranges }));
const lines = (op: string): Fan => cells(([, at, count]) => ({ op, at, count }));

const FAN: Record<string, Fan> = {
  setCell: cells(([, row, col, input]) => ({ op: "set_cell", row, col, input })),
  setRichText: cells(([, row, col, runs]) => ({ op: "set_rich_text", row, col, runs })),
  setCells: cells(([, list]) => ({ op: "set_cells", cells: list })),
  fillRanges: cells(([, ranges, row, col, input]) => ({ op: "fill_ranges", ranges, row, col, input })),
  clearRanges: cells(([, ranges, what]) => ({ op: "clear", ranges, what })),
  formatRanges: cells(([, ranges, change]) => ({ op: "format", ranges, change })),
  setLocked: cells(([, range, locked]) => ({ op: "format", ranges: [range], change: { locked } })),
  setStyle: cells(([, range, path, value]) => ({ op: "set_style", range, path, value })),
  setBorder: cells(([, range, kind, style, color]) => ({ op: "set_border", range, kind, style, color })),
  merge: cells(([, range, center]) => ({ op: "merge", range, center })),
  unmerge: cells(([, range]) => ({ op: "unmerge", range })),
  applyCellStyle: cells(([, ranges, name]) => ({ op: "cell_style", ranges, name })),
  insertCheckboxes: format("insert_checkboxes"),
  toggleCheckboxes: format("toggle_checkboxes"),
  paste: cells(([, row, col, text, internal]) => ({ op: "paste", row, col, text, internal })),
  pasteSpecial: cells(([, row, col, options]) => ({ op: "paste_special", row, col, options })),
  pasteTable: cells(([, row, col, table]) => ({ op: "paste_table", row, col, table })),
  paintFormat: {
    sheet: (a) => a[2],
    edit: ([source_sheet, source, , target]) => ({ op: "paint_format", source_sheet, source, target }),
    result: (o) => [o.range, o.stats],
  },
  autoFill: cells(([, source, target]) => ({ op: "auto_fill", source, target })),
  copyFill: cells(([, source, target]) => ({ op: "copy_fill", source, target })),
  fillSeries: cells(([, range, options]) => ({ op: "fill_series", range, options }), (o) => ({ filled: o.count, stats: o.stats })),
  fillAcross: cells(([, range, what]) => ({ op: "fill_across", range, what })),
  editLines: cells(([, rows, ranges, change]) => ({ op: "lines", rows, ranges, change })),
  moveCells: cells(([, ranges, insert, how]) => ({ op: "move_cells", ranges, insert, how })),
  insertRows: lines("insert_rows"),
  deleteRows: lines("delete_rows"),
  insertColumns: lines("insert_columns"),
  deleteColumns: lines("delete_columns"),
  setColumnWidth: cells(([, c0, c1, px]) => ({ op: "column_width", c0, c1, px }), nothing),
  setRowHeight: cells(([, r0, r1, px]) => ({ op: "row_height", r0, r1, px }), nothing),
  setHidden: cells(([, rows, from, to, hidden]) => ({ op: "hidden", rows, from, to, hidden }), nothing),
  // Over the whole workbook (`null`) it is not about a sheet.
  replaceAll: cells(([, find, replace, match_case, whole_cell]) => ({ op: "replace_all", find, replace, match_case, whole_cell }), (o) => [o.count, o.stats]),
  replaceInCell: cells(
    ([, row, col, find, replace, match_case, whole_cell]) => ({ op: "replace_in_cell", row, col, find, replace, match_case, whole_cell }),
    (o) => o.count > 0,
  ),
  setPageSetup: { sheet: ([setup]) => setup.sheet, edit: ([setup]) => ({ op: "page_setup", setup }), result: nothing },
  insertPageBreak: cells(([, row, col]) => ({ op: "page_break", kind: "insert", row, col }), nothing),
  removePageBreak: cells(([, row, col]) => ({ op: "page_break", kind: "remove", row, col }), nothing),
  resetPageBreaks: cells(() => ({ op: "page_break", kind: "reset", row: 1, col: 1 }), nothing),
  deleteSheet: tab(() => ({ op: "delete" })),
  // `to` is the position after the sheet is taken out; the core wants "before".
  moveSheet: tab(([from, to]) => ({ op: "move", before: to > from ? to + 1 : to })),
  copySheet: tab(([, to]) => ({ op: "copy", before: to })),
  setSheetColor: tab(([, color]) => ({ op: "color", color })),
  setSheetHidden: tab(() => ({ op: "hide" })),
};

export const refusedMessage = () => tr("시트 그룹에서는 사용할 수 없는 명령입니다. 시트 그룹을 해제한 뒤 다시 실행하세요.");

export function withSheetGroup<A extends object>(commands: A, send: (command: string, args: Record<string, unknown>) => Promise<any>): A {
  return new Proxy(commands, {
    get(target, name: string) {
      const own = (target as any)[name];
      if (typeof own !== "function") return own;
      return (...a: Args) => {
        const group = current;
        // The calculated column offer would rewrite one sheet's table only.
        if (group.length && name === "calculatedColumnOffer") return Promise.resolve(null);
        if (!group.length || PASS.has(name)) return own(...a);
        const fan = FAN[name];
        // Unhiding is not a command on the selected sheets.
        if (fan && !(name === "setSheetHidden" && !a[1])) {
          const sheet = fan.sheet(a);
          if (sheet === null || !group.includes(sheet)) return own(...a);
          if (fan.tabs) return send("group_tabs", { sheets: group, op: fan.edit(a) });
          return send("group_edit", { sheets: group, active: sheet, edit: fan.edit(a) }).then((out) => {
            listener?.edited(group);
            return fan.result!(out);
          });
        }
        if (name === "setSheetHidden") return own(...a);
        const message = refusedMessage();
        listener?.refused(message);
        return Promise.reject(message);
      };
    },
  });
}

/** What clicking a sheet tab selects. `visible` are the names of the tabs shown, in order. */
export function clickTab(
  group: string[],
  active: string,
  clicked: string,
  visible: string[],
  mods: { ctrl: boolean; shift: boolean },
): { group: string[]; active: string } {
  const selected = group.length ? group : [active];
  let next: string[];
  if (mods.shift) {
    const [a, b] = [visible.indexOf(active), visible.indexOf(clicked)].sort((x, y) => x - y);
    next = visible.slice(a, b + 1);
  } else if (mods.ctrl) {
    next = selected.includes(clicked) ? selected.filter((n) => n !== clicked) : visible.filter((n) => n === clicked || selected.includes(n));
    if (!next.length) next = selected;
    if (!next.includes(active)) active = next[0];
  } else {
    // A tab outside the group ends it.
    next = group.includes(clicked) ? group : [];
    active = clicked;
  }
  return { group: next.length > 1 ? next : [], active };
}
