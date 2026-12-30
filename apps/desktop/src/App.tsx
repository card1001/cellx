import { extendToText } from "./components/printSpill";
import { pageMenu, PageViewButtons, usePageView, usePrintText } from "./components/PageBreakPreview";
import { dragPageLine } from "./grid/pageBreakView";
import { ThemePicker } from "./components/ThemePicker";
import { getActiveLocale, tr } from "./i18n";
import { DataJobProgress } from "./components/DataJobProgress";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { Profiler, useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { type Dashboard,
  api,
  SPREADSHEET_EXTENSIONS,
  type AutoFilter,
  type BookInfo,
  type RunRecord,
  type NameView,
  type PageSetup,
  type ProtectionView,
  type TableView,
  type ValidationFailure,
  type CellDetail,
  type Chart,
  type ChartKind,
  type Picture,
  type Shape,
  type ShapeKind,
  type SlicerView,
  type SparkKind,
  type SparklineView,
  type Direction,
  type PasteSpecial,
  type PivotDef,
  type PivotCollapseChange,
  type PivotToggle,
  errorText,
  isTauri,
  type RecalcStats,
  type GoToKind,
  type SelectionStats,
  type TableInfo,
  type TransformPipeline,
  type DatePartKind,
  type CastType,
  type LetterCase,
  type TextMatchMode,
  type WindowFunction,
  type SavedPipeline,
  type TransformPreview,
  type AggregateFunction,
  type SavedConnector,
  type ConnectorStatus,
  type TableProfile,
  type TransformJobSnapshot,
  TEXT_ENCODINGS,
  type FormulaProblem,
} from "./api";
import { CF_STYLES, COLOR_SCALES, colorScaleRule, DATA_BARS, dataBarRule, highlightRule, ICON_SETS, iconSetRule, ratingRule } from "./cf";
import { QuickAnalysis, type QuickFormat, type QuickTab } from "./components/QuickAnalysis";
import { loadQuickButton, planTotals, sampleRange, saveQuickButton, shapeOf, type TotalDir, type TotalFn } from "./quickAnalysis";
import { CHART_KINDS, ChartLayer } from "./components/Chart";
import { ChartFormatPanel } from "./components/ChartFormatPanel";
import type { FormatPart } from "./chartFormat";
import { kindsFor } from "./components/PivotChart";
import { PictureLayer, pictureUrl } from "./components/Picture";
import { cellCount, copyPng, loadRange, MAX_PICTURE_CELLS, parseLink, PictureFace, shoot, useLinkedPictures, type Shot } from "./linkedPicture";
import { ShapeFormatDialog, ShapeLayer } from "./components/Shape";
import { AnalysisDialog } from "./components/AnalysisDialog";
import { DocumentInspector } from "./components/DocumentInspector";
import { RecentFilesDialog } from "./components/RecentFilesDialog";
import { loadRecent, type Recent, remember, storeRecent } from "./recentFiles";
import { ConsolidateDialog, consolidateMessage, SeriesDialog } from "./components/RangeTools";
import { FilePasswordDialog, OpenPasswordDialog } from "./components/FilePassword";
import { BookProtectDialog, CustomViewsDialog, DataTableDialog, ScenarioDialog } from "./components/WhatIf";
import { SolverDialog } from "./components/SolverDialog";
import { SlicerInsertDialog, slicerFirstRow, timelineScroll, SlicerLayer, SlicerSettingsDialog } from "./components/Slicer";
import { SparklineCreateDialog, SparklineLayer, SparklineStyleDialog } from "./components/Sparkline";
import { arrowKey, EvaluateDialog, FormulaGraphDialog, TraceLayer, type TraceArrow } from "./components/Trace";
import { ErrorCheckDialog, ErrorLayer, ErrorOptionsDialog, errorMenu, type ErrorActions } from "./components/ErrorChecking";
import { loadErrorPrefs, saveErrorPrefs, type ErrorPrefs } from "./errorCheck";
import { RecoveryDialog, SaveChangesDialog, XlsxDataSheetsDialog } from "./components/FileDialogs";
import { LostOnSaveDialog } from "./components/LostOnSaveDialog";
import { useI18n, type Locale } from "./i18n";
import { HeaderFooterDialog, IterationDialog, MoveCopyDialog, UnhideDialog } from "./components/SheetDialogs";
import { ColorPicker } from "./components/ColorPicker";
import { ConditionalColumnForm } from "./components/ConditionalColumnForm";
import { ExtractTextForm } from "./components/ExtractTextForm";
import { ComputedColumnForm } from "./components/ComputedColumnForm";
import { PivotColumnForm } from "./components/PivotColumnForm";
import { PivotToggleLayer, pivotCellMenu, toggled, tooLargeMessage } from "./components/PivotGroups";
import { emptyPivotDraft, formatPivotValues, pivotDraft, pivotStep, pivotValueSteps, pivotValuesFromPreview, type PivotDraft } from "./pivotColumn";
import { computedDraft, computedStep, emptyComputedDraft, type ComputedDraft } from "./computedColumn";
import { emptyExtractDraft, extractDraft, extractStep, type ExtractDraft } from "./textExtract";
import { conditionalDraft, conditionalStep, emptyConditionalDraft, type ConditionalDraft } from "./conditionalColumn";
import { importDataFiles } from "./importDataFiles";
import { useFileOperations } from "./hooks/useFileOperations";
import { listen } from "@tauri-apps/api/event";
import {
  type ColumnChoice,
  DuplicatesDialog,
  FilterMenu,
  type FindOptions,
  FindReplaceDialog,
  GoalSeekDialog,
  HyperlinkDialog,
  ListDropdown,
  NameManagerDialog,
  SortDialog,
  TextToColumnsDialog,
  FormulaProblemAlert,
  ValidationAlert,
  ValidationDialog,
  CreateTableDialog,
  MessageBox,
  PasswordDialog,
  ProtectDialog,
  SubtotalDialog,
  ImportDataDialog,
  ExportEncodingDialog,
} from "./components/DataDialogs";
import { FIND_PAGE } from "./components/FindAll";
import { SpellDialog } from "./components/SpellDialog";
import { AutoCorrectDialog } from "./components/AutoCorrectDialog";
import { corrections, loadTyping, saveTyping } from "./autocorrect";
import { accepted } from "./autocomplete";
import { dueConnectors } from "./autoRefresh";
import { useEntryCompletion } from "./hooks/useEntryCompletion";
import { type FormatResult, FormatCellsDialog, PromptDialog } from "./components/Dialogs";
import { type PrintJob, paginate, PrintPreviewDialog, PrintView, togglePrint } from "./components/Print";
import { formatTitleCols, formatTitleRows, parseTitleCols, parseTitleRows, printRange, titleStrips } from "./components/printTitles";
import { CommentBox, CommentsPanel, loadCommentAuthor, saveCommentAuthor } from "./components/Comments";
import { readHtmlTable, textWithoutFormulas } from "./htmlTable";
import { CfManagerDialog, ChartDialog, HighlightDialog, MemoBox, PasteSpecialDialog, PivotDialog } from "./components/ObjectDialogs";
import { FormulaText } from "./components/FormulaText";
import { useFunctionHelp } from "./hooks/useFunctionHelp";
import { AGGREGATE_FUNCTIONS, CAST_TYPES, castTypeLabel, describeStep, LETTER_CASES, letterCaseLabel, fitsForm, LIST_KINDS, moveStep, selectionAfterSteps, sqlSummary, stepKindLabel, transformPreviewAsSql, type StepKind } from "./transformSteps";
import { ContextMenu, type MenuItem } from "./components/Menu";
import { Ribbon, type RibbonActions } from "./components/Ribbon";
import { decreaseDecimals, increaseDecimals } from "./formats";
import { canPointAt, completeFunctions, cycleAbsolute, functionPrefixAt, insertRef, quoteSheet, refSpans } from "./formula";
import { GoToDialog, GoToSpecialDialog } from "./components/GoToDialogs";
import { extraOps } from "./components/FormatExtras";
import { layoutWidth, needsLayout } from "./grid/cellText";
import { richWidth } from "./grid/richLayout";
import { RichTextDialog } from "./components/RichTextDialog";
import { hasLetters, styleRuns } from "./richEdit";
import { plainRuns, retype, unquoted } from "./richRuns";
import { fontCss, Grid, type Hit, type RefBox } from "./grid/Grid";
import {
  addToSelection, copyLayout, extendSelection, isAddClick, isOneCell, isSelected, lineSpans, mainRange, ONE_RANGE_ACTIONS,
  rangesOf, type Selection, selectionOf, stepInSelection,
} from "./grid/selection";
import { addr, colName, normalize, parseAddr, type Pos, type Range, rangeLabel, toTsv } from "./grid/model";
import { DataSource, SheetSource } from "./grid/sources";
import { START, tabKey, type Painter, type PrintSheet, type Session, type Tab } from "./appTypes";
import { editorWidth, formatCount, formatNumber } from "./appUtils";
import { useAppCommands } from "./hooks/useAppCommands";
import { QualityPanel } from "./components/QualityPanel";
import { RelationsDialog } from "./components/RelationsDialog";
import { CompareDialog } from "./components/CompareDialog";
import { AuditPanel } from "./components/AuditPanel";
import { WatchPanel } from "./components/WatchPanel";
import { ForecastDialog } from "./components/ForecastDialog";
import { ReportsDialog } from "./components/ReportsDialog";
import { PowerQueryDialog } from "./components/PowerQueryDialog";
import { needsAttention } from "./reports";
import { MeasuresDialog } from "./components/MeasuresDialog";
import { DashboardView } from "./components/DashboardView";
import { FillAcrossDialog } from "./components/FillAcrossDialog";
import { useSheetGroup } from "./hooks/useSheetGroup";
import { useCellMoves } from "./hooks/useCellMoves";
import { clickTab, refusedMessage, sheetGroup, withGroup } from "./sheetGroup";
import { CustomListsDialog } from "./components/CustomListsDialog";
import { DataListSort } from "./components/ListSort";
import { AiPanel } from "./components/AiPanel";
import { SqlEditor } from "./components/SqlEditor";
import { useDialogController } from "./hooks/useDialogController";
import { cellStyleActions } from "./cellStyleActions";

const ARROWS: Record<string, Direction> = { ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right" };
const DELTA: Record<Direction, [number, number]> = { Up: [-1, 0], Down: [1, 0], Left: [0, -1], Right: [0, 1] };
const MULTI_MSG = "다중 선택 영역에는 이 작업을 할 수 없습니다. 범위 하나만 선택하고 다시 시도하세요.";
/** What the name box shows: the range, or the active cell of several ranges. */
const selectionLabel = (s: Selection) => {
  const all = rangesOf(s);
  return all.length > 1 ? addr(s.focus) : rangeLabel({ r: all[0].r0, c: all[0].c0 }, { r: all[0].r1, c: all[0].c1 });
};
const PROTECTED_MSG = "변경하려는 셀이나 차트가 보호된 시트에 있습니다. 변경하려면 검토 탭에서 시트 보호를 해제하세요. 암호를 입력해야 할 수도 있습니다.";
const FONT_SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];

function GridDiagnostics({ children, onRender }: { children: ReactNode; onRender: (id: string, phase: string, actualDuration: number) => void }) {
  if (!import.meta.env.DEV) return <>{children}</>;
  return <Profiler id="CellXGrid" onRender={onRender}>{children}</Profiler>;
}

export default function App() {
  const { locale, setLocale, t } = useI18n();
  const { message, setMessage, busy, dataJob, say, fail, run, runDataJob } = useAppCommands(tr);
  const { dialog, setDialog, ask } = useDialogController(tr);
  const [info, setInfo] = useState<BookInfo | null>(null);
  /** Names of reports whose last run failed, shown as a banner when a project opens. */
  const [failedReports, setFailedReports] = useState<string[]>([]);
  /** Power Query queries in the opened xlsx, until the notice is closed. */
  const [pqNotice, setPqNotice] = useState(0);
  const [functions, setFunctions] = useState<string[]>([]);
  const [tab, setTabState] = useState<Tab>({ kind: "sheet", index: 0 });
  const [selection, setSelectionState] = useState<Selection>(START);
  const [session, setSessionState] = useState<Session | null>(null);
  const [detail, setDetail] = useState<CellDetail | null>(null);
  const [stats, setStats] = useState<RecalcStats | null>(null);
  /** A table cell whose formula can overwrite its column (Excel's AutoCorrect Options). */
  const [columnOffer, setColumnOffer] = useState<{ sheet: number; r: number; c: number } | null>(null);
  const [selStats, setSelStats] = useState<SelectionStats | null>(null);
  /** The selection `selStats` was counted for. */
  const selStatsFor = useRef<Selection | null>(null);
  const [quickButton, setQuickButton] = useState(loadQuickButton);
  // Command feedback and data-job lifecycle are owned by useAppCommands.
  const [baseZoom, setBaseZoom] = useState(1);
  const [showSql, setShowSql] = useState(false);
  // Dialog state and prompt lifecycle are owned by useDialogController.
  const [findOpen, setFindOpen] = useState(false);
  const [findTab, setFindTab] = useState<"찾기" | "바꾸기">("찾기");
  const [filter, setFilter] = useState<AutoFilter | null>(null);
  const [filterMenu, setFilterMenu] = useState<{
    col: number;
    x: number;
    y: number;
    values: import("./api").FilterValue[];
    numeric: boolean;
  } | null>(null);
  const [listItems, setListItems] = useState<string[] | null>(null);
  const [listOpen, setListOpen] = useState<{ x: number; y: number } | null>(null);
  const [inputTip, setInputTip] = useState<{ title: string; message: string } | null>(null);
  const [vAlert, setVAlert] = useState<{ failure: ValidationFailure; session: Session } | null>(null);
  const [argAlert, setArgAlert] = useState<{ problem: FormulaProblem; session: Session } | null>(null);
  const [printJob, setPrintJob] = useState<PrintJob | null>(null);
  const [printGroup, setPrintGroup] = useState<{ job: PrintJob; setup: PageSetup }[] | null>(null);
  const [printState, setPrintState] = useState<{ job: PrintJob; setup: PageSetup; selection: boolean } | null>(null);
  const [outline, setOutline] = useState<{ rows: Map<number, number>; cols: Map<number, number>; maxRow: number; maxCol: number } | null>(null);
  const [tables, setTables] = useState<TableView[]>([]);
  const [protection, setProtection] = useState<ProtectionView | null>(null);
  const [pageSetupState, setPageSetupState] = useState<PageSetup | null>(null);
  const [showPageBreaks, setShowPageBreaks] = useState(false);
  const { previewing, zoom, setZoom, loadPageView, showPreview } = usePageView(tab.kind === "sheet" ? tab.index : null, baseZoom, setBaseZoom, () => void refreshInfo());
  // 수식 분석: trace arrows, and the sheets showing formulas (Ctrl+`).
  const [arrows, setArrows] = useState<TraceArrow[]>([]);
  const traceFrontier = useRef<{ kind: "prec" | "dep"; root: string; cells: { sheet: number; row: number; col: number }[] } | null>(null);
  const [formulaSheets, setFormulaSheets] = useState<Set<number>>(() => new Set());
  const [msgBox, setMsgBox] = useState<string | null>(null);
  const [sheetDialog, setSheetDialog] = useState<{ kind: "move"; sheet: number } | { kind: "unhide" } | { kind: "headerFooter" } | null>(null);
  const [tabColorAt, setTabColorAt] = useState<{ sheet: number; x: number; y: number } | null>(null);
  const dragDashboard = useRef<number | null>(null);
  const dragTab = useRef<number | null>(null);
  const [dragOver, setDragOver] = useState<number | null>(null);
  const protectionRef = useRef<ProtectionView | null>(null);
  protectionRef.current = protection;
  const linkClick = useRef<{ r: number; c: number; t: number } | null>(null);
  const [findMsg, setFindMsg] = useState<string | null>(null);
  const [errorPrefs, setErrorPrefs] = useState<ErrorPrefs>(loadErrorPrefs);
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);
  const [copyMark, setCopyMark] = useState<{ tab: string; range: Range | Range[]; cut: boolean } | null>(null);
  const [acIndex, setAcIndex] = useState(0);
  const [acDismissed, setAcDismissed] = useState(false);
  const [source, setSource] = useState<SheetSource | DataSource | null>(null);
  const [charts, setCharts] = useState<Chart[]>([]);
  const [chartVersion, setChartVersion] = useState(0);
  // 서식 복사: the picked source; a locked brush stays after a stroke.
  const [painter, setPainterState] = useState<Painter | null>(null);
  const painterRef = useRef<Painter | null>(null);
  const setPainter = (p: Painter | null) => {
    painterRef.current = p;
    setPainterState(p);
  };
  const [selectedChart, setSelectedChart] = useState<number | null>(null);
  const [pictures, setPictures] = useState<Picture[]>([]);
  const [selectedPicture, setSelectedPicture] = useState<number | null>(null);
  const [shapes, setShapes] = useState<Shape[]>([]);
  const [sparklines, setSparklines] = useState<SparklineView[]>([]);
  const [pivotToggles, setPivotToggles] = useState<PivotToggle[]>([]);
  const [slicers, setSlicers] = useState<SlicerView[]>([]);
  const [selectedSlicer, setSelectedSlicer] = useState<number | null>(null);
  const [selectedShape, setSelectedShape] = useState<number | null>(null);
  const [editingShape, setEditingShape] = useState<number | null>(null);
  const [hoverMemo, setHoverMemo] = useState<Pos | null>(null);
  const [editMemo, setEditMemo] = useState<Pos | null>(null);
  const [showMemos, setShowMemos] = useState(false);
  const [openComment, setOpenComment] = useState<(Pos & { sheet: number }) | null>(null);
  const [hoverComment, setHoverComment] = useState<Pos | null>(null);
  const [showComments, setShowComments] = useState(false);
  /** 차트 서식: the chart it is open for, and the part shown. */
  const [chartFormat, setChartFormat] = useState<{ id: number; part: FormatPart | null } | null>(null);
  const [commentAuthor, setCommentAuthor] = useState(loadCommentAuthor);
  const [, force] = useState(0);
  const gridPerf = useRef({ renderMs: 0, commits: 0 });
  const onGridRender = useCallback((_id: string, _phase: string, actualDuration: number) => {
    gridPerf.current = { renderMs: actualDuration, commits: gridPerf.current.commits + 1 };
  }, []);

  const sources = useRef(new Map<string, SheetSource | DataSource>());
  const selections = useRef(new Map<string, Selection>());
  const cellInput = useRef<HTMLTextAreaElement>(null);
  const barInput = useRef<HTMLTextAreaElement>(null);
  const nameBox = useRef<HTMLInputElement>(null);
  const sessionRef = useRef<Session | null>(null);
  const selectionRef = useRef(selection);
  const tabRef = useRef(tab);
  const detailRef = useRef(detail);
  const sourceRef = useRef(source);
  const drag = useRef<null | "cell" | "row" | "col" | "point">(null);
  const pageRows = useRef(20);
  const lastCopy = useRef<{ partial: string; full: string | null }>({ partial: "", full: null });
  const tabStartCol = useRef<number | null>(null);
  detailRef.current = detail;
  // A page of a sorted or filtered data sheet can take seconds (saving the
  // row order of a very large table): the progress window follows it too.
  const [gridBusy, setGridBusy] = useState(false);
  // 검토 → 수식 감사 (a floating window, not a modal dialog).
  const [auditOpen, setAuditOpen] = useState(false);
  const [spellOpen, setSpellOpen] = useState(false);
  const [typing, setTyping] = useState(loadTyping);
  const [typingOpen, setTypingOpen] = useState(false);
  /** Alt+↓ on a cell without a validation list: the texts of its column. */
  const [pickList, setPickList] = useState<{ x: number; y: number; items: string[] } | null>(null);
  const [watchOpen, setWatchOpen] = useState(false);
  // The watch window reads its cells again after every change.
  const watchVersion = useMemo(() => ({}), [info, chartVersion]);
  const projectPath = info?.path && /\.cellx$/i.test(info.path) ? info.path : null;
  useEffect(() => {
    setFailedReports([]);
    if (!projectPath) return;
    let alive = true;
    void (async () => {
      try {
        const list = await api.listReports();
        const names: string[] = [];
        for (const r of list.reports) {
          const last = (await api.reportHistory(r.id, 1).catch(() => []))[0];
          if (needsAttention(last)) names.push(r.name);
        }
        if (alive) setFailedReports(names);
      } catch {
        /* the banner is optional */
      }
    })();
    return () => {
      alive = false;
    };
  }, [projectPath]);

  useEffect(() => {
    if (!(source instanceof DataSource)) return;
    source.busyListener = setGridBusy;
    source.errorListener = (e) => fail(e);
    return () => {
      source.busyListener = undefined;
      source.errorListener = undefined;
      setGridBusy(false);
    };
  }, [source]);
  sourceRef.current = source;

  const setSession = (s: Session | null) => {
    sessionRef.current = s;
    setSessionState(s);
    setAcDismissed(false);
  };
  const completeEntry = useEntryCompletion({ enabled: typing.autocomplete, session, sessionRef, setSession, cellInput, barInput });
  const openPickList = async () => {
    const t = tabRef.current;
    const f = selectionRef.current.focus;
    if (t.kind !== "sheet") return;
    const items = await api.columnEntries(t.index, f.r, f.c).catch(() => []);
    const rect = document.querySelector(".cell-editor-host")?.getBoundingClientRect();
    if (items.length && rect) setPickList({ x: rect.left, y: rect.bottom, items });
  };
  const setSelection = (s: Selection) => {
    selectionRef.current = s;
    selections.current.set(tabKey(tabRef.current), s);
    setSelectionState(s);
  };

  const focusGrid = () => requestAnimationFrame(() => cellInput.current?.focus({ preventScroll: true }));

  // ---------------------------------------------------------------- sources
  const sheetIndex = tab.kind === "sheet" ? tab.index : -1;
  const sheetName = (i: number) => info?.sheets[i] ?? "";

  const sourceFor = useCallback(
    async (t: Tab): Promise<SheetSource | DataSource | null> => {
      const k = tabKey(t);
      const existing = sources.current.get(k);
      if (existing) return existing;
      const font = info?.font ?? (["맑은 고딕", 11] as [string, number]);
      if (t.kind === "sheet") {
        const s = new SheetSource(t.index, await api.layout(t.index), font);
        s.showFormulas = formulaSheetsRef.current.has(t.index);
        sources.current.set(k, s);
        return s;
      }
      const table = info?.tables.find((x) => x.name === t.name);
      if (!table) return null;
      const s = new DataSource(table, font);
      sources.current.set(k, s);
      return s;
    },
    [info],
  );

  useEffect(() => {
    let live = true;
    void sourceFor(tab).then((s) => live && setSource(s));
    return () => {
      live = false;
    };
  }, [tab, sourceFor]);

  useEffect(() => {
    if (!source) return;
    return source.subscribe(() => force((x) => x + 1));
  }, [source]);

  const invalidateSheets = async () => {
    // Excel takes the trace arrows away once the sheet changes.
    setArrows((a) => (a.length ? [] : a));
    traceFrontier.current = null;
    await Promise.all([...sources.current.values()].map((s) => (s instanceof SheetSource ? s.invalidate() : null)));
  };

  const formulaSheetsRef = useRef(formulaSheets);
  formulaSheetsRef.current = formulaSheets;

  const toggleShowFormulas = () => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    const next = new Set(formulaSheetsRef.current);
    const on = !next.has(t.index);
    if (on) next.add(t.index);
    else next.delete(t.index);
    setFormulaSheets(next);
    const s = sources.current.get(tabKey(t));
    if (s instanceof SheetSource) s.setShowFormulas(on);
  };

  /** 참조되는/참조하는 셀 추적: each click adds one more level, as in Excel. */
  const trace = async (kind: "prec" | "dep") => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    const f = selectionRef.current.focus;
    const root = `${t.index}:${f.r}:${f.c}`;
    let frontier = traceFrontier.current;
    if (!frontier || frontier.kind !== kind || frontier.root !== root) frontier = { kind, root, cells: [{ sheet: t.index, row: f.r, col: f.c }] };
    const found: TraceArrow[] = [];
    const next: { sheet: number; row: number; col: number }[] = [];
    for (const cell of frontier.cells.slice(0, 200)) {
      const list = await (kind === "prec" ? api.tracePrecedents : api.traceDependents)(cell.sheet, cell.row, cell.col).catch(() => []);
      for (const area of list) {
        if (kind === "prec") {
          found.push({ from: area, to: cell });
          for (let r = area.row1; r <= area.row2 && next.length < 400; r++)
            for (let c = area.col1; c <= area.col2 && next.length < 400; c++) next.push({ sheet: area.sheet, row: r, col: c });
        } else {
          found.push({ from: { sheet: cell.sheet, row1: cell.row, col1: cell.col, row2: cell.row, col2: cell.col }, to: { sheet: area.sheet, row: area.row1, col: area.col1 } });
          next.push({ sheet: area.sheet, row: area.row1, col: area.col1 });
        }
      }
    }
    if (!found.length) {
      if (frontier.cells.length === 1 && frontier.cells[0].row === f.r && frontier.cells[0].col === f.c)
        say(kind === "prec" ? "현재 셀에 수식이 없거나 참조하는 셀이 없습니다" : "현재 셀을 참조하는 수식이 없습니다", true);
      return;
    }
    traceFrontier.current = { kind, root, cells: next };
    setArrows((cur) => {
      const keys = new Set(cur.map(arrowKey));
      return [...cur, ...found.filter((a) => !keys.has(arrowKey(a)) && (keys.add(arrowKey(a)), true))];
    });
  };

  // ---------------------------------------------------------------- book
  const refreshInfo = async () => setInfo(await api.bookInfo());

  // Saved connections with a refresh interval refresh on their own while the
  // project is open: remote sources on every interval, local files only when
  // the file changed. Intervals count from when the project was opened, so
  // opening a project does not start a burst of refreshes.
  // The dashboard tab on screen (0: the empty dashboard page), or null for a sheet.
  const [dashboardTab, setDashboardTab] = useState<number | null>(null);
  const [dashboards, setDashboards] = useState<Dashboard[]>([]);
  const lastAutoRefresh = useRef(new Map<string, number>());
  const autoRefreshing = useRef(false);
  useEffect(() => {
    const opened = Date.now();
    lastAutoRefresh.current.clear();
    const tick = async () => {
      if (autoRefreshing.current) return;
      autoRefreshing.current = true;
      try {
        // Checking a local source reads the whole file, so only due ones are asked about.
        const due = dueConnectors(await api.dataConnectors(), lastAutoRefresh.current, opened, Date.now());
        if (due.length === 0) return;
        const isLocal = (c: SavedConnector) => ["local_file", "local_folder"].includes(c.source_type ?? "local_file");
        const localIds = due.filter(isLocal).map((c) => c.id);
        const statuses = localIds.length > 0 ? await api.dataConnectorStatuses(localIds) : [];
        for (const connector of due) {
          lastAutoRefresh.current.set(connector.id, Date.now());
          const local = isLocal(connector);
          const status = statuses.find((item) => item.id === connector.id);
          if (local && (!status?.available || !status.changed)) continue;
          try {
            const table = await api.refreshDataConnector(connector.id, false);
            sources.current.delete(tabKey({ kind: "data", name: table.name }));
            await refreshInfo();
            await invalidateSheets();
            say(`${tr("자동 새로 고침")}: ${connector.name} · ${formatCount(table.rows)} ${tr("행")}`);
          } catch (cause) {
            const text = errorText(cause);
            say(`${tr("자동 새로 고침 실패")}: ${connector.name} · ${text.includes("SCHEMA_DRIFT") ? tr("열 구조가 바뀌어 직접 새로 고쳐야 합니다") : text}`, true);
          }
        }
      } catch {
        /* no project or connectors yet */
      } finally {
        autoRefreshing.current = false;
      }
    };
    const timer = window.setInterval(() => void tick(), 60_000);
    return () => window.clearInterval(timer);
  }, [info?.path]);

  // 자동 보고서 예약: a scheduled run of the open project happened inside the
  // app (unsaved changes): show the new data, and the banner if it failed.
  const onScheduledRun = useRef<(r: RunRecord) => void>(() => {});
  onScheduledRun.current = (r) => {
    void refreshInfo().then(invalidateSheets).catch(() => {});
    say(`${tr("예약 실행")}: ${r.report_name} · ${r.status}${r.error ? ` — ${r.error}` : ""}`, r.status === "failed" || r.status === "partial");
    if (needsAttention(r)) setFailedReports((names) => (names.includes(r.report_name) ? names : [...names, r.report_name]));
  };
  useEffect(() => {
    if (!isTauri()) return;
    let off: (() => void) | undefined;
    let gone = false;
    void listen<RunRecord>("report-scheduled-run", (e) => onScheduledRun.current(e.payload)).then((f) => {
      if (gone) f();
      else off = f;
    }, () => {});
    return () => {
      gone = true;
      off?.();
    };
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    void api.bookInfo().then((i) => {
      setInfo(i);
      setPqNotice(i.power_queries ?? 0);
    }).catch(fail);
    void api.functionNames().then(setFunctions).catch(() => {});
    focusGrid();
  }, []);

  // A hidden sheet is never the one on screen.
  useEffect(() => {
    if (tab.kind !== "sheet" || !info?.tabs?.[tab.index]?.hidden) return;
    const next = info.tabs.findIndex((x) => !x.hidden);
    if (next >= 0) switchTab({ kind: "sheet", index: next });
  }, [info, tab]);

  const infoRef = useRef(info);
  infoRef.current = info;

  /** Active cell details: formula bar text and ribbon state. */
  const loadDetail = useCallback(async () => {
    const f = selectionRef.current.focus;
    const t = tabRef.current;
    if (t.kind !== "sheet") {
      setDetail(null);
      return;
    }
    try {
      const d = await api.cellDetail(t.index, f.r, f.c);
      if (selectionRef.current.focus === f && tabRef.current === t) setDetail(d);
    } catch (e) {
      fail(e);
    }
  }, []);

  useEffect(() => {
    void loadDetail();
  }, [selection.focus, tab, loadDetail]);

  // Status bar: sum, average and count of the selection (sheets only).
  useEffect(() => {
    if (tab.kind !== "sheet") {
      setSelStats(null);
      return;
    }
    const all = rangesOf(selection);
    if (all.length === 1 && isOneCell(all[0])) {
      setSelStats(null);
      return;
    }
    const id = setTimeout(() => {
      api
        .selectionStats(tab.index, all)
        .then((st) => {
          selStatsFor.current = selection;
          setSelStats(st);
        })
        .catch(() => setSelStats(null));
    }, 120);
    return () => clearTimeout(id);
  }, [selection, tab, stats]);

  // AutoFilter of the sheet on screen.
  useEffect(() => {
    if (tab.kind !== "sheet") {
      setFilter(null);
      return;
    }
    let live = true;
    api
      .autoFilter(tab.index)
      .then((f) => live && setFilter(f))
      .catch(() => live && setFilter(null));
    return () => {
      live = false;
    };
  }, [tab, info, chartVersion]);

  // Data validation of the active cell: list arrow and input message.
  useEffect(() => {
    setListOpen(null);
    if (tab.kind !== "sheet") {
      setListItems(null);
      setInputTip(null);
      return;
    }
    const f = selection.focus;
    let live = true;
    api
      .validationAt(tab.index, f.r, f.c)
      .then(async (v) => {
        if (!live) return;
        setInputTip(v && v.show_input && (v.input_title || v.input_message) ? { title: v.input_title, message: v.input_message } : null);
        if (v && v.kind === "List" && v.in_cell_dropdown) {
          const items = await api.listItems(tab.index, f.r, f.c);
          if (live) setListItems(items);
        } else setListItems(null);
      })
      .catch(() => {
        setListItems(null);
        setInputTip(null);
      });
    return () => {
      live = false;
    };
  }, [selection.focus, tab, chartVersion]);

  // Outline, tables, protection and page setup of the sheet on screen.
  useEffect(() => {
    if (tab.kind !== "sheet") {
      setOutline(null);
      setTables([]);
      setProtection(null);
      setPageSetupState(null);
      return;
    }
    let live = true;
    const sheet = tab.index;
    Promise.all([api.outline(sheet), api.tablesOn(sheet), api.protection(sheet), api.pageSetup(sheet), api.pageView(sheet).catch(() => null)])
      .then(([o, t, p, ps, view]) => {
        if (!live) return;
        const rows = new Map(o.rows);
        const cols = new Map(o.cols);
        setOutline(rows.size || cols.size ? { rows, cols, maxRow: Math.max(0, ...rows.values()), maxCol: Math.max(0, ...cols.values()) } : null);
        setTables(t);
        setProtection(p);
        setPageSetupState(ps);
        loadPageView(sheet, view);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [tab, info, chartVersion]);

  // Sparklines and slicers of the sheet on screen; they follow every recalculation.
  useEffect(() => {
    if (tab.kind !== "sheet") {
      setSparklines([]);
      setSlicers([]);
      setPivotToggles([]);
      return;
    }
    let live = true;
    void api.sparklines(tab.index).then((v) => live && setSparklines(v)).catch(() => live && setSparklines([]));
    void api.slicers(tab.index).then((v) => live && setSlicers(v)).catch(() => live && setSlicers([]));
    void api.pivotToggles(tab.index).then((v) => live && setPivotToggles(v)).catch(() => live && setPivotToggles([]));
    return () => {
      live = false;
    };
  }, [tab, info, chartVersion]);

  // Shapes of the sheet on screen.
  useEffect(() => {
    if (tab.kind !== "sheet") {
      setShapes([]);
      return;
    }
    let live = true;
    api
      .shapes(tab.index)
      .then((p) => live && setShapes(p))
      .catch(() => live && setShapes([]));
    return () => {
      live = false;
    };
  }, [tab, info, chartVersion]);

  // Pictures of the sheet on screen.
  useEffect(() => {
    if (tab.kind !== "sheet") {
      setPictures([]);
      return;
    }
    let live = true;
    api
      .pictures(tab.index)
      .then((p) => live && setPictures(p))
      .catch(() => live && setPictures([]));
    return () => {
      live = false;
    };
  }, [tab, info, chartVersion]);

  // Charts of the sheet on screen.
  useEffect(() => {
    if (tab.kind !== "sheet") {
      setCharts([]);
      return;
    }
    let live = true;
    api
      .charts(tab.index)
      .then((c) => live && setCharts(c))
      .catch(() => live && setCharts([]));
    return () => {
      live = false;
    };
  }, [tab, info, chartVersion]);

  const afterChange = async (s?: RecalcStats) => {
    if (s) setStats(s);
    setColumnOffer(null);
    setChartVersion((v) => v + 1);
    await invalidateSheets();
    void loadDetail();
    void refreshInfo();
  };

  const errorActions = (sheet: number): ErrorActions => ({
    fix: async (range, rule, century) => {
      if ((await run("오류 수정", () => api.fixErrors(sheet, range, rule, century))) !== undefined) await afterChange();
    },
    ignore: async (range, rule) => {
      if ((await run("오류 무시", () => api.ignoreErrors(sheet, range, [rule]))) !== undefined) await afterChange();
    },
    evaluate: (row, col) => setDialog({ kind: "evaluate", sheet, row, col }),
    edit: () => {
      const input = detailRef.current?.input ?? "";
      startEdit(input, "edit", "cell", input);
    },
    options: () => setDialog({ kind: "errorOptions" }),
  });

  const switchTab = (t: Tab, keepSession = false) => {
    if (!keepSession && sessionRef.current) void commit("none");
    selections.current.set(tabKey(tabRef.current), selectionRef.current);
    tabRef.current = t;
    setTabState(t);
    setDashboardTab(null);
    const s = selections.current.get(tabKey(t)) ?? START;
    selectionRef.current = s;
    setSelectionState(s);
    focusGrid();
  };

  // ---------------------------------------------------------------- 시트 그룹
  const group = useSheetGroup(info, tab.kind === "sheet" && dashboardTab === null ? tab.index : null, session !== null, {
    refused: (m) => say(m, true),
    // The other grouped sheets changed too: read them again when shown.
    edited: (sheets) => {
      for (const index of sheets) {
        const t = tabRef.current;
        if (t.kind !== "sheet" || t.index !== index) sources.current.delete(tabKey({ kind: "sheet", index }));
      }
    },
  });

  const visibleSheets = () => info?.sheets.filter((_, i) => !info.tabs?.[i]?.hidden) ?? [];

  const clickSheetTab = async (index: number, mods: { ctrl: boolean; shift: boolean }) => {
    const s = sessionRef.current;
    if (s && pointable(s)) return switchTab({ kind: "sheet", index }, true);
    const t = tabRef.current;
    const from = t.kind === "sheet" && dashboardTab === null ? info?.sheets[t.index] : undefined;
    const name = info?.sheets[index];
    if (!info || name === undefined || from === undefined || (!mods.ctrl && !mods.shift)) {
      return switchTab({ kind: "sheet", index });
    }
    // The entry under way goes to the group it was typed in.
    if (s) {
      await commit("none");
      if (sessionRef.current) return;
    }
    const next = clickTab(group.names.current, from, name, visibleSheets(), mods);
    group.apply(next.group);
    if (next.active !== from) switchTab({ kind: "sheet", index: info.sheets.indexOf(next.active) });
  };

  const selectAllSheets = async (index: number) => {
    if (sessionRef.current) await commit("none");
    if (sessionRef.current) return;
    const all = visibleSheets();
    group.apply(all.length > 1 ? all : []);
    switchTab({ kind: "sheet", index });
  };

  // ---------------------------------------------------------------- pivot groups and source rows
  const collapsePivot = async (id: number, change: PivotCollapseChange) => {
    const st = await run("피벗 테이블", () => api.setPivotCollapsed(id, change));
    if (st) await afterChange(st);
  };

  const drillPivot = async (sheet: number, row: number, col: number, asTable = false): Promise<void> => {
    const out = await run("원본 행 보기", () => api.drillPivot(sheet, row, col, asTable));
    if (!out) return;
    if (out.kind === "TooLarge") {
      if (!out.data_sheet) return say(tooLargeMessage(out), true);
      if (window.confirm(tooLargeMessage(out))) await drillPivot(sheet, row, col, true);
      return;
    }
    await refreshInfo();
    await afterChange();
    if (out.kind === "Table") sources.current.delete(tabKey({ kind: "data", name: out.name }));
    switchTab(out.kind === "Sheet" ? { kind: "sheet", index: out.sheet } : { kind: "data", name: out.name });
    say(`${tr("원본 행 수")}: ${formatCount(out.rows)}`);
  };

  /** The pivot cell at the selection, for the ribbon. */
  const activePivotCell = async () => {
    const t = tabRef.current;
    const at = selectionRef.current.focus;
    return t.kind === "sheet" ? await api.pivotCell(t.index, at.r, at.c).catch(() => null) : null;
  };

  // ---------------------------------------------------------------- dashboard tabs
  useEffect(() => {
    if (!isTauri()) return;
    let live = true;
    void api.dashboards().then((list) => live && setDashboards(list)).catch(() => {});
    return () => {
      live = false;
    };
  }, [info]);

  // The grid stays mounted behind a dashboard, so it must not take keys or clicks.
  const workspaceBody = useRef<HTMLDivElement>(null);
  useEffect(() => {
    workspaceBody.current?.toggleAttribute("inert", dashboardTab !== null);
  }, [dashboardTab]);

  const showDashboard = async (id: number) => {
    if (sessionRef.current) await commit("none");
    if (sessionRef.current) return;
    (document.activeElement as HTMLElement | null)?.blur();
    setDashboardTab(id);
  };

  const renameDashboard = async (d: Dashboard) => {
    const name = await ask("이름 바꾸기", "새 이름", d.name);
    if (!name?.trim()) return;
    if (await run("이름 바꾸기", () => api.saveDashboard({ ...d, name: name.trim() }))) await refreshInfo();
  };

  const deleteDashboard = async (d: Dashboard) => {
    if (!window.confirm(tr("이 대시보드를 삭제할까요? 차트·피벗·데이터는 지워지지 않습니다."))) return;
    if (!(await run("대시보드 삭제", () => api.deleteDashboard(d.id).then(() => true)))) return;
    const rest = dashboards.filter((x) => x.id !== d.id);
    setDashboardTab((now) => (now === d.id ? rest[0]?.id ?? null : now));
    await refreshInfo();
  };

  const moveDashboard = async (id: number, to: number) => {
    if (!(await run("시트 이동", () => api.moveDashboard(id, to).then(() => true)))) return;
    await refreshInfo();
  };

  // ---------------------------------------------------------------- selection helpers
  /** The active range; with several ranges, commands use `ranges()` or refuse (`refuseMulti`). */
  const range = () => mainRange(selectionRef.current);
  const ranges = () => rangesOf(selectionRef.current);
  /** Says so, as Excel does, when a command cannot take several ranges. */
  const refuseMulti = () => {
    if (ranges().length === 1) return false;
    setMsgBox(tr(MULTI_MSG));
    return true;
  };
  const rowCount = () => sourceRef.current?.rows.count ?? 1;
  const colCount = () => sourceRef.current?.cols.count ?? 1;
  const clamp = (p: Pos): Pos => ({
    r: Math.min(Math.max(1, p.r), rowCount()),
    c: Math.min(Math.max(1, p.c), colCount()),
  });
  const moveTo = (p: Pos, extend = false) => {
    const q = clamp(p);
    setSelection(extend ? extendSelection(selectionRef.current, q) : { anchor: q, focus: q });
  };

  /** What the formula bar shows for the active cell (synchronously, from loaded data). */
  const shownInput = (): string => {
    const t = tabRef.current;
    const f = selectionRef.current.focus;
    if (t.kind === "sheet") return detailRef.current?.input ?? "";
    const src = sourceRef.current;
    return src instanceof DataSource ? (src.cell(f.r, f.c)?.text ?? "").replace(/,/g, "") : "";
  };

  const currentInput = async (): Promise<string> => {
    const t = tabRef.current;
    const f = selectionRef.current.focus;
    if (t.kind === "sheet") return (await api.cellDetail(t.index, f.r, f.c)).input;
    return shownInput();
  };

  // ---------------------------------------------------------------- editing
  /** On a protected sheet, cells are locked unless 잠금 was turned off for them. */
  const lockedCell = (p: Pos) => {
    const pr = protectionRef.current;
    if (!pr?.protected || tabRef.current.kind !== "sheet") return false;
    return !pr.unlocked.some((u) => p.r >= u.r0 && p.r <= u.r1 && p.c >= u.c0 && p.c <= u.c1);
  };

  const newSession = (text: string, mode: Session["mode"], origin: Session["origin"], original: string): Session | null => {
    const pos = selectionRef.current.focus;
    const src = sourceRef.current;
    if (tabRef.current.kind === "data" && !(src instanceof DataSource && src.rowId(pos.r) !== undefined)) return null;
    if (lockedCell(pos)) {
      setMsgBox(PROTECTED_MSG);
      return null;
    }
    // Editing a text keeps the fonts of its parts; typing over it does not.
    const runs = mode === "edit" && tabRef.current.kind === "sheet" ? src?.cell(pos.r, pos.c)?.runs : undefined;
    return { tab: tabRef.current, pos, text, original, caret: text.length, mode, origin, point: null, runs };
  };

  const startEdit = (text: string, mode: Session["mode"], origin: Session["origin"], original?: string) => {
    const s = newSession(text, mode, origin, original ?? text);
    if (!s) return;
    setSession(s);
    if (origin === "cell") {
      requestAnimationFrame(() => {
        const el = cellInput.current;
        if (el) {
          el.focus({ preventScroll: true });
          el.setSelectionRange(text.length, text.length);
        }
      });
    }
  };

  const commit = async (move: "down" | "up" | "right" | "left" | "none", fill = false) => {
    let s = sessionRef.current;
    if (!s) return;
    if (accepted(s) !== s.text) s = { ...s, text: accepted(s), complete: undefined };
    // The tab clicked to commit may end the group while this waits.
    const grouped = sheetGroup();
    // Excel refuses a formula that does not parse or has a wrong number of
    // arguments and stays in edit mode.
    if (s.tab.kind === "sheet" && s.text.startsWith("=") && s.text !== s.original) {
      const problem = await api.formulaProblem(s.tab.index, s.pos.r, s.pos.c, s.text).catch(() => null);
      if (sessionRef.current !== s) return; // still being typed into
      if (problem) {
        setArgAlert({ problem, session: s });
        return;
      }
    }
    s.group = grouped;
    setSession(null);
    // Back to the sheet being edited if the user pointed into another one.
    if (tabKey(tabRef.current) !== tabKey(s.tab)) switchTab(s.tab, true);
    if (move !== "none" && !fill) moveAfterEntry(s.pos, move);
    focusGrid();
    if (s.text === s.original && !fill) return;
    if (s.tab.kind === "sheet" && !fill) {
      const failure = await api.validateInput(s.tab.index, s.pos.r, s.pos.c, s.text).catch(() => null);
      if (failure) {
        setVAlert({ failure, session: s });
        return;
      }
    }
    await writeSession(s, fill);
  };

  const writeSession = async (s: Session, fill: boolean) => {
    if (s.tab.kind === "sheet") {
      const sheet = s.tab.index;
      const runs = s.runs && !s.text.startsWith("=") ? plainRuns(retype(s.runs, unquoted(s.text, s.runs))) : null;
      const group = s.group ?? [];
      const st = await run("계산 중", () =>
        withGroup(group, () =>
          fill ? api.fillRanges(sheet, ranges(), s.pos.r, s.pos.c, s.text) : runs?.length ? api.setRichText(sheet, s.pos.r, s.pos.c, runs) : api.setCell(sheet, s.pos.r, s.pos.c, s.text),
        ),
      );
      if (st) await afterChange(st);
      const options = corrections(typing);
      if (st && !fill && options && !s.group?.length && !s.text.startsWith("=")) {
        const fixed = await run("계산 중", () => api.autocorrectCell(sheet, s.pos.r, s.pos.c, s.mode === "edit" ? s.original : "", options));
        if (fixed) await afterChange(fixed);
      }
      // A formula typed into a table column that already holds values: offer
      // to make it a 계산된 열 (Excel's AutoCorrect Options).
      if (st && !fill && s.text.startsWith("=")) {
        const offer = await withGroup(group, () => api.calculatedColumnOffer(sheet, s.pos.r, s.pos.c)).catch(() => null);
        if (offer) setColumnOffer({ sheet, r: s.pos.r, c: s.pos.c });
      }
    } else {
      const src = sources.current.get(tabKey(s.tab));
      if (!(src instanceof DataSource)) return;
      const rid = src.rowId(s.pos.r);
      const col = src.column(s.pos.c);
      if (rid === undefined || !col) return;
      const st = await run("저장 중", () => api.updateDataCell(src.info.name, rid, col.name, s.text));
      if (st) {
        src.reload();
        await afterChange(st);
      }
    }
  };

  /** Where the cursor goes after Enter/Tab, including inside a selected range (Excel). */
  const moveAfterEntry = (from: Pos, move: "down" | "up" | "right" | "left") => {
    const [dr, dc] = { down: [1, 0], up: [-1, 0], right: [0, 1], left: [0, -1] }[move];
    const inside = stepInSelection(selectionRef.current, from, move);
    if (inside) return setSelection(inside);
    if (move === "down" && tabStartCol.current !== null) {
      moveTo({ r: from.r + 1, c: tabStartCol.current });
      tabStartCol.current = null;
      return;
    }
    if (move === "right" && tabStartCol.current === null) tabStartCol.current = from.c;
    if (move === "up" || move === "left") tabStartCol.current = null;
    moveTo({ r: from.r + dr, c: from.c + dc });
  };

  /** 글자 서식: opens the dialog for the letters picked in the editor (or the
   * whole text of the cell), with the change `path` asks for. False when the
   * change is for the cell. */
  const editLetters = (path: string, value = ""): boolean => {
    const t = tabRef.current;
    const s = sessionRef.current;
    const detail = detailRef.current;
    if (t.kind !== "sheet" || !detail || (s && tabKey(s.tab) !== tabKey(t))) return false;
    const input = s ? s.text : detail.input;
    if (!hasLetters(input)) return false;
    const pos = s ? s.pos : selectionRef.current.focus;
    if (!s && lockedCell(pos)) {
      setMsgBox(PROTECTED_MSG);
      return true;
    }
    const before = s ? s.runs : sourceRef.current?.cell(pos.r, pos.c)?.runs;
    const text = unquoted(input, before);
    const cut = input.length - text.length;
    const el = s ? (s.origin === "bar" ? barInput.current : cellInput.current) : null;
    const picked: [number, number] = el ? [Math.max(0, el.selectionStart - cut), Math.max(0, el.selectionEnd - cut)] : [0, text.length];
    if (s && picked[0] === picked[1] && path !== "font") return false;
    const runs = styleRuns(before ? retype(before, text) : [{ text }], picked[0], picked[1], path, value, detail.run_font);
    if (!runs) return false;
    setSession(null);
    setDialog({ kind: "richText", sheet: t.index, pos, runs, selection: picked, session: s });
    return true;
  };

  const cancelEdit = () => {
    const s = sessionRef.current;
    setSession(null);
    if (s && tabKey(tabRef.current) !== tabKey(s.tab)) switchTab(s.tab, true);
    focusGrid();
  };

  const pointable = (s: Session) => s.text.startsWith("=") && (s.point !== null || canPointAt(s.text, s.caret));

  /** Sheet prefix for a reference made while viewing another sheet. */
  const pointSheet = (s: Session): string | null => {
    const t = tabRef.current;
    if (t.kind === "sheet" && s.tab.kind === "sheet" && t.index !== s.tab.index) return sheetName(t.index);
    return null;
  };

  /** Places the caret after React has rendered the new text; uses the latest session so quick drags don't race. */
  const setCaretSoon = (s: Session, caret: number) =>
    requestAnimationFrame(() => {
      const cur = sessionRef.current;
      const at = cur ? cur.caret : caret;
      const el = (cur ?? s).origin === "bar" ? barInput.current : cellInput.current;
      if (el && (el.selectionStart !== at || el.selectionEnd !== at)) el.setSelectionRange(at, at);
    });

  const pointAt = (anchor: Pos, focus: Pos) => {
    const s = sessionRef.current;
    if (!s) return;
    // 고른 글(도움말에서 누른 인수)은 참조로 바꾼다.
    const el = s.origin === "bar" ? barInput.current : cellInput.current;
    const picked =
      !s.point && el && el.selectionEnd > el.selectionStart ? { start: el.selectionStart, end: el.selectionEnd, anchor, focus } : s.point;
    const r = insertRef(s.text, s.caret, picked, anchor, focus, pointSheet(s));
    setSession({ ...s, text: r.text, caret: r.caret, point: r.point });
    setCaretSoon(s, r.caret);
  };

  /** Inserts `table[column]` while pointing at a data sheet. */
  const pointTableColumn = (c: number) => {
    const s = sessionRef.current;
    const src = sourceRef.current;
    if (!s || !(src instanceof DataSource)) return;
    const col = src.column(c);
    if (!col) return;
    const text = `${src.info.name}[${col.name}]`;
    const start = s.point ? s.point.start : s.caret;
    const end = s.point ? s.point.end : s.caret;
    const out = s.text.slice(0, start) + text + s.text.slice(end);
    const caret = start + text.length;
    setSession({ ...s, text: out, caret, point: { start, end: caret, anchor: { r: 1, c }, focus: { r: 1, c } } });
    setCaretSoon(s, caret);
  };

  // ---------------------------------------------------------------- function help
  const fnHelp = useFunctionHelp({
    locale,
    sessionRef,
    setSession,
    newSession,
    currentInput,
    tabRef,
    switchTab,
    sheetName,
    commit: () => void commit("none"),
    focusGrid,
    say,
    barInput,
    cellInput,
  });

  // ---------------------------------------------------------------- autocomplete
  const ac = useMemo(() => {
    if (!session || acDismissed) return null;
    const p = functionPrefixAt(session.text, session.caret);
    if (!p) return null;
    const items = completeFunctions(functions, p.prefix, 10);
    if (items.length === 0 || (items.length === 1 && items[0] === p.prefix.toUpperCase())) return null;
    return { ...p, items };
  }, [session, functions, acDismissed]);

  const acceptCompletion = (name: string) => {
    const s = sessionRef.current;
    if (!s || !ac) return;
    const text = s.text.slice(0, ac.start) + name + "(" + s.text.slice(s.caret);
    const caret = ac.start + name.length + 1;
    setSession({ ...s, text, caret, point: null });
    setAcIndex(0);
    setCaretSoon(s, caret);
  };

  // ---------------------------------------------------------------- styles
  const applyStyle = async (path: string, value: string) => {
    if (tabRef.current.kind !== "sheet") return say("데이터 시트에는 서식을 적용할 수 없습니다", true);
    if (sessionRef.current && path.startsWith("font.") && editLetters(path, value)) return;
    const sheet = tabRef.current.index;
    const st = await run("서식", () => api.formatRanges(sheet, ranges(), { styles: [[path, value]] }));
    if (st) await afterChange(st);
  };

  const toggleStyle = (path: "font.b" | "font.i" | "font.u" | "font.strike") => {
    const key = { "font.b": "bold", "font.i": "italic", "font.u": "underline", "font.strike": "strike" } as const;
    const cur = detailRef.current?.style[key[path]] ?? false;
    void applyStyle(path, cur ? "false" : "true");
  };

  const applyFormat = async (r: FormatResult) => {
    if (tabRef.current.kind !== "sheet") return;
    const sheet = tabRef.current.index;
    const ops: [string, string][] = [];
    if (r.numFmt !== undefined) ops.push(["num_fmt", r.numFmt]);
    if (r.wrap !== undefined) ops.push(["alignment.wrap_text", String(r.wrap)]);
    if (r.font !== undefined) ops.push(["font.name", r.font]);
    if (r.size !== undefined) ops.push(["font.size", String(r.size)]);
    if (r.bold !== undefined) ops.push(["font.b", String(r.bold)]);
    if (r.italic !== undefined) ops.push(["font.i", String(r.italic)]);
    if (r.strike !== undefined) ops.push(["font.strike", String(r.strike)]);
    if (r.color !== undefined) ops.push(["font.color", r.color ?? "#000000"]);
    if (detailRef.current) ops.push(...extraOps(r, detailRef.current.style));
    const border = r.border ? { kind: r.border, style: r.borderStyle ?? "thin", color: r.borderColor ?? "#000000" } : undefined;
    const st = await run("서식", () => api.formatRanges(sheet, ranges(), { styles: ops, border, locked: r.locked }));
    if (st) await afterChange(st);
  };

  // ---------------------------------------------------------------- clipboard
  const cachedTexts = (rg: Range) => {
    const src = sourceRef.current;
    if (!src) return [];
    const rows: string[][] = [];
    for (let r = rg.r0; r <= Math.min(rg.r1, rg.r0 + 20000); r++) {
      const row: string[] = [];
      for (let c = rg.c0; c <= Math.min(rg.c1, rg.c0 + 500); c++) row.push(src.cell(r, c)?.text ?? "");
      rows.push(row);
    }
    return rows;
  };

  const doCopy = (cut: boolean, e?: React.ClipboardEvent) => {
    const layout = copyLayout(ranges());
    if (!layout || (cut && layout.ranges.length > 1)) {
      e?.preventDefault();
      setMsgBox(tr(MULTI_MSG));
      return;
    }
    const parts = layout.ranges.map(cachedTexts);
    const text = toTsv(layout.sideBySide ? parts[0].map((_, i) => parts.flatMap((p) => p[i])) : parts.flat());
    if (e) {
      e.preventDefault();
      e.clipboardData.setData("text/plain", text);
    }
    lastCopy.current = { partial: text, full: null };
    setCopyMark({ tab: tabKey(tabRef.current), range: layout.ranges, cut });
    const t = tabRef.current;
    if (t.kind === "sheet") {
      void api.copyRanges(t.index, layout.ranges, cut).then((full) => {
        lastCopy.current.full = full;
        if (!e || full.trim() !== text.trim()) navigator.clipboard?.writeText(full).catch(() => {});
      }).catch(fail);
    } else if (!e) navigator.clipboard?.writeText(text).catch(() => {});
  };

  const doPaste = async (text: string, html = "") => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return say("데이터 시트에는 붙여넣을 수 없습니다", true);
    if (refuseMulti()) return;
    const norm = (s: string) => s.replace(/\r\n/g, "\n").replace(/\n+$/, "");
    const internal =
      copyMark !== null &&
      (norm(text) === norm(lastCopy.current.partial) || (lastCopy.current.full !== null && norm(text) === norm(lastCopy.current.full)));
    const at = range();
    // A table from a web page or Excel keeps its formats; CellX's own copy keeps its formulas.
    const table = !internal && html ? readHtmlTable(html, getActiveLocale()) : null;
    const st = await run("붙여넣는 중", () =>
      table ? api.pasteTable(t.index, at.r0, at.c0, table)
        : api.paste(t.index, at.r0, at.c0, !internal && html ? textWithoutFormulas(text) : text, internal));
    if (st) {
      if (copyMark?.cut) setCopyMark(null);
      await afterChange(st);
    }
  };

  // ---------------------------------------------------------------- 서식 복사
  const startPainter = (lock: boolean) => {
    const t = tabRef.current;
    if (!lock && painterRef.current) return setPainter(null);
    if (t.kind !== "sheet") return say("서식 복사는 일반 시트에서 할 수 있습니다", true);
    // The second click of a double click: keep the source the first one took.
    const picked = painterRef.current ?? { sheet: sheetName(t.index), range: range() };
    setPainter({ ...picked, locked: lock });
    focusGrid();
  };

  /** A mouse selection finished while the brush is on: paint it. */
  const paintSelection = async () => {
    const from = painterRef.current;
    const t = tabRef.current;
    if (!from || t.kind !== "sheet" || sessionRef.current) return;
    const source = infoRef.current?.sheets.indexOf(from.sheet) ?? -1;
    const target = range();
    if (!from.locked || source < 0) setPainter(null);
    if (source < 0) return;
    const done = await run("서식 복사", () => api.paintFormat(source, from.range, t.index, target));
    if (!done) return;
    const [painted, st] = done;
    await afterChange(st);
    setSelection({ anchor: { r: painted.r1, c: painted.c1 }, focus: { r: painted.r0, c: painted.c0 } });
    focusGrid();
  };

  // ---------------------------------------------------------------- shared actions
  const onSheetOnly = <T,>(label: string, fn: (sheet: number) => Promise<T>) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return Promise.resolve(undefined);
    return run(label, () => fn(t.index));
  };

  const insertRows = async () => {
    const st = await onSheetOnly("행 삽입", (s) => api.editLines(s, true, ranges(), "insert"));
    if (st) await afterChange(st);
  };
  const insertColumns = async () => {
    const st = await onSheetOnly("열 삽입", (s) => api.editLines(s, false, ranges(), "insert"));
    if (st) await afterChange(st);
  };
  const deleteRows = async () => {
    const st = await onSheetOnly("행 삭제", (s) => api.editLines(s, true, ranges(), "delete"));
    if (st) await afterChange(st);
  };
  const deleteColumns = async () => {
    const st = await onSheetOnly("열 삭제", (s) => api.editLines(s, false, ranges(), "delete"));
    if (st) await afterChange(st);
  };
  const wholeCols = () => {
    return ranges().every((rg) => rg.r0 === 1 && rg.r1 >= rowCount());
  };
  const cellMoves = useCellMoves({
    onSheet: () => tabRef.current.kind === "sheet",
    ranges,
    size: () => ({ rows: rowCount(), cols: colCount() }),
    tables,
    copied: copyMark && (copyMark.cut ? "cut" : "copy"),
    run: onSheetOnly,
    done: async (st) => {
      setCopyMark(null);
      await afterChange(st);
    },
    refuse: (m) => say(m, true),
    refuseMulti,
    focus: focusGrid,
  });

  const clearRange = async (what: "contents" | "formats" | "all") => {
    const st = await onSheetOnly("지우는 중", (s) => api.clearRanges(s, ranges(), what));
    if (st) await afterChange(st);
  };

  const insertCheckboxes = async () => {
    const st = await onSheetOnly("확인란", (s) => api.insertCheckboxes(s, ranges()));
    if (st) await afterChange(st);
  };
  const toggleCheckboxes = async (rs: Range[]) => {
    const st = await onSheetOnly("확인란", (s) => api.toggleCheckboxes(s, rs));
    if (st) await afterChange(st);
  };

  const autosum = async (fn = "SUM") => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    const f = selectionRef.current.focus;
    const formula = (await api.autosumFormula(t.index, f.r, f.c)).replace("=SUM(", `=${fn}(`);
    // Like Excel: the proposal goes into the editor with its range selected for review.
    startEdit(formula, "enter", "cell", detailRef.current?.input ?? "");
    requestAnimationFrame(() => {
      const open = formula.indexOf("(") + 1;
      cellInput.current?.setSelectionRange(open, formula.length - 1);
    });
  };

  const fillDir = async (dir: "down" | "right") => {
    if (refuseMulti()) return;
    const rg = range();
    let src: Range;
    let target: Range = rg;
    if ((dir === "down" && rg.r0 === rg.r1) || (dir === "right" && rg.c0 === rg.c1)) {
      // One row/column selected: copy from the cell above / to the left (Excel).
      src = dir === "down" ? { ...rg, r0: rg.r0 - 1, r1: rg.r0 - 1 } : { ...rg, c0: rg.c0 - 1, c1: rg.c0 - 1 };
      if (src.r0 < 1 || src.c0 < 1) return;
      target = dir === "down" ? { ...rg, r0: src.r0 } : { ...rg, c0: src.c0 };
    } else {
      src = dir === "down" ? { ...rg, r1: rg.r0 } : { ...rg, c1: rg.c0 };
    }
    const st = await onSheetOnly("채우기", (s) => api.copyFill(s, src, target));
    if (st) await afterChange(st);
  };

  const [fillAcrossOpen, setFillAcrossOpen] = useState(false);
  const fillAcross = async (what: "all" | "contents" | "formats") => {
    if (refuseMulti()) return;
    const st = await onSheetOnly("채우기", (s) => api.fillAcross(s, range(), what));
    if (st) await afterChange(st);
  };

  const setSize = async (rows: boolean) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    const rg = range();
    const cur = rows ? sourceRef.current?.rows.size(rg.r0) : sourceRef.current?.cols.size(rg.c0);
    const v = await ask(rows ? "행 높이" : "열 너비", rows ? "행 높이 (픽셀)" : "열 너비 (픽셀)", String(Math.round(cur ?? 0)));
    const n = Number(v);
    if (!v || !Number.isFinite(n) || n < 0) return;
    await api.editLines(t.index, rows, ranges(), { size: n }).catch(fail);
    await afterChange();
  };

  const autofit = async (c0: number, c1: number) => {
    const src = sourceRef.current;
    const ctx = document.createElement("canvas").getContext("2d")!;
    if (src instanceof DataSource) {
      for (let c = c0; c <= c1; c++) {
        ctx.font = fontCss(undefined, src.font, 1);
        let w = ctx.measureText(`${src.colHeader(c)}  ${src.colSubHeader(c)}`).width + 24;
        for (let r = 1; r <= Math.min(src.total, 300); r++) w = Math.max(w, ctx.measureText(src.cell(r, c)?.text ?? "").width + 12);
        src.cols.set(c, Math.ceil(w));
      }
      force((x) => x + 1);
      return;
    }
    if (!(src instanceof SheetSource)) return;
    for (let c = c0; c <= c1; c++) {
      const vp = await api.viewport(src.sheet, 1, c, Math.min(Math.max(1, src.lastRow), 20000), c);
      let w = 0;
      for (const cell of vp.cells) {
        if (!cell.text || src.mergeAt(cell.row, cell.col)) continue;
        ctx.font = fontCss(cell.style, src.font, 1);
        w = Math.max(w, (cell.runs ? richWidth(ctx, cell.runs, cell.style, src.font, fontCss) : cell.style && needsLayout(cell.style) ? layoutWidth(ctx, cell.text, cell.style, src.font) : ctx.measureText(cell.text).width) + 10);
      }
      if (w > 0) await api.setColumnWidth(src.sheet, c, c, Math.ceil(w)).catch(fail);
    }
    await afterChange();
  };

  const hide = async (rows: boolean, hidden: boolean) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    await api.editLines(t.index, rows, ranges(), hidden ? "hide" : "unhide").catch(fail);
    await afterChange();
  };

  const freeze = async (kind: "panes" | "row" | "col" | "none") => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    const f = selectionRef.current.focus;
    const [r, c] = kind === "panes" ? [f.r - 1, f.c - 1] : kind === "row" ? [1, 0] : kind === "col" ? [0, 1] : [0, 0];
    await api.setFrozen(t.index, r, c).catch(fail);
    await afterChange();
  };

  /** Ctrl+A: the current region first, then the whole sheet. */
  const selectRegionOrAll = async () => {
    const t = tabRef.current;
    if (t.kind === "sheet") {
      const cur = range();
      const f = selectionRef.current.focus;
      const reg = await api.currentRegion(t.index, f.r, f.c);
      const same = reg.r0 === cur.r0 && reg.r1 === cur.r1 && reg.c0 === cur.c0 && reg.c1 === cur.c1;
      const single = reg.r0 === reg.r1 && reg.c0 === reg.c1;
      if (!same && !single) {
        setSelection({ anchor: { r: reg.r1, c: reg.c1 }, focus: { r: reg.r0, c: reg.c0 } });
        return;
      }
    }
    setSelection({ anchor: { r: rowCount(), c: colCount() }, focus: { r: 1, c: 1 } });
  };

  // ---------------------------------------------------------------- files
  const resetBook = (i: BookInfo) => {
    sources.current.clear();
    selections.current.clear();
    setCopyMark(null);
    setPainter(null);
    group.apply([]);
    setInfo(i);
    switchTab({ kind: "sheet", index: 0 });
    setSelection(START);
    setDashboards([]);
    // An xlsx with Power Query queries: offer 데이터 → Power Query 가져오기.
    setPqNotice(i.power_queries ?? 0);
  };

  const [recent, setRecent] = useState(loadRecent);
  const changeRecent = useCallback((change: (r: Recent) => Recent) => {
    setRecent((r) => {
      const next = change(r);
      storeRecent(next);
      return next;
    });
  }, []);
  const noteRecent = useCallback((path: string) => changeRecent((r) => remember(r, path)), [changeRecent]);
  // Also a first Save As, a recovered file and the file the app was started with.
  useEffect(() => {
    if (info?.path) noteRecent(info.path);
  }, [info?.path, noteRecent]);

  const { save, saveAs, newBook, openFile, openRecent, openRecovered, recovered, setRecovered, savePrompt, xlsxPrompt, lostPrompt, passwordPrompt } =
    useFileOperations({ infoRef, tabRef, sourceRef, dashboardTab, resetBook, setInfo, opened: noteRecent, run, runDataJob, say, fail });

  const importData = () => importDataFiles({
    locale, setDialog, say, runDataJob, refreshInfo, switchTab, invalidateSheets,
    forgetTable: (name) => sources.current.delete(tabKey({ kind: "data", name })),
  });

  const exportTable = async () => {
    const src = sourceRef.current;
    if (!(src instanceof DataSource)) return;
    const path = await saveDialog({
      defaultPath: `${src.info.name}.csv`,
      filters: [
        { name: "CSV", extensions: ["csv"] },
        { name: tr("Excel 통합 문서"), extensions: ["xlsx"] },
        { name: "Parquet", extensions: ["parquet"] },
      ],
    });
    if (!path) return;
    let encoding: string | null = null;
    if (!/\.(parquet|xlsx)$/i.test(path)) {
      const picked = await new Promise<string | null | undefined>((resolve) => setDialog({ kind: "exportEncoding", resolve }));
      if (picked === undefined) return;
      encoding = picked;
    }
    const ok = await runDataJob("내보내는 중", () => api.exportTable(src.info.name, path, locale, encoding, src.sort, src.filters));
    if (ok !== undefined) say(`내보냈습니다: ${path}`);
  };

  const insertSheet = async () => {
    const i = await run("시트 삽입", api.addSheet);
    if (i) {
      setInfo(i);
      switchTab({ kind: "sheet", index: i.sheets.length - 1 });
    }
  };

  const deleteSheet = async (index: number) => {
    if (index < 0) return;
    const i = await run("시트 삭제", () => api.deleteSheet(index));
    if (i) {
      sources.current.clear();
      selections.current.clear();
      setInfo(i);
      switchTab({ kind: "sheet", index: Math.max(0, Math.min(index - 1, i.sheets.length - 1)) });
    }
  };

  // ---------------------------------------------------------------- sheet tabs: 이동/복사, 탭 색, 숨기기
  const sheetOp = async (label: string, fn: () => Promise<BookInfo>, show?: (i: BookInfo) => number) => {
    if (sessionRef.current) await commit("none");
    const i = await run(label, fn);
    if (!i) return;
    sources.current.clear();
    setInfo(i);
    setChartVersion((v) => v + 1);
    const want = show?.(i);
    if (want !== undefined) switchTab({ kind: "sheet", index: want });
  };

  const moveSheet = (from: number, to: number) => {
    // A group moves together; the sheet on screen stays on screen.
    const t = tabRef.current;
    const shown = group.indices.includes(from) && t.kind === "sheet" ? info?.sheets[t.index] : undefined;
    void sheetOp("시트 이동", () => api.moveSheet(from, to), (i) => (shown === undefined ? to : i.sheets.indexOf(shown)));
  };

  const copySheet = (sheet: number, to: number) =>
    void sheetOp("시트 복사", () => api.copySheet(sheet, to), () => to);

  const hideSheet = (sheet: number) =>
    void sheetOp("시트 숨기기", () => api.setSheetHidden(sheet, true), (i) => {
      const t = tabRef.current;
      if (t.kind === "sheet" && t.index !== sheet) return t.index;
      const next = i.tabs.findIndex((x, k) => k > sheet && !x.hidden);
      return next >= 0 ? next : i.tabs.findIndex((x) => !x.hidden);
    });

  const unhideSheet = (sheet: number) => void sheetOp("숨기기 취소", () => api.setSheetHidden(sheet, false), () => sheet);

  const renameSheet = async (index: number) => {
    const name = await ask("시트 이름 바꾸기", "새 이름", info?.sheets[index] ?? "");
    if (!name) return;
    const i = await run("이름 바꾸기", () => api.renameSheet(index, name));
    if (i) {
      const old = info?.sheets[index];
      group.apply(group.names.current.map((n) => (n === old ? i.sheets[index] : n)));
      setInfo(i);
    }
  };

  const undo = async () => {
    if (sessionRef.current) return;
    const st = await run("실행 취소", api.undo);
    if (st) await afterChange(st);
  };
  const redo = async () => {
    if (sessionRef.current) return;
    const st = await run("다시 실행", api.redo);
    if (st) await afterChange(st);
  };

  const find = async (o: FindOptions) => {
    const t = tabRef.current;
    if (t.kind !== "sheet" || !o.find) return;
    const f = selectionRef.current.focus;
    const matches = async (sheet: number, at: [number, number]) => {
      if (!o.wholeCell) return true;
      const d = await api.cellDetail(sheet, at[0], at[1]);
      const eq = (a: string) => (o.matchCase ? a === o.find : a.toLowerCase() === o.find.toLowerCase());
      return eq(d.input) || eq(d.text);
    };
    // Whole-cell matches: step through the contains-matches of the sheet.
    const searchSheet = async (sheet: number, from: Pos, wrap: boolean): Promise<[number, number] | null> => {
      let cur = from;
      for (let guard = 0; guard < 2000; guard++) {
        const at = await api.find(sheet, o.find, cur.r, cur.c, o.matchCase).catch(() => null);
        if (!at) return null;
        const wrapped = at[0] < from.r || (at[0] === from.r && at[1] <= from.c);
        if (wrapped && !wrap) return null;
        if (await matches(sheet, at)) return at;
        if (guard > 0 && at[0] === from.r && at[1] === from.c) return null;
        cur = { r: at[0], c: at[1] };
      }
      return null;
    };
    const here = await searchSheet(t.index, f, !o.workbook);
    if (here) {
      moveTo({ r: here[0], c: here[1] });
      setFindMsg(null);
      return;
    }
    if (o.workbook) {
      const n = info?.sheets.length ?? 1;
      for (let k = 1; k <= n; k++) {
        const sh = (t.index + k) % n;
        const at = await searchSheet(sh, { r: 0, c: 0 }, false);
        if (at) {
          switchTab({ kind: "sheet", index: sh });
          setSelection({ anchor: { r: at[0], c: at[1] }, focus: { r: at[0], c: at[1] } });
          setFindMsg(null);
          return;
        }
      }
    }
    setFindMsg("찾는 내용이 없습니다.");
  };

  const findAll = async (o: FindOptions, offset: number) => {
    const t = tabRef.current;
    if (!o.workbook && t.kind !== "sheet") {
      setFindMsg(tr("모두 찾기는 일반 시트에서 찾습니다."));
      return null;
    }
    setFindMsg(null);
    return api.findAll(!o.workbook && t.kind === "sheet" ? t.index : null, o.find, o.matchCase, o.wholeCell, offset, FIND_PAGE).catch((e) => {
      fail(e);
      return null;
    });
  };

  const goToMatch = (m: import("./api").FindMatch) => {
    const t = tabRef.current;
    if (t.kind !== "sheet" || t.index !== m.sheet) switchTab({ kind: "sheet", index: m.sheet });
    const at = { r: m.row, c: m.col };
    setSelection({ anchor: at, focus: at });
  };

  const replaceOne = async (o: FindOptions) => {
    const t = tabRef.current;
    if (t.kind !== "sheet" || !o.find) return;
    const f = selectionRef.current.focus;
    const done = await api.replaceInCell(t.index, f.r, f.c, o.find, o.replace, o.matchCase, o.wholeCell).catch(() => false);
    if (done) await afterChange();
    await find(o);
  };

  const replaceAll = async (o: FindOptions) => {
    const t = tabRef.current;
    if (!o.find) return;
    const r = await run("바꾸는 중", () => api.replaceAll(o.workbook ? null : t.kind === "sheet" ? t.index : 0, o.find, o.replace, o.matchCase, o.wholeCell));
    if (!r) return;
    await afterChange(r[1]);
    setFindMsg(r[0] ? `${formatCount(r[0])}개 항목이 바뀌었습니다.` : "찾는 내용이 없습니다.");
  };

  // ---------------------------------------------------------------- data tools
  const sheetOrSay = () => {
    const t = tabRef.current;
    if (t.kind !== "sheet") {
      say("이 기능은 일반 시트에서 씁니다. 데이터 시트는 아래 필터 줄과 열 머리글로 정렬·필터합니다.", true);
      return null;
    }
    return t.index;
  };

  /** Excel's guess: a first row of text above rows holding numbers (or in bold) is a header. */
  const guessHeader = (rg: Range): boolean => {
    if (filter && filter.range.r0 === rg.r0 && filter.range.c0 === rg.c0) return true;
    const src = sourceRef.current;
    if (!src || rg.r1 <= rg.r0) return false;
    let anyText = false;
    let bold = false;
    for (let c = rg.c0; c <= rg.c1; c++) {
      const cell = src.cell(rg.r0, c);
      if (cell?.numeric) return false;
      if (cell?.text) anyText = true;
      if (cell?.style?.bold) bold = true;
    }
    if (!anyText) return false;
    if (bold) return true;
    for (let r = rg.r0 + 1; r <= Math.min(rg.r1, rg.r0 + 20); r++)
      for (let c = rg.c0; c <= rg.c1; c++) if (src.cell(r, c)?.numeric) return true;
    return false;
  };

  const columnChoices = (rg: Range) => (hasHeader: boolean): ColumnChoice[] => {
    const src = sourceRef.current;
    const out: ColumnChoice[] = [];
    for (let c = rg.c0; c <= rg.c1; c++) {
      const head = hasHeader ? src?.cell(rg.r0, c)?.text : "";
      out.push({ col: c, label: head || `열 ${colName(c)}` });
    }
    return out;
  };

  /** The range a data command works on: the selection, or the current region for one cell. */
  const workRange = async (): Promise<Range> => {
    const rg = range();
    const t = tabRef.current;
    if (t.kind === "sheet" && rg.r0 === rg.r1 && rg.c0 === rg.c1) {
      if (filter && rg.r0 >= filter.range.r0 && rg.r0 <= filter.range.r1 && rg.c0 >= filter.range.c0 && rg.c0 <= filter.range.c1) return filter.range;
      return api.currentRegion(t.index, rg.r0, rg.c0);
    }
    return rg;
  };

  /** 이동 옵션: selects the cells of one kind. */
  const goToSpecial = async (kind: GoToKind) => {
    const sheet = sheetOrSay();
    if (sheet === null) return;
    const f = selectionRef.current.focus;
    const found = await run("찾는 중", () => api.goToSpecial(sheet, ranges(), f.r, f.c, kind));
    if (!found) return;
    if (found.too_many) return setMsgBox(tr("떨어진 범위가 너무 많아(8,192개 초과) 선택하지 않았습니다. 찾을 범위를 먼저 좁게 선택하고 다시 시도하세요."));
    if (found.ranges.length === 0) return setMsgBox(tr("해당하는 셀을 찾을 수 없습니다."));
    setSelection(selectionOf(found.ranges));
    say(`선택한 셀: ${formatCount(found.cells)}`);
  };

  const quickSort = async (descending: boolean) => {
    const sheet = sheetOrSay();
    if (sheet === null) return;
    const rg = await workRange();
    const st = await run("정렬", () => api.sortRange(sheet, rg, [{ col: selectionRef.current.focus.c, descending }], guessHeader(rg)));
    if (st) await afterChange(st);
  };

  const toggleFilter = async () => {
    const sheet = sheetOrSay();
    if (sheet === null || refuseMulti()) return;
    const f = await run("필터", () => api.toggleAutoFilter(sheet, range()));
    if (f !== undefined) await afterChange();
  };

  const openFilterMenu = async (col: number, x: number, y: number) => {
    const sheet = sheetOrSay();
    if (sheet === null) return;
    const values = await api.filterValues(sheet, col).catch(fail);
    if (!values) return;
    const nonBlank = values.filter((v) => v.text !== "");
    const numeric = nonBlank.length > 0 && nonBlank.every((v) => !Number.isNaN(Number(v.text.replace(/,/g, ""))));
    setFilterMenu({ col, x, y, values, numeric });
  };

  const followLink = async (p: Pos) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    const l = await api.linkAt(t.index, p.r, p.c).catch(() => null);
    if (!l) return;
    if (!l.internal) {
      await api.openLink(l.target).catch(fail);
      return;
    }
    goTo(l.target);
  };

  /** Jumps to `Sheet!A1`, `A1:B5` or a defined name (이름 상자, F5, internal links). */
  const goTo = async (ref: string): Promise<boolean> => {
    let text = ref.trim().replace(/^=/, "");
    const named = (await api.names().catch(() => [] as NameView[])).find((n) => n.name.toLowerCase() === text.toLowerCase());
    if (named) text = named.formula.replace(/^=/, "");
    const m = /^(?:'?(.+?)'?!)?(\$?[A-Za-z]{1,3}\$?\d+)(?::(\$?[A-Za-z]{1,3}\$?\d+))?$/.exec(text);
    if (!m) return false;
    const a = parseAddr(m[2].replace(/\$/g, ""));
    const b = m[3] ? parseAddr(m[3].replace(/\$/g, "")) : a;
    if (!a || !b) return false;
    if (m[1]) {
      const i = (info?.sheets ?? []).findIndex((n) => n.toLowerCase() === m[1].replace(/''/g, "'").toLowerCase());
      if (i < 0) return false;
      if (tabRef.current.kind !== "sheet" || tabRef.current.index !== i) switchTab({ kind: "sheet", index: i });
    }
    setSelection({ anchor: a, focus: b });
    focusGrid();
    return true;
  };

  /** Builds what to print: the used range (or the selection), sizes, merges and charts. */
  const buildPrintJob = async (selectionOnly: boolean, setup = pageSetupState, other?: PrintSheet): Promise<PrintJob | null> => {
    // The sheet on screen, or another one of its 시트 그룹.
    const { src, t, charts: onCharts, pictures: onPictures, shapes: onShapes, slicers: onSlicers, sparklines: onSparklines } = other ?? {
      src: sourceRef.current,
      t: tabRef.current,
      charts,
      pictures,
      shapes,
      slicers,
      sparklines,
    };
    if (!(src instanceof SheetSource) || t.kind !== "sheet") {
      say("일반 시트만 인쇄할 수 있습니다", true);
      return null;
    }
    // Objects outside the cells widen the printed area, as in Excel.
    const anchors = [...onCharts, ...onPictures, ...onShapes, ...onSlicers.map((v) => v.slicer)].map((o) => o.anchor);
    const selected = range();
    const rg = selectionOnly
      ? { ...selected, r1: Math.min(selected.r1, selected.r0 + 20000) }
      : printRange(setup?.print_area, src.lastRow, src.lastCol, anchors, (c) => src.cols.size(c), (r) => src.rows.size(r));
    const r1 = rg.r1;
    const [vp, layout, chartData] = await Promise.all([
      api.viewport(t.index, rg.r0, rg.c0, r1, rg.c1),
      api.layout(t.index),
      Promise.all(onCharts.map((c) => api.chartData(c.id).then((data) => ({ chart: c, data })).catch(() => null))),
    ]);
    // 인쇄 제목 outside the range prints too.
    const strips = titleStrips(rg, setup?.title_rows, setup?.title_cols);
    const titleCells = (await Promise.all(strips.map((s) => api.viewport(t.index, s.r0, s.c0, s.r1, s.c1)))).flatMap((v) => v.cells);
    const pics = selectionOnly ? [] : await Promise.all(onPictures.map(async (p) => {
      if (p.link) {
        const sheets = infoRef.current?.sheets ?? [];
        const to = parseLink(p.link, sheets);
        const data = to ? await loadRange(to.sheet, to.range, sheets, src.font, [p.id]).catch(() => null) : ("broken" as const);
        if (data) return { picture: p, url: "", face: <PictureFace data={data} width={p.anchor.width} height={p.anchor.height} /> };
      }
      return pictureUrl(p.id).then((url) => ({ picture: p, url })).catch(() => null);
    }));
    const job: PrintJob = {
      title: sheetName(t.index),
      file: infoRef.current?.path?.split(/[\\/]/).pop() ?? "통합 문서1",
      r0: rg.r0,
      c0: rg.c0,
      r1,
      c1: rg.c1,
      colWidth: (c) => src.cols.size(c),
      rowHeight: (r) => src.rows.size(r),
      cells: new Map([...vp.cells, ...titleCells].map((c) => [`${c.row}:${c.col}`, c])),
      merges: layout.merges.map(([r, c, h, w]) => ({ r, c, h, w })),
      font: src.font,
      charts: selectionOnly ? [] : chartData.filter((x): x is NonNullable<typeof x> => !!x),
      pictures: pics.filter((x): x is NonNullable<typeof x> => !!x),
      shapes: selectionOnly ? [] : onShapes,
      slicers: selectionOnly ? [] : onSlicers.map((v) => ({ ...v, firstRow: slicerFirstRow(v.slicer), timelineAt: timelineScroll(v.slicer) })),
      sparklines: onSparklines,
    };
    // Without a print area the range also takes in where text runs on.
    return selectionOnly || setup?.print_area ? job : extendToText(job, job);
  };

  const openPrint = async (selectionOnly = false) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return say("일반 시트만 인쇄할 수 있습니다", true);
    const job = await buildPrintJob(selectionOnly);
    if (!job) return;
    const setup = await api.pageSetup(t.index);
    setPrintState({ job, setup, selection: selectionOnly });
  };

  /** Every sheet of the 시트 그룹 with its own page setup, in tab order. */
  const buildPrintGroup = async (selectionOnly: boolean, active: { job: PrintJob; setup: PageSetup }) => {
    const t = tabRef.current;
    const font = sourceRef.current instanceof SheetSource ? sourceRef.current.font : undefined;
    const out: { job: PrintJob; setup: PageSetup }[] = [];
    for (const index of [...group.indices].sort((a, b) => a - b)) {
      if (t.kind === "sheet" && index === t.index) {
        out.push(active);
        continue;
      }
      if (!font) return null;
      const [layout, setup, onCharts, onPictures, onShapes, onSlicers, onSparklines] = await Promise.all([
        api.layout(index),
        api.pageSetup(index),
        api.charts(index),
        api.pictures(index),
        api.shapes(index),
        api.slicers(index),
        api.sparklines(index),
      ]);
      const job = await buildPrintJob(selectionOnly, setup, {
        src: new SheetSource(index, layout, font),
        t: { kind: "sheet", index },
        charts: onCharts,
        pictures: onPictures,
        shapes: onShapes,
        slicers: onSlicers,
        sparklines: onSparklines,
      });
      if (!job) return null;
      out.push({ job, setup });
    }
    return out;
  };

  const doPrint = async () => {
    const ps = printState;
    if (!ps) return;
    const sheets = group.indices.length ? await buildPrintGroup(ps.selection, ps).catch(fail) : undefined;
    if (group.indices.length && !sheets) return;
    setPrintGroup(sheets || null);
    setPrintJob(ps.job);
    setPrintState(null);
    setShowPageBreaks(true);
    // Two frames: the pages must be laid out before the print dialog takes them.
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        api.printPage().catch(() => window.print());
      }),
    );
  };

  // The cells tell how far text runs, which printing without a print area takes in.
  const textCells = usePrintText(source instanceof SheetSource && tab.kind === "sheet" && (previewing || showPageBreaks) && !pageSetupState?.print_area ? { sheet: tab.index, source, version: info } : null);

  /** The pages of the sheet on screen, from the same computation as printing. */
  const pageLayout = useMemo(() => {
    const src = source;
    if (!(showPageBreaks || previewing) || !(src instanceof SheetSource) || !pageSetupState) return null;
    const anchors = [...charts, ...pictures, ...shapes, ...slicers.map((v) => v.slicer)].map((o) => o.anchor);
    const empty = {
      title: "",
      file: "",
      colWidth: (c: number) => src.cols.size(c),
      rowHeight: (r: number) => src.rows.size(r),
      cells: textCells,
      merges: src.merges,
      font: src.font,
      charts: [],
      pictures: [],
    };
    const pages = (setup: PageSetup) => {
      const range = printRange(setup.print_area, src.lastRow, src.lastCol, anchors, empty.colWidth, empty.rowHeight);
      const area = setup.print_area ? range : extendToText(range, empty);
      return { area, ...paginate({ ...empty, ...area }, setup) };
    };
    const pag = pages(pageSetupState);
    return {
      pages,
      preview: {
        area: pag.area,
        rowPages: pag.rowPages,
        colPages: pag.colPages,
        overThenDown: !!pageSetupState.over_then_down,
        manualRows: pageSetupState.row_breaks,
        manualCols: pageSetupState.col_breaks,
      },
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [showPageBreaks, previewing, source, info, textCells, pageSetupState, chartVersion, charts, pictures, shapes, slicers]);
  /** Page break lines for the normal view (Excel shows them after printing). */
  const pageBreakLines = useMemo(() => {
    const p = showPageBreaks ? pageLayout?.preview : null;
    return p ? { rows: p.rowPages.slice(1).map((x) => x[0]), cols: p.colPages.slice(1).map((x) => x[0]), manualRows: p.manualRows, manualCols: p.manualCols } : null;
  }, [showPageBreaks, pageLayout]);

  const changePageSetup = async (ps: PageSetup) => {
    await api.setPageSetup(ps).catch(fail);
    setPageSetupState(ps);
    await refreshInfo();
  };

  const activeTable = tables.find((t) => t.range.r0 <= selection.focus.r && selection.focus.r <= t.range.r1 && t.range.c0 <= selection.focus.c && selection.focus.c <= t.range.c1) ?? null;

  const updateTable = async (t: TableView, change: Partial<{ new_name: string; style: string; stripes: boolean; totals: boolean }>) => {
    const st = await run("표", () =>
      api.updateTable({ name: t.name, new_name: change.new_name ?? t.name, style: change.style ?? t.style, stripes: change.stripes ?? t.stripes, totals: change.totals ?? t.totals }),
    );
    if (st) await afterChange(st);
  };

  // ---------------------------------------------------------------- sparklines, slicers
  /** 삽입 → 스파크라인: data from the selection (or asked), placed where the user says. */
  const insertSparklines = (kind: SparkKind) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return say("스파크라인은 일반 시트에 넣습니다", true);
    const rg = range();
    const sel = `${colName(rg.c0)}${rg.r0}${rg.r0 === rg.r1 && rg.c0 === rg.c1 ? "" : `:${colName(rg.c1)}${rg.r1}`}`;
    const loc = rg.r0 === rg.r1 && rg.c0 === rg.c1 ? "" : rg.r1 > rg.r0 ? `${colName(rg.c1 + 1)}${rg.r0}:${colName(rg.c1 + 1)}${rg.r1}` : `${colName(rg.c1 + 1)}${rg.r0}`;
    setDialog({ kind: "sparkCreate", spark: kind, data: sel, location: loc });
  };

  const createSparklines = async (kind: SparkKind, data: string, location: string) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    const [a, b] = location.trim().replace(/\$/g, "").split(":");
    const p0 = parseAddr(a ?? "");
    const p1 = b ? parseAddr(b) : p0;
    if (!p0 || !p1) return say("위치 범위가 올바르지 않습니다 (예: F2:F10)", true);
    const [r0, c0, r1, c1] = [p0.r, p0.c, p1.r, p1.c];
    const g = await run("스파크라인 만들기", () => api.addSparklines(t.index, kind, data, { r0, c0, r1, c1 }));
    if (g) await afterChange();
  };

  const sparklineAt = (p: Pos) => sparklines.find((s) => s.row === p.r && s.col === p.c);

  const insertSlicer = async () => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return say("슬라이서를 만들 표나 피벗 테이블 안의 셀을 선택하세요", true);
    if (activeTable) return setDialog({ kind: "slicerInsert", table: activeTable.name, columns: activeTable.columns });
    // A pivot table: its source's fields.
    const at = selectionRef.current.focus;
    const pivot = await api.pivotAt(t.index, at.r, at.c).catch(() => null);
    if (!pivot) return say("슬라이서를 만들 표나 피벗 테이블 안의 셀을 선택하세요", true);
    const fields = await run("슬라이서 삽입", () => api.pivotFields(pivot.source, pivot.sheet));
    if (!fields) return;
    setDialog({ kind: "slicerInsert", table: tr("피벗 테이블"), columns: fields, pivot: pivot.id });
  };

  /** 삽입 → 시간 표시 막대: the date fields of the pivot table at the selected cell. */
  const insertTimeline = async () => {
    const t = tabRef.current;
    const at = selectionRef.current.focus;
    const pivot = t.kind === "sheet" ? await api.pivotAt(t.index, at.r, at.c).catch(() => null) : null;
    if (!pivot) return say("시간 표시 막대를 만들 피벗 테이블 안의 셀을 선택하세요", true);
    const fields = await run("시간 표시 막대 삽입", () => api.pivotDateFields(pivot.id));
    if (!fields) return;
    if (!fields.length) return say("이 피벗 테이블의 원본에는 날짜 필드가 없습니다", true);
    setDialog({ kind: "slicerInsert", table: tr("피벗 테이블"), columns: fields, pivot: pivot.id, timeline: true });
  };

  const pickPeriod = async (id: number, period: [string, string] | null) => {
    const st = await run("시간 표시 막대", () => api.timelineSelect(id, period));
    if (st) await afterChange(st);
  };

  const pickSlicer = async (id: number, values: string[] | null) => {
    const st = await run("슬라이서", () => api.slicerSelect(id, values));
    if (st) await afterChange(st);
  };

  // ---------------------------------------------------------------- shapes
  const deleteShape = async (id: number) => {
    await api.deleteShape(id).catch(fail);
    setSelectedShape(null);
    setSelectedSlicer(null);
    await afterChange();
  };

  const updateShape = async (s: Shape) => {
    await api.updateShape(s).catch(fail);
    await afterChange();
  };

  /** 삽입 → 도형 / 텍스트 상자, at the active cell. A text box is typed into right away. */
  const insertShape = async (kind: ShapeKind) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return say("도형은 일반 시트에 넣습니다", true);
    const f = selectionRef.current.focus;
    const s = await run("도형 삽입", () => api.addShape(t.index, f.r, f.c, kind));
    if (!s) return;
    setSelectedChart(null);
    setSelectedPicture(null);
    setSelectedShape(s.id);
    await afterChange();
    if (kind === "textBox") setEditingShape(s.id);
  };

  // ---------------------------------------------------------------- pictures
  const linkedFaces = useLinkedPictures(pictures, info?.sheets ?? [], sourceRef.current?.font, chartVersion);
  /** The last range copied as a picture: pasted back, it keeps its size at 100%. */
  const lastShot = useRef<Shot | null>(null);

  /** 그림으로 복사 (the selection), and 그림으로 붙여넣기 or 연결된 그림 (the copied range). */
  const pictureOfRange = async (kind: "copy" | "paste" | "link") => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return say("그림은 일반 시트에 넣습니다", true);
    let from = t.index;
    let rg = range();
    if (kind === "copy") {
      if (refuseMulti()) return;
    } else {
      const m = /^s:(\d+)$/.exec(copyMark?.tab ?? "");
      const copied = copyMark && !copyMark.cut ? [copyMark.range].flat() : [];
      if (copied.length !== 1 || !m) return say("먼저 셀 범위 하나를 복사하세요", true);
      from = +m[1];
      rg = copied[0];
    }
    if (cellCount(rg) > MAX_PICTURE_CELLS) return say("그림으로 보일 수 있는 범위는 5000칸까지입니다", true);
    const font = sourceRef.current?.font;
    const sheets = infoRef.current?.sheets ?? [];
    if (!font) return;
    const at = selectionRef.current.focus;
    const added = await run("그림 삽입", async () => {
      const shot = await shoot(await loadRange(from, rg, sheets, font));
      if (kind === "copy") {
        await copyPng(shot.png);
        lastShot.current = shot;
        setCopyMark(null);
        return null;
      }
      return api.addRangePicture(t.index, at.r, at.c, shot.png, shot.width, shot.height, kind === "link" ? [from, rg] : null);
    });
    if (added) {
      setSelectedChart(null);
      setSelectedShape(null);
      setSelectedSlicer(null);
      setSelectedPicture(added.id);
      await afterChange();
    } else if (kind === "copy") say("선택한 범위를 그림으로 복사했습니다");
  };

  const openPictureSource = async (p: Picture) => {
    if (!p.link) return;
    setSelectedPicture(null);
    if (!(await goTo(p.link))) say("연결된 그림의 원본이 삭제되었습니다", true);
  };

  const deletePicture = async (id: number) => {
    await api.deletePicture(id).catch(fail);
    setSelectedPicture(null);
    setSelectedShape(null);
    setSelectedSlicer(null);
    await afterChange();
  };

  const updatePicture = async (p: Picture) => {
    await api.updatePicture(p).catch(fail);
    await afterChange();
  };

  /** 삽입 → 그림: a picture from a file, at the active cell. */
  const insertPicture = async () => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return say("그림은 일반 시트에 넣습니다", true);
    const path = await openDialog({ multiple: false, filters: [{ name: tr("그림"), extensions: ["png", "jpg", "jpeg", "gif", "bmp"] }] });
    if (typeof path !== "string") return;
    const f = selectionRef.current.focus;
    const p = await run("그림 삽입", () => api.addPictureFile(t.index, f.r, f.c, path));
    if (p) {
      setSelectedChart(null);
      setSelectedPicture(p.id);
      await afterChange();
    }
  };

  /** A pasted image (a screenshot, an image copied from a browser). */
  const pastePicture = async (file: File) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return;
    const data = await new Promise<string>((resolve, reject) => {
      const r = new FileReader();
      r.onload = () => resolve(String(r.result));
      r.onerror = () => reject(r.error);
      r.readAsDataURL(file);
    });
    const f = selectionRef.current.focus;
    // A range copied as a picture is drawn at twice its size: keep it at 100%.
    const shot = lastShot.current;
    const image = new Image();
    image.src = data;
    await image.decode?.().catch(() => {});
    const own = shot && Math.abs(image.naturalWidth - shot.width * 2) <= 1 && Math.abs(image.naturalHeight - shot.height * 2) <= 1;
    const p = await run("그림 붙여넣기", () =>
      own ? api.addRangePicture(t.index, f.r, f.c, data, shot.width, shot.height, null) : api.addPictureData(t.index, f.r, f.c, data));
    if (p) {
      setSelectedChart(null);
      setSelectedPicture(p.id);
      await afterChange();
    }
  };

  /** 원래 크기로: the image's own size, at most the size it was inserted at. */
  const resetPictureSize = async (p: Picture) => {
    const face = linkedFaces.get(p.id);
    if (face && typeof face !== "string") return updatePicture({ ...p, anchor: { ...p.anchor, width: Math.round(face.w), height: Math.round(face.h) } });
    const url = await pictureUrl(p.id);
    const img = new Image();
    img.src = url;
    await img.decode().catch(() => {});
    const w = img.naturalWidth || p.anchor.width;
    const h = img.naturalHeight || p.anchor.height;
    await updatePicture({ ...p, anchor: { ...p.anchor, width: w, height: h } });
  };

  // ---------------------------------------------------------------- charts, memos, pivots
  const deleteChart = async (id: number) => {
    await api.deleteChart(id).catch(fail);
    setSelectedChart(null);
    await afterChange();
  };

  const updateChart = async (c: Chart) => {
    await api.updateChart(c).catch(fail);
    await afterChange();
  };

  /** Excel charts the current region when a single cell is selected. */
  const dataRange = async (): Promise<Range> => {
    const rg = range();
    const t = tabRef.current;
    if (t.kind === "sheet" && rg.r0 === rg.r1 && rg.c0 === rg.c1) {
      return api.currentRegion(t.index, rg.r0, rg.c0);
    }
    return rg;
  };

  const insertChart = async (kind: ChartKind) => {
    const t = tabRef.current;
    if (t.kind !== "sheet") return say("차트는 일반 시트의 범위로 만듭니다", true);
    // In a pivot table the chart shows the pivot, not the region around the cell.
    const at = range();
    const pivot = await api.pivotAt(t.index, at.r0, at.c0).catch(() => null);
    const rg = pivot ? at : await dataRange();
    if (!pivot && rg.r0 === rg.r1 && rg.c0 === rg.c1 && !(await currentInput())) return say("차트로 만들 데이터 범위를 선택하세요", true);
    const c = await run("차트 삽입", () => api.addChart(t.index, kind, rg));
    if (c) {
      setSelectedChart(c.id);
      await afterChange();
    }
  };

  /** 삽입 → 피벗 차트: a column chart of the pivot table at the selected cell. */
  const insertPivotChart = async () => {
    const t = tabRef.current;
    const { r, c } = selectionRef.current.focus;
    const pivot = t.kind === "sheet" ? await api.pivotAt(t.index, r, c).catch(() => null) : null;
    if (t.kind !== "sheet" || !pivot) return say("피벗 차트를 만들 피벗 테이블 안의 셀을 선택하세요", true);
    const chart = await run("차트 삽입", () => api.addChart(t.index, "Column", { r0: r, c0: c, r1: r, c1: c }));
    if (chart) {
      setSelectedChart(chart.id);
      await afterChange();
    }
  };

  const openPivotDialog = async () => {
    const t = tabRef.current;
    const sheetIdx = t.kind === "sheet" ? t.index : 0;
    let def: PivotDef = { id: 0, source: { kind: "Range", range: "" }, rows: [], columns: null, values: [], sheet: sheetIdx, row: 1, col: 1, extent: [0, 0] };
    if (t.kind === "data") def = { ...def, source: { kind: "Table", name: t.name } };
    else {
      const rg = await dataRange();
      def = { ...def, source: { kind: "Range", range: `${quoteSheet(sheetName(t.index))}!${addr({ r: rg.r0, c: rg.c0 })}:${addr({ r: rg.r1, c: rg.c1 })}` } };
    }
    setDialog({ kind: "pivot", def });
  };

  const memoAt = (p: Pos) => (sourceRef.current instanceof SheetSource ? sourceRef.current.memoAt(p.r, p.c) : undefined);

  const saveMemo = async (p: Pos, text: string) => {
    const t = tabRef.current;
    setEditMemo(null);
    if (t.kind !== "sheet") return;
    const old = memoAt(p)?.text ?? "";
    if (text === old) return focusGrid();
    const st = await run("메모", () => api.setMemo(t.index, p.r, p.c, text.trim() ? text : null));
    if (st) await afterChange(st);
    focusGrid();
  };

  const threadAt = (p: Pos) => (sourceRef.current instanceof SheetSource ? sourceRef.current.threadAt(p.r, p.c) : undefined);

  // The box closes once another cell or sheet is selected.
  useEffect(() => {
    if (!openComment) return;
    const same = tab.kind === "sheet" && tab.index === openComment.sheet && selection.focus.r === openComment.r && selection.focus.c === openComment.c;
    if (!same) setOpenComment(null);
  }, [openComment, selection, tab]);

  const commentEdit = async (label: string, edit: () => Promise<RecalcStats>) => {
    const st = await run(label, edit);
    if (st) await afterChange(st);
    return !!st;
  };

  const goToComment = (c: import("./api").CommentThread) => {
    const t = tabRef.current;
    if (t.kind !== "sheet" || t.index !== c.sheet) switchTab({ kind: "sheet", index: c.sheet });
    const at = { r: c.row, c: c.col };
    setSelection({ anchor: at, focus: at });
    setOpenComment({ ...at, sheet: c.sheet });
  };

  const addCf = async (rule: Parameters<typeof api.addConditionalFormat>[2]) => {
    const st = await onSheetOnly("조건부 서식", (s) => api.addConditionalFormat(s, ranges(), rule));
    if (st) await afterChange(st);
  };

  const pasteSpecialNow = async (opts: PasteSpecial) => {
    if (!copyMark) return say("먼저 CellX에서 셀을 복사(Ctrl+C)하세요", true);
    const at = range();
    const st = await onSheetOnly("붙여넣는 중", (s) => api.pasteSpecial(s, at.r0, at.c0, opts));
    if (st) await afterChange(st);
    focusGrid();
  };

  // ---------------------------------------------------------------- 빠른 분석
  /** The tabs that work on the selection now; none hides the button and Ctrl+Q. */
  const quickTabs = (): QuickTab[] => {
    const all = rangesOf(selection);
    if (tab.kind !== "sheet" || session || dialog || painter || editMemo || all.length !== 1 || isOneCell(all[0])) return [];
    if (selectedChart !== null || selectedPicture !== null || selectedShape !== null || selectedSlicer !== null) return [];
    if (!selStats || selStats.count < 2 || selStatsFor.current !== selection) return [];
    if (!protection?.protected) return ["format", "chart", "total", "table", "spark"];
    // A protected sheet: formats if allowed, totals if some cells are unlocked.
    return [...(protection.options.format_cells ? (["format"] as const) : []), ...(protection.unlocked.length ? (["total"] as const) : [])];
  };

  const quickFormat = (f: QuickFormat) => {
    if (f === "greater") return actions.highlight("GreaterThan");
    if (f === "dataBar") actions.dataBar(DATA_BARS[0].color, DATA_BARS[0].gradient);
    else if (f === "colorScale") actions.colorScale(COLOR_SCALES[0].colors);
    else if (f === "iconSet") actions.iconSet(0);
    else if (f === "top10") void addCf({ ...highlightRule("Top10", "10", "", CF_STYLES[0]), percent: true } as Parameters<typeof addCf>[0]);
    else actions.clearCf("selection");
    focusGrid();
  };

  const quickTotal = async (fn: TotalFn, dir: TotalDir) => {
    const t = tabRef.current;
    const src = sourceRef.current;
    if (t.kind !== "sheet" || !(src instanceof SheetSource)) return;
    const label = { sum: "합계", average: "평균", count: "개수", percent: "총합계 비율", running: "누계" }[fn];
    const plan = await run("합계", () =>
      planTotals({ sheet: t.index, fn, dir, range: range(), lastRow: src.lastRow, lastCol: src.lastCol, label: tr(label), viewport: api.viewport }),
    );
    focusGrid();
    if (!plan) return;
    if (plan === "empty") return say("합계를 낼 데이터가 없습니다", true);
    if (plan === "tooLarge") return say("수식이 100,000개를 넘어 합계를 넣지 않았습니다. 범위를 좁혀 주세요.", true);
    if (plan === "noRoom") return say("합계를 넣을 빈 행이나 열을 찾지 못했습니다", true);
    // Checked up front, so that a protected sheet is not left with half the totals.
    if (plan.cells.some(([r, c]) => lockedCell({ r, c }))) return setMsgBox(PROTECTED_MSG);
    const where = dir === "below" ? `${plan.at}` : colName(plan.at);
    const ask = dir === "below" ? "바로 아래에 데이터가 있어 첫 번째 빈 행에 합계를 넣습니다:" : "바로 오른쪽에 데이터가 있어 첫 번째 빈 열에 합계를 넣습니다:";
    if (!plan.adjacent && !window.confirm(`${tr(ask)} ${where}`)) return;
    let st = await run("합계", () => api.setCells(t.index, plan.cells));
    const formats = !protectionRef.current?.protected || protectionRef.current.options.format_cells;
    if (st && fn === "percent" && formats) st = (await run("서식", () => api.formatRanges(t.index, [plan.target], { styles: [["num_fmt", "0.00%"]] }))) ?? st;
    if (st) await afterChange(st);
  };

  const quickShape = async () => {
    const t = tabRef.current;
    const rg = range();
    const s = sampleRange(rg);
    return shapeOf(t.kind === "sheet" ? await api.viewport(t.index, s.r0, s.c0, s.r1, s.c1) : { cells: [] }, rg);
  };

  // ---------------------------------------------------------------- keys on the grid (not editing)
  const gridKey = async (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    const mod = e.ctrlKey || e.metaKey;
    const f = selectionRef.current.focus;
    const t = tabRef.current;
    if (selectedShape !== null) {
      // A selected shape takes Delete, Esc, Enter/F2 (type into it) and the arrow keys.
      const p = shapes.find((x) => x.id === selectedShape);
      if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        await deleteShape(selectedShape);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setSelectedShape(null);
    setSelectedSlicer(null);
        return;
      }
      if (p && (e.key === "Enter" || e.key === "F2") && p.kind !== "line" && p.kind !== "arrow") {
        e.preventDefault();
        setEditingShape(p.id);
        return;
      }
      const nudge: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
      if (p && nudge[e.key]) {
        e.preventDefault();
        const [x, y] = nudge[e.key];
        const a = { ...p.anchor, dx: Math.max(0, p.anchor.dx + x * (mod ? 1 : 4)), dy: Math.max(0, p.anchor.dy + y * (mod ? 1 : 4)) };
        await updateShape({ ...p, anchor: a });
        return;
      }
      if (!mod) return;
    }
    if (selectedPicture !== null) {
      // A selected picture takes Delete, Esc and the arrow keys (a nudge), like in Excel.
      const p = pictures.find((x) => x.id === selectedPicture);
      if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        await deletePicture(selectedPicture);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setSelectedPicture(null);
    setSelectedShape(null);
    setSelectedSlicer(null);
        return;
      }
      const nudge: Record<string, [number, number]> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
      if (p && nudge[e.key]) {
        e.preventDefault();
        const [x, y] = nudge[e.key];
        const a = { ...p.anchor, dx: Math.max(0, p.anchor.dx + x * (mod ? 1 : 4)), dy: Math.max(0, p.anchor.dy + y * (mod ? 1 : 4)) };
        await updatePicture({ ...p, anchor: a });
        return;
      }
      if (!mod) return;
    }
    if (selectedChart !== null) {
      // A selected chart takes Delete and Esc, like a selected shape in Excel.
      if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        await deleteChart(selectedChart);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setSelectedChart(null);
        return;
      }
      setSelectedChart(null);
    }
    if (mod && e.altKey && e.key.toLowerCase() === "v") {
      e.preventDefault();
      actions.pasteSpecial();
      return;
    }
    if (e.key === "F2" && e.shiftKey) {
      e.preventDefault();
      if (mod) actions.newComment();
      else actions.newMemo();
      return;
    }
    if (mod && e.altKey && e.key === "F5") {
      e.preventDefault();
      actions.refreshAll();
      return;
    }
    if (e.altKey && e.shiftKey && (e.key === "ArrowRight" || e.key === "ArrowLeft")) {
      // Shift+Alt+→ groups, Shift+Alt+← ungroups (rows unless whole columns are selected).
      e.preventDefault();
      const rows = !wholeCols();
      if (e.key === "ArrowRight") actions.group(rows);
      else actions.ungroup(rows);
      return;
    }
    if (mod && !e.shiftKey && (e.key.toLowerCase() === "t" || e.key.toLowerCase() === "l")) {
      e.preventDefault();
      actions.formatAsTable("TableStyleMedium2");
      return;
    }
    if (e.altKey && e.key === "ArrowDown" && listItems) {
      // Alt+↓ opens the list of a validation rule, like the arrow next to the cell.
      e.preventDefault();
      const rect = document.querySelector(".cell-editor-host")?.getBoundingClientRect();
      if (rect) setListOpen({ x: rect.left, y: rect.bottom });
      return;
    }
    if (e.altKey && e.key === "ArrowDown") {
      e.preventDefault();
      void openPickList();
      return;
    }
    const dir = ARROWS[e.key];
    if (dir) {
      e.preventDefault();
      tabStartCol.current = null;
      const [dr, dc] = DELTA[dir];
      if (mod) {
        if (t.kind === "sheet") {
          // Ctrl+Arrow jumps from the moving end of the selection.
          const [r, c] = await api.navigateEdge(t.index, f.r, f.c, dir);
          moveTo({ r, c }, e.shiftKey);
        } else {
          moveTo({ r: dr > 0 ? rowCount() : dr < 0 ? 1 : f.r, c: dc > 0 ? colCount() : dc < 0 ? 1 : f.c }, e.shiftKey);
        }
      } else moveTo({ r: f.r + dr, c: f.c + dc }, e.shiftKey);
      return;
    }
    const k = e.key;
    const code = e.code;
    const handled = () => e.preventDefault();
    if (k === "F3" && e.shiftKey && !mod) {
      handled();
      void fnHelp.openInsert();
      return;
    }
    if (k === "Enter") {
      handled();
      if (copyMark && !mod && !e.shiftKey) {
        // Enter after copying pastes once (Excel), then the marquee goes away.
        await doPaste(lastCopy.current.full ?? lastCopy.current.partial);
        setCopyMark(null);
        return;
      }
      moveAfterEntry(f, e.shiftKey ? "up" : "down");
    } else if (k === "Tab") {
      handled();
      moveAfterEntry(f, e.shiftKey ? "left" : "right");
    } else if (k === "Home") {
      handled();
      moveTo({ r: mod ? 1 : f.r, c: 1 }, e.shiftKey);
    } else if (k === "End" && mod) {
      handled();
      const src = sourceRef.current;
      if (src instanceof SheetSource) moveTo({ r: Math.max(1, src.lastRow), c: Math.max(1, src.lastCol) }, e.shiftKey);
      else moveTo({ r: rowCount(), c: colCount() }, e.shiftKey);
    } else if (k === "PageDown" || k === "PageUp") {
      handled();
      const down = k === "PageDown";
      if (mod) {
        // Ctrl+PageUp/PageDown: previous/next sheet.
        const tabs: Tab[] = [
          ...(info?.sheets ?? []).map((_, i) => ({ kind: "sheet", index: i }) as Tab),
          ...(info?.tables ?? []).map((x) => ({ kind: "data", name: x.name }) as Tab),
        ];
        const i = tabs.findIndex((x) => tabKey(x) === tabKey(t));
        const next = tabs[i + (down ? 1 : -1)];
        if (next) switchTab(next);
        return;
      }
      if (e.altKey) moveTo({ r: f.r, c: f.c + (down ? 10 : -10) }, e.shiftKey);
      else moveTo({ r: f.r + (down ? 1 : -1) * pageRows.current, c: f.c }, e.shiftKey);
    } else if (k === "F2") {
      handled();
      const input = await currentInput();
      startEdit(input, "edit", "cell", input);
    } else if (k === "Delete" && lockedCell(f)) {
      handled();
      setMsgBox(PROTECTED_MSG);
    } else if (k === "Delete") {
      handled();
      void clearRange("contents");
    } else if (k === "Backspace") {
      handled();
      startEdit("", "enter", "cell", shownInput());
    } else if (k === "Escape") {
      handled();
      if (copyMark) {
        setCopyMark(null);
        void api.clearClipboard();
      }
    } else if (k === "F11" && e.shiftKey) {
      handled();
      void insertSheet();
    } else if (k === "F7") {
      handled();
      actions.spelling();
    } else if (k === "F5") {
      handled();
      actions.goToDialog();
    } else if (k === " " && !mod && !e.shiftKey && !e.altKey && sourceRef.current?.cell(f.r, f.c)?.checkbox !== undefined) {
      handled();
      void toggleCheckboxes(ranges());
    } else if (k === " " && e.shiftKey && !mod) {
      handled();
      setSelection({ anchor: { r: range().r0, c: colCount() }, focus: { r: f.r, c: 1 } });
    } else if (k === " " && mod) {
      handled();
      setSelection({ anchor: { r: rowCount(), c: range().c0 }, focus: { r: 1, c: f.c } });
    } else if (e.altKey && (k === "=" || code === "Equal")) {
      handled();
      void autosum("SUM");
    } else if (mod) {
      const lower = k.toLowerCase();
      if (lower === "l" && e.shiftKey) {
        handled();
        void toggleFilter();
        return;
      }
      if (lower === "e" && !e.shiftKey) {
        handled();
        actions.flashFill();
        return;
      }
      if (lower === "k") {
        handled();
        actions.hyperlink();
        return;
      }
      if (k === "F3") {
        handled();
        actions.nameManager();
        return;
      }
      if (code === "Backquote") {
        handled();
        toggleShowFormulas();
        return;
      }
      if (lower === "z") {
        handled();
        void undo();
      } else if (lower === "y") {
        handled();
        void redo();
      } else if (lower === "a") {
        handled();
        void selectRegionOrAll();
      } else if (lower === "b") {
        handled();
        toggleStyle("font.b");
      } else if (lower === "i") {
        handled();
        toggleStyle("font.i");
      } else if (lower === "u") {
        handled();
        toggleStyle("font.u");
      } else if (code === "Digit5" && !e.shiftKey) {
        handled();
        toggleStyle("font.strike");
      } else if (code === "Digit1" && !e.shiftKey) {
        handled();
        if (t.kind === "sheet") setDialog({ kind: "format" });
      } else if (lower === "d") {
        handled();
        void fillDir("down");
      } else if (lower === "r") {
        handled();
        void fillDir("right");
      } else if (code === "Semicolon") {
        handled();
        const now = new Date();
        const p2 = (n: number) => String(n).padStart(2, "0");
        const text = e.shiftKey ? `${now.getHours()}:${p2(now.getMinutes())}` : `${now.getFullYear()}-${p2(now.getMonth() + 1)}-${p2(now.getDate())}`;
        startEdit(text, "enter", "cell", shownInput());
      } else if (e.shiftKey && code === "Digit1") {
        handled();
        void applyStyle("num_fmt", "#,##0.00");
      } else if (e.shiftKey && code === "Digit3") {
        handled();
        void applyStyle("num_fmt", "yyyy-mm-dd");
      } else if (e.shiftKey && code === "Digit4") {
        handled();
        void applyStyle("num_fmt", "₩#,##0");
      } else if (e.shiftKey && code === "Digit5") {
        handled();
        void applyStyle("num_fmt", "0%");
      } else if (e.shiftKey && code === "Backquote") {
        handled();
        void applyStyle("num_fmt", "general");
      } else if (e.shiftKey && (code === "Period" || code === "Comma")) {
        handled();
        const cur = detailRef.current?.style.size ?? 11;
        const next = code === "Period" ? FONT_SIZES.find((s) => s > cur) ?? cur : [...FONT_SIZES].reverse().find((s) => s < cur) ?? cur;
        void applyStyle("font.size", String(next));
      } else if (code === "Equal" || k === "+" || code === "NumpadAdd") {
        handled();
        cellMoves.insert();
      } else if (code === "Minus" || code === "NumpadSubtract") {
        handled();
        cellMoves.remove();
      } else if (code === "Digit9") {
        handled();
        void hide(true, !e.shiftKey);
      } else if (code === "Digit0") {
        handled();
        void hide(false, !e.shiftKey);
      } else if (lower === "f" || lower === "h") {
        handled();
        setFindTab(lower === "h" ? "바꾸기" : "찾기");
        setFindOpen(true);
      } else if (lower === "g") {
        handled();
        actions.goToDialog();
      }
      // Ctrl+C / Ctrl+X / Ctrl+V reach the copy, cut and paste events.
    }
  };

  // ---------------------------------------------------------------- keys while editing
  const editKey = (e: React.KeyboardEvent<HTMLTextAreaElement>, s: Session) => {
    const mod = e.ctrlKey || e.metaKey;
    if (e.altKey && e.key === "ArrowDown" && s.tab.kind === "sheet" && !s.text.startsWith("=")) {
      e.preventDefault();
      void openPickList();
      return;
    }
    // A suggestion shown beside the text goes with the first Delete or Backspace.
    if ((e.key === "Delete" || e.key === "Backspace") && s.complete && s.complete.entry.length > s.text.length && s.text === s.complete.typed && s.complete.shown === s.text) {
      e.preventDefault();
      setSession({ ...s, complete: undefined });
      return;
    }
    if (ac) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        setAcIndex((i) => (i + (e.key === "ArrowDown" ? 1 : ac.items.length - 1)) % ac.items.length);
        return;
      }
      if (e.key === "Tab") {
        e.preventDefault();
        acceptCompletion(ac.items[acIndex % ac.items.length]);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setAcDismissed(true);
        return;
      }
    }
    if (e.key === "Enter") {
      e.preventDefault();
      if (e.altKey) {
        // Alt+Enter: a line break inside the cell.
        const ta = e.currentTarget;
        const caret = ta.selectionStart ?? s.text.length;
        const text = s.text.slice(0, caret) + "\n" + s.text.slice(ta.selectionEnd ?? caret);
        setSession({ ...s, text, caret: caret + 1, point: null });
        requestAnimationFrame(() => ta.setSelectionRange(caret + 1, caret + 1));
        return;
      }
      void commit(mod ? "none" : e.shiftKey ? "up" : "down", mod);
      return;
    }
    if (e.key === "Tab") {
      e.preventDefault();
      void commit(e.shiftKey ? "left" : "right");
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      cancelEdit();
      return;
    }
    // Formats the picked letters; Ctrl+1 opens the same dialog.
    const letters = mod && !e.shiftKey && !e.altKey ? { KeyB: "font.b", KeyI: "font.i", KeyU: "font.u", Digit5: "font.strike", Digit1: "font" }[e.code] : undefined;
    if (letters) {
      e.preventDefault();
      if (!editLetters(letters) && hasLetters(s.text)) say("서식을 바꿀 글자를 먼저 선택하세요");
      return;
    }
    if (e.key === "F2") {
      e.preventDefault();
      setSession({ ...s, mode: s.mode === "enter" ? "edit" : "enter", point: null });
      return;
    }
    if (e.key === "F3" && e.shiftKey && !mod) {
      e.preventDefault();
      void fnHelp.openInsert();
      return;
    }
    if (mod && !e.shiftKey && !e.altKey && e.code === "KeyA" && fnHelp.argsForTypedName(s.text, e.currentTarget.selectionStart ?? s.caret)) {
      e.preventDefault();
      return;
    }
    if (e.key === "F4") {
      e.preventDefault();
      const caret = e.currentTarget.selectionStart ?? s.caret;
      const r = cycleAbsolute(s.text, caret);
      if (r) {
        setSession({ ...s, text: r.text, caret: r.caret, point: null });
        setCaretSoon(s, r.caret);
      }
      return;
    }
    const dir = ARROWS[e.key];
    if (dir && s.mode === "enter" && s.origin === "cell") {
      e.preventDefault();
      if (pointable(s) && tabRef.current.kind === "sheet") {
        // Point mode: arrows move a reference instead of leaving the cell.
        const here = tabKey(tabRef.current) === tabKey(s.tab);
        const base = s.point ? s.point.focus : here ? s.pos : selectionRef.current.focus;
        const [dr, dc] = DELTA[dir];
        const next = clamp({ r: base.r + dr, c: base.c + dc });
        const anchor = e.shiftKey && s.point ? s.point.anchor : next;
        pointAt(anchor, next);
        if (!here) setSelection({ anchor: next, focus: next });
        return;
      }
      void commit(({ Up: "up", Down: "down", Left: "left", Right: "right" } as const)[dir]);
    }
  };

  const onCellKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.key === "Process") return;
    const s = sessionRef.current;
    if (!s) void gridKey(e);
    else editKey(e, s);
  };

  // ---------------------------------------------------------------- mouse
  const onCellDown = (h: Hit, e: React.MouseEvent) => {
    setMenu(null);
    setSelectedChart(null);
    setSelectedPicture(null);
    setSelectedShape(null);
    setSelectedSlicer(null);
    const s = sessionRef.current;
    const src = sourceRef.current;
    const column = src instanceof DataSource ? src.column(h.c) : undefined;
    if (fnHelp.pickDown(h, src instanceof DataSource && column ? { table: src.info.name, name: column.name } : undefined)) {
      drag.current = null;
      return;
    }
    if (s && pointable(s)) {
      if (src instanceof DataSource) {
        if (h.area === "colHeader" || h.area === "cell") pointTableColumn(h.c);
        drag.current = null;
        return;
      }
      if (h.area === "cell") {
        const anchor = e.shiftKey && s.point ? s.point.anchor : { r: h.r, c: h.c };
        pointAt(anchor, { r: h.r, c: h.c });
        drag.current = "point";
        if (tabKey(tabRef.current) !== tabKey(s.tab)) setSelection({ anchor: { r: h.r, c: h.c }, focus: { r: h.r, c: h.c } });
        return;
      }
    }
    if (s) void commit("none");
    tabStartCol.current = null;
    const add = isAddClick(e) && !e.shiftKey && tabRef.current.kind === "sheet" && !painterRef.current;
    const select = (anchor: Pos, focus: Pos) => {
      const cur = selectionRef.current;
      setSelection(add ? addToSelection(cur, anchor, focus) : e.shiftKey ? extendSelection(cur, focus, anchor) : { anchor, focus });
    };
    if (h.area === "corner") {
      setSelection({ anchor: { r: rowCount(), c: colCount() }, focus: { r: 1, c: 1 } });
    } else if (h.area === "colHeader") {
      if (src instanceof DataSource) {
        const col = src.column(h.c);
        if (col) {
          const cur = src.sort;
          const next = cur?.column !== col.name ? { column: col.name, descending: false } : cur.descending ? null : { ...cur, descending: true };
          src.setView(next, src.filters);
        }
        return;
      }
      drag.current = "col";
      const ac0 = e.shiftKey ? selectionRef.current.anchor.c : h.c;
      select({ r: rowCount(), c: ac0 }, { r: 1, c: h.c });
    } else if (h.area === "rowHeader") {
      drag.current = "row";
      const ar = e.shiftKey ? selectionRef.current.anchor.r : h.r;
      select({ r: ar, c: colCount() }, { r: h.r, c: 1 });
    } else {
      drag.current = "cell";
      const at = clamp({ r: h.r, c: h.c });
      select(e.shiftKey ? selectionRef.current.anchor : at, at);
      // A click on a checkbox toggles it (not while an entry is being typed).
      if (h.box && !sessionRef.current && !e.shiftKey && !e.ctrlKey && !e.metaKey) {
        if (lockedCell(at)) setMsgBox(PROTECTED_MSG);
        else void toggleCheckboxes([{ r0: at.r, c0: at.c, r1: at.r, c1: at.c }]);
      }
      // A click on a hyperlink follows it; holding the button selects the cell (Excel).
      linkClick.current = sourceRef.current?.cell(h.r, h.c)?.link && !e.shiftKey && !e.ctrlKey && !e.metaKey ? { r: h.r, c: h.c, t: Date.now() } : null;
    }
    focusGrid();
  };

  const onCellDrag = (h: Hit) => {
    fnHelp.pickDrag(h);
    if (fnHelp.picking()) return;
    const d = drag.current;
    const s = sessionRef.current;
    // The ranges before this one stay (the first range has none).
    const dragTo = (focus: Pos) => setSelection({ ...selectionRef.current, focus });
    if (d === "point" && s?.point) pointAt(s.point.anchor, { r: h.r, c: h.c });
    else if (d === "cell") dragTo({ r: h.r, c: h.c });
    else if (d === "col") dragTo({ r: 1, c: h.c });
    else if (d === "row") dragTo({ r: h.r, c: 1 });
  };

  const onContextMenu = async (h: Hit, x: number, y: number) => {
    setSelectedChart(null);
    setSelectedPicture(null);
    setSelectedShape(null);
    setSelectedSlicer(null);
    if (sessionRef.current) void commit("none");
    if (!isSelected(selectionRef.current, { r: h.r, c: h.c })) {
      if (h.area === "rowHeader") setSelection({ anchor: { r: h.r, c: colCount() }, focus: { r: h.r, c: 1 } });
      else if (h.area === "colHeader") setSelection({ anchor: { r: rowCount(), c: h.c }, focus: { r: 1, c: h.c } });
      else moveTo({ r: h.r, c: h.c });
    }
    const onSheet = tabRef.current.kind === "sheet";
    const clip: MenuItem[] = [
      { label: "잘라내기", shortcut: "Ctrl+X", disabled: !onSheet, onClick: () => doCopy(true) },
      { label: "복사", shortcut: "Ctrl+C", onClick: () => doCopy(false) },
      { label: "붙여넣기", shortcut: "Ctrl+V", disabled: !onSheet, onClick: () => actions.paste() },
      { separator: true },
    ];
    const format: MenuItem = { label: "셀 서식...", shortcut: "Ctrl+1", onClick: () => setDialog({ kind: "format" }) };
    let items: MenuItem[];
    if (!onSheet) items = [clip[1]];
    else if (h.area === "rowHeader")
      items = [
        ...clip,
        { label: "삽입", onClick: insertRows },
        { label: "삭제", onClick: deleteRows },
        { label: "내용 지우기", onClick: () => clearRange("contents") },
        { separator: true },
        format,
        { label: "행 높이...", onClick: () => setSize(true) },
        { label: "숨기기", onClick: () => hide(true, true) },
        { label: "숨기기 취소", onClick: () => hide(true, false) },
      ];
    else if (h.area === "colHeader")
      items = [
        ...clip,
        { label: "삽입", onClick: insertColumns },
        { label: "삭제", onClick: deleteColumns },
        { label: "내용 지우기", onClick: () => clearRange("contents") },
        { separator: true },
        format,
        { label: "열 너비...", onClick: () => setSize(false) },
        { label: "숨기기", onClick: () => hide(false, true) },
        { label: "숨기기 취소", onClick: () => hide(false, false) },
      ];
    else {
      const at = selectionRef.current.focus;
      const memo = memoAt(at);
      const t = tabRef.current;
      const pivot = t.kind === "sheet" ? await api.pivotAt(t.index, at.r, at.c).catch(() => null) : null;
      const pivotCell = pivot && t.kind === "sheet" ? await api.pivotCell(t.index, at.r, at.c).catch(() => null) : null;
      const groupItems = t.kind === "sheet" ? pivotCellMenu(pivotCell, (c) => void collapsePivot(pivotCell!.pivot, c), () => void drillPivot(t.index, at.r, at.c)) : [];
      const pivotItems: MenuItem[] = pivot
        ? [
            ...groupItems,
            { label: "새로 고침", onClick: () => actions.refreshAll() },
            { label: "피벗 테이블 필드...", onClick: () => setDialog({ kind: "pivot", def: pivot }) },
            { label: "피벗 차트", onClick: () => void insertPivotChart() },
            {
              label: "피벗 테이블 삭제",
              onClick: async () => {
                const st = await run("피벗 테이블 삭제", () => api.deletePivot(pivot.id));
                if (st) await afterChange(st);
              },
            },
            { separator: true },
          ]
        : [];
      items = [
        ...clip,
        { label: "선택하여 붙여넣기...", shortcut: "Ctrl+Alt+V", disabled: !copyMark, onClick: () => actions.pasteSpecial() },
        { label: "연결하여 붙여넣기", disabled: !copyMark || copyMark.cut, onClick: () => actions.pasteAs("Link") },
        { label: "그림으로 복사", onClick: () => actions.pictureOfRange("copy") },
        { label: "그림으로 붙여넣기", disabled: !copyMark || copyMark.cut, onClick: () => actions.pictureOfRange("paste") },
        { label: "연결된 그림", disabled: !copyMark || copyMark.cut, onClick: () => actions.pictureOfRange("link") },
        { separator: true },
        ...pivotItems,
        ...(copyMark ? [{ label: copyMark.cut ? "잘라낸 셀 삽입..." : "복사한 셀 삽입...", onClick: cellMoves.insertCopied }] : []),
        { label: "셀 삽입...", shortcut: "Ctrl+Shift++", onClick: cellMoves.insertCells },
        { label: "셀 삭제...", shortcut: "Ctrl+-", onClick: cellMoves.removeCells },
        { label: "행 삽입", onClick: insertRows },
        { label: "열 삽입", onClick: insertColumns },
        { label: "행 삭제", onClick: deleteRows },
        { label: "열 삭제", onClick: deleteColumns },
        ...(cellMoves.inTable()
          ? [
              { label: "위쪽에 표 행 삽입", onClick: () => cellMoves.tableLines(true, "insert_before") },
              { label: "왼쪽에 표 열 삽입", onClick: () => cellMoves.tableLines(false, "insert_before") },
              { label: "표 행 삭제", onClick: () => cellMoves.tableLines(true, "delete") },
              { label: "표 열 삭제", onClick: () => cellMoves.tableLines(false, "delete") },
            ]
          : []),
        { label: "내용 지우기", shortcut: "Delete", onClick: () => clearRange("contents") },
        { separator: true },
        ...(sparklineAt(at)
          ? [
              {
                label: "스파크라인 편집...",
                onClick: async () => {
                  const v = sparklineAt(at);
                  const groups = t.kind === "sheet" ? await api.sparklineGroups(t.index).catch(() => []) : [];
                  const g = groups.find((x) => x.id === v?.group);
                  if (g) setDialog({ kind: "sparkStyle", group: g });
                },
              },
              {
                label: "스파크라인 지우기",
                onClick: async () => {
                  if (refuseMulti()) return;
                  if (t.kind === "sheet" && (await run("스파크라인 지우기", () => api.deleteSparklines(t.index, range()))) !== null) await afterChange();
                },
              },
              { separator: true },
            ]
          : []),
        ...(threadAt(at) ? [] : [{ label: memo ? "메모 편집" : "새 메모", shortcut: "Shift+F2", onClick: () => actions.newMemo() }]),
        ...(memo ? [] : [{ label: threadAt(at) ? "댓글 보기" : "새 댓글", shortcut: "Ctrl+Shift+F2", onClick: () => actions.newComment() }]),
        ...(memo ? [{ label: "메모 삭제", onClick: () => actions.deleteMemo() }] : []),
        { separator: true },
        format,
        ...(t.kind === "sheet" && hasLetters(detailRef.current?.input ?? "") ? [{ label: "글자 서식...", onClick: () => actions.formatLetters() }] : []),
      ];
    }
    if (previewing && onSheet) items = [...items, ...pageMenu(actions, !!pageSetupState?.print_area)];
    setMenu({ x, y, items });
  };

  // ---------------------------------------------------------------- global shortcuts
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      const k = e.key.toLowerCase();
      if (dashboardTab !== null && mod && (k === "z" || k === "y") && !e.defaultPrevented
        && !(e.target instanceof Element && e.target.closest("input, textarea, [contenteditable=true]"))) {
        e.preventDefault();
        void (k === "y" || e.shiftKey ? redo() : undo());
        return;
      }
      if (mod && k === "s") {
        e.preventDefault();
        void (e.shiftKey ? saveAs() : save());
      } else if (e.key === "Escape" && painterRef.current) {
        setPainter(null);
      } else if (mod && k === "o") {
        e.preventDefault();
        void openFile();
      } else if (mod && k === "n") {
        e.preventDefault();
        void newBook();
      } else if (mod && k === "p") {
        e.preventDefault();
        void openPrint();
      } else if (e.key === "F12") {
        e.preventDefault();
        void saveAs();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  // ---------------------------------------------------------------- ribbon actions
  const actions: RibbonActions = {
    newBook,
    open: openFile,
    save,
    saveAs,
    undo,
    redo,
    cut: () => doCopy(true),
    copy: () => doCopy(false),
    paste: async () => {
      let text: string | null = null;
      let html = "";
      try {
        for (const item of (await navigator.clipboard?.read?.()) ?? []) {
          if (item.types.includes("text/html")) html = await (await item.getType("text/html")).text();
          if (item.types.includes("text/plain")) text = await (await item.getType("text/plain")).text();
        }
      } catch {
        html = "";
      }
      try {
        text ||= (await navigator.clipboard?.readText()) ?? null;
      } catch {
        text = null;
      }
      if (!text && copyMark) text = lastCopy.current.full ?? lastCopy.current.partial;
      if (text) await doPaste(text, html);
      else say("클립보드에 붙여넣을 내용이 없습니다. Ctrl+V를 사용해 보세요.", true);
      focusGrid();
    },
    toggle: toggleStyle,
    style: (p, v) => void applyStyle(p, v),
    growFont: (d) => {
      const cur = detailRef.current?.style.size ?? 11;
      const next = d > 0 ? FONT_SIZES.find((s) => s > cur) ?? cur : [...FONT_SIZES].reverse().find((s) => s < cur) ?? cur;
      void applyStyle("font.size", String(next));
    },
    cellStyles: cellStyleActions({
      sheet: () => (tabRef.current.kind === "sheet" ? tabRef.current.index : null),
      cell: () => selectionRef.current.focus,
      ranges,
      ask,
      confirm: (message) => window.confirm(tr(message)),
      run: async (label, fn) => {
        const st = await run(label, fn);
        if (st) await afterChange(st);
        focusGrid();
      },
      query: (label, fn) => run(label, fn),
      say,
    }),
    border: async (kind) => {
      const thick = kind === "OuterThick";
      const st = await onSheetOnly("테두리", (s) => api.formatRanges(s, ranges(), { border: { kind: thick ? "Outer" : kind, style: thick ? "thick" : "thin", color: "#000000" } }));
      if (st) await afterChange(st);
    },
    align: (h) => void applyStyle("alignment.horizontal", detailRef.current?.style.align === h ? "general" : h),
    valign: (v) => void applyStyle("alignment.vertical", v),
    wrap: () => void applyStyle("alignment.wrap_text", detailRef.current?.style.wrap ? "false" : "true"),
    mergeCenter: async () => {
      const merged = detailRef.current?.style.merged;
      const st = await onSheetOnly("병합", (s) => (merged ? api.unmerge(s, range()) : api.merge(s, range(), true)));
      if (st) await afterChange(st);
    },
    incDec: (d) => {
      const cur = detailRef.current?.style.num_fmt ?? "general";
      void applyStyle("num_fmt", d > 0 ? increaseDecimals(cur) : decreaseDecimals(cur));
    },
    formatCells: () => {
      if (tabRef.current.kind !== "sheet" || (sessionRef.current && editLetters("font"))) return;
      setDialog({ kind: "format" });
    },
    formatLetters: () => {
      if (!editLetters("font")) say("글자마다 다른 서식은 텍스트가 든 셀에만 줄 수 있습니다", true);
    },
    insertCells: cellMoves.insertCells,
    insertCopiedCells: cellMoves.insertCopied,
    deleteCells: cellMoves.removeCells,
    tableLines: cellMoves.tableLines,
    insertRows,
    insertColumns,
    deleteRows,
    deleteColumns,
    insertSheet,
    deleteSheet: () => void deleteSheet(sheetIndex),
    rowHeight: () => void setSize(true),
    columnWidth: () => void setSize(false),
    autofitRows: async () => {
      const st = await onSheetOnly("행 높이 자동 맞춤", (s) => api.editLines(s, true, ranges(), "fit"));
      if (st) await afterChange(st);
    },
    autofitColumns: () => {
      void (async () => {
        for (const [a, b] of lineSpans(ranges(), false)) await autofit(a, b);
      })();
    },
    hide: (rows, hidden) => void hide(rows, hidden),
    autosum: (fn) => void autosum(fn),
    fill: (d) => void fillDir(d),
    fillAcross: () => (group.indices.length ? setFillAcrossOpen(true) : say("먼저 시트 탭을 Ctrl+클릭해 시트를 두 개 이상 선택하세요.", true)),
    clear: (w) => void clearRange(w),
    find: () => setFindOpen(true),
    insertFunction: (name) => {
      const s = sessionRef.current;
      if (s) {
        const text = s.text.slice(0, s.caret) + name + "(" + s.text.slice(s.caret);
        const caret = s.caret + name.length + 1;
        setSession({ ...s, text, caret, point: null });
        setCaretSoon(s, caret);
      } else startEdit(`=${name}(`, "enter", "cell", shownInput());
    },
    functionDialog: () => void fnHelp.openInsert(),
    toggleFunctionTip: fnHelp.toggleTip,
    importData,
    toggleSql: () => setShowSql((v) => !v),
    exportTable,
    freeze: (k) => void freeze(k),
    toggleGrid: async () => {
      const src = sourceRef.current;
      if (!(src instanceof SheetSource)) return;
      await api.setShowGridLines(src.sheet, !src.showGrid).catch(fail);
      await afterChange();
    },
    zoom: (z) => setZoom(z),
    pictureOfRange: (kind) => void pictureOfRange(kind),
    pasteAs: (kind) =>
      void pasteSpecialNow({
        what: kind === "Transpose" ? "All" : kind,
        op: "None",
        skip_blanks: false,
        transpose: kind === "Transpose",
      }),
    formatPainter: startPainter,
    pasteSpecial: () => {
      if (!copyMark) return say("먼저 CellX에서 셀을 복사(Ctrl+C)하세요", true);
      setDialog({ kind: "pasteSpecial" });
    },
    highlight: (cf) => tabRef.current.kind === "sheet" && setDialog({ kind: "highlight", cf }),
    dataBar: (color, gradient) => void addCf(dataBarRule(color, gradient)),
    colorScale: (colors) => void addCf(colorScaleRule(colors)),
    iconSet: (i) => void addCf(iconSetRule(ICON_SETS[i].icons as [string, string][])),
    rating: () => void addCf(ratingRule()),
    clearCf: async (scope) => {
      if (scope === "selection" && refuseMulti()) return;
      const st = await onSheetOnly("규칙 지우기", (s) => api.clearConditionalFormats(s, scope === "selection" ? range() : null));
      if (st) await afterChange(st);
    },
    manageCf: () => tabRef.current.kind === "sheet" && setDialog({ kind: "cfManager" }),
    insertChart: (k) => void insertChart(k),
    insertPivotChart: () => void insertPivotChart(),
    insertPicture: () => void insertPicture(),
    insertCheckbox: () => void insertCheckboxes(),
    insertShape: (k) => void insertShape(k),
    insertSparklines: (k) => insertSparklines(k),
    insertSlicer: () => void insertSlicer(),
    insertTimeline: () => void insertTimeline(),
    dataTable: () => {
      const rg = range();
      if (rg.r1 <= rg.r0 || rg.c1 <= rg.c0) return say("입력 값과 수식이 들어 있는 범위 전체를 선택한 뒤 데이터 표를 만드세요", true);
      setDialog({ kind: "dataTable", range: rg });
    },
    scenarios: () => {
      const rg = range();
      const one = rg.r0 === rg.r1 && rg.c0 === rg.c1;
      setDialog({ kind: "scenarios", selection: `$${colName(rg.c0)}$${rg.r0}${one ? "" : `:$${colName(rg.c1)}$${rg.r1}`}` });
    },
    forecastSheet: async () => {
      const t = tabRef.current;
      if (t.kind !== "sheet") return say("예측 시트는 일반 시트의 범위로 만듭니다", true);
      setDialog({ kind: "forecast", sheet: t.index, range: await dataRange() });
    },
    insertPivot: () => void openPivotDialog(),
    pivotGroups: async (collapsed, all) => {
      const cell = await activePivotCell();
      if (!cell?.groups) return say("행 필드가 둘 이상인 피벗 테이블 안의 셀을 선택하세요", true);
      if (!all && !cell.field) return say("접거나 펼칠 필드의 항목 셀을 선택하세요", true);
      await collapsePivot(cell.pivot, all ? { kind: "All", collapsed } : { kind: "Field", field: cell.field!, collapsed });
    },
    refreshAll: async () => {
      const st = await run("새로 고침", api.refreshPivots);
      if (st) {
        await afterChange(st);
        say("피벗 테이블을 새로 고쳤습니다");
      }
    },
    newMemo: () => {
      if (tabRef.current.kind !== "sheet") return say("메모는 일반 시트에 넣을 수 있습니다", true);
      // A cell has a memo or a comment, not both.
      if (threadAt(selectionRef.current.focus)) return actions.newComment();
      setEditMemo(selectionRef.current.focus);
    },
    deleteMemo: async () => {
      const t = tabRef.current;
      const p = selectionRef.current.focus;
      if (t.kind !== "sheet" || !memoAt(p)) return;
      const st = await run("메모 삭제", () => api.setMemo(t.index, p.r, p.c, null));
      if (st) await afterChange(st);
    },
    toggleMemos: () => setShowMemos((v) => !v),
    newComment: () => {
      const t = tabRef.current;
      const p = selectionRef.current.focus;
      if (t.kind !== "sheet") return say("댓글은 일반 시트에 넣을 수 있습니다", true);
      if (memoAt(p)) return say("메모가 있는 셀에는 댓글을 달 수 없습니다. 메모를 먼저 삭제하세요", true);
      setOpenComment({ ...p, sheet: t.index });
    },
    toggleComments: () => setShowComments((v) => !v),
    sortAsc: () => void quickSort(false),
    sortDesc: () => void quickSort(true),
    sortDialog: async () => {
      if (sheetOrSay() === null) return;
      const rg = await workRange();
      setDialog({ kind: "sort", range: rg, header: guessHeader(rg) });
    },
    toggleFilter: () => void toggleFilter(),
    clearFilter: async () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const st = await run("필터 지우기", () => api.clearFilters(sheet));
      if (st) await afterChange(st);
    },
    reapplyFilter: async () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const st = await run("다시 적용", () => api.applyFilter(sheet));
      if (st) await afterChange(st);
    },
    hasFilter: () => !!filter,
    textToColumns: async () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const rg = range();
      if (rg.c0 !== rg.c1) return say("텍스트 나누기는 한 번에 한 열만 할 수 있습니다", true);
      const samples: string[] = [];
      for (let r = rg.r0; r <= Math.min(rg.r1, rg.r0 + 7); r++) samples.push(sourceRef.current?.cell(r, rg.c0)?.text ?? "");
      setDialog({ kind: "textToColumns", range: rg, samples });
    },
    flashFill: async () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const f = selectionRef.current.focus;
      const r = await run("빠른 채우기", () => api.flashFill(sheet, f.r, f.c));
      if (!r) return;
      await afterChange(r[1]);
      say(r[0] ? `빠른 채우기: ${formatCount(r[0])}개 셀을 채웠습니다` : "빠른 채우기: 채울 셀이 없습니다");
    },
    fillSeries: async () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const rg = range();
      const defaults = await run("채우기", () => api.seriesDefaults(sheet, rg));
      if (defaults) setDialog({ kind: "series", range: rg, defaults });
    },
    consolidate: () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const rg = range();
      setDialog({ kind: "consolidate", dest: { r: rg.r0, c: rg.c0 }, sheet: sheetName(sheet) });
    },
    removeDuplicates: async () => {
      if (sheetOrSay() === null) return;
      const rg = await workRange();
      setDialog({ kind: "duplicates", range: rg, header: guessHeader(rg) });
    },
    validation: async () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const f = selectionRef.current.focus;
      setDialog({ kind: "validation", current: await api.validationAt(sheet, f.r, f.c).catch(() => null) });
    },
    dataAnalysis: async () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const rg = await workRange();
      setDialog({ kind: "analysis", sheet, range: rg, header: guessHeader(rg) });
    },
    goalSeek: () => sheetOrSay() !== null && setDialog({ kind: "goalSeek" }),
    solver: () => sheetOrSay() !== null && setDialog({ kind: "solver" }),
    replace: () => {
      setFindTab("바꾸기");
      setFindOpen(true);
    },
    goToDialog: async () => {
      const names = await api.names().catch(() => [] as NameView[]);
      setDialog({ kind: "goTo", names: names.map((n) => n.name) });
    },
    goToSpecial: () => sheetOrSay() !== null && setDialog({ kind: "goToSpecial" }),
    hyperlink: async () => {
      const sheet = sheetOrSay();
      if (sheet === null) return;
      const f = selectionRef.current.focus;
      const current = await api.linkAt(sheet, f.r, f.c).catch(() => null);
      setDialog({ kind: "hyperlink", text: sourceRef.current?.cell(f.r, f.c)?.text ?? "", current });
    },
    tracePrecedents: () => void trace("prec"),
    traceDependents: () => void trace("dep"),
    removeArrows: () => {
      setArrows([]);
      traceFrontier.current = null;
    },
    toggleShowFormulas: () => toggleShowFormulas(),
    evaluateFormula: async () => {
      const t = tabRef.current;
      if (t.kind !== "sheet") return;
      const f = selectionRef.current.focus;
      const d = await api.cellDetail(t.index, f.r, f.c).catch(() => null);
      if (!d?.input.startsWith("=")) return say("수식이 있는 셀을 선택하세요", true);
      setDialog({ kind: "evaluate", sheet: t.index, row: f.r, col: f.c });
    },
    errorCheck: () => {
      const t = tabRef.current;
      if (t.kind === "sheet") setDialog({ kind: "errorCheck", sheet: t.index });
    },
    formulaGraph: () => setDialog({ kind: "formulaGraph" }),
    nameManager: async () => setDialog({ kind: "names", list: await api.names().catch(() => []), startNew: false }),
    relationships: () => setDialog({ kind: "relationships" }),
    reports: () => setDialog({ kind: "reports" }),
    powerQuery: () => {
      setPqNotice(0);
      setDialog({ kind: "powerQuery" });
    },
    measures: () => setDialog({ kind: "measures" }),
    defineName: async () => setDialog({ kind: "names", list: await api.names().catch(() => []), startNew: true }),
    print: () => void openPrint(),
    group: async (rows) => {
      const rg = range();
      const st = await onSheetOnly("그룹", (s) => (rows ? api.group(s, true, rg.r0, rg.r1) : api.group(s, false, rg.c0, rg.c1)));
      if (st) await afterChange(st);
    },
    ungroup: async (rows) => {
      const rg = range();
      const st = await onSheetOnly("그룹 해제", (s) => (rows ? api.ungroup(s, true, rg.r0, rg.r1) : api.ungroup(s, false, rg.c0, rg.c1)));
      if (st) await afterChange(st);
    },
    clearOutline: async () => {
      const st = await onSheetOnly("윤곽 지우기", (s) => api.clearOutline(s));
      if (st) await afterChange(st);
    },
    showDetail: async (show) => {
      const t = tabRef.current;
      const o = outline;
      // On a pivot's item: expand or collapse it, as Excel does.
      const cell = await activePivotCell();
      if (cell?.kind === "label" && cell.expandable) return void (await collapsePivot(cell.pivot, toggled(cell.field!, cell.item!, show)));
      if (t.kind !== "sheet" || !o) return;
      const f = selectionRef.current.focus;
      // The group of the active row (or the one ending just above it).
      const r = o.rows.has(f.r) ? f.r : o.rows.has(f.r - 1) ? f.r - 1 : null;
      if (r === null) return say("그룹 안의 셀을 선택하세요", true);
      const st = await run(show ? "펼치기" : "접기", () => api.toggleGroup(t.index, true, r, o.rows.get(r)!, !show));
      if (st) await afterChange(st);
    },
    subtotal: async () => {
      if (sheetOrSay() === null) return;
      setDialog({ kind: "subtotal", range: await workRange() });
    },
    formatAsTable: async (style) => {
      if (sheetOrSay() === null) return;
      if (activeTable) return void updateTable(activeTable, { style });
      const rg = await workRange();
      setDialog({ kind: "createTable", range: rg, header: guessHeader(rg) || true, style });
    },
    tableName: (name) => activeTable && void updateTable(activeTable, { new_name: name }),
    tableToggle: (key, value) => activeTable && void updateTable(activeTable, { [key]: value }),
    tableToRange: async () => {
      if (!activeTable) return;
      const st = await run("범위로 변환", () => api.convertTableToRange(activeTable.name));
      if (st) await afterChange(st);
    },
    protectBook: () => {
      if (!info?.book_protected) return setDialog({ kind: "bookProtect" });
      if (info.book_password) return setDialog({ kind: "bookUnprotect" });
      void run("통합 문서 보호 해제", () => api.unprotectBook(null)).then(() => refreshInfo());
    },
    customViews: () => setDialog({ kind: "customViews" }),
    compareBooks: () => setDialog({ kind: "compare" }),
    inspectDocument: () => setDialog({ kind: "inspect" }),
    filePassword: () => setDialog({ kind: "filePassword" }),
    recentFiles: () => setDialog({ kind: "recentFiles" }),
    auditFormulas: () => setAuditOpen(true),
    spelling: () => {
      if (group.indices.length) return say(refusedMessage(), true);
      if (sheetOrSay() !== null) setSpellOpen(true);
    },
    autoCorrect: () => setTypingOpen(true),
    watchWindow: () => setWatchOpen((on) => !on),
    iterate: () => setDialog({ kind: "iteration" }),
    customLists: () => setDialog({ kind: "customLists" }),
    quickAnalysis: () => {
      saveQuickButton(!quickButton);
      setQuickButton(!quickButton);
    },
    date1904: () => {
      const on = !info?.date1904;
      const msg = on
        ? "1904 날짜 체계로 바꿉니다. 날짜 셀은 값이 그대로라 4년 1일 뒤의 날짜로 표시됩니다. 계속할까요?"
        : "1900 날짜 체계로 바꿉니다. 날짜 셀은 값이 그대로라 4년 1일 앞의 날짜로 표시됩니다. 계속할까요?";
      if (!window.confirm(msg)) return;
      void run("날짜 체계 변경", () => api.setDate1904(on)).then((st) => {
        if (st) void afterChange(st);
      });
    },
    protectSheet: () => {
      if (sheetOrSay() === null) return;
      if (protection?.protected) {
        if (protection.has_password) setDialog({ kind: "unprotect" });
        else void onSheetOnly("보호 해제", (s) => api.unprotectSheet(s, null)).then(() => afterChange());
      } else setDialog({ kind: "protect" });
    },
    orientation: (landscape) => pageSetupState && void changePageSetup({ ...pageSetupState, landscape }),
    fitWidth: (fit) => pageSetupState && void changePageSetup({ ...pageSetupState, fit, fit_pages: null }),
    printGrid: (v) => pageSetupState && void changePageSetup({ ...pageSetupState, gridlines: v }),
    printHeadings: (v) => pageSetupState && void changePageSetup({ ...pageSetupState, headings: v }),
    printArea: (set) => {
      if (!pageSetupState || (set && refuseMulti())) return;
      void changePageSetup({ ...pageSetupState, print_area: set ? range() : null });
      say(set ? `인쇄 영역: ${selectionLabel(selection)}` : "인쇄 영역을 해제했습니다");
    },
    headerFooter: () => setSheetDialog({ kind: "headerFooter" }),
    printTitles: async (cols) => {
      if (!pageSetupState) return;
      const v = cols
        ? await ask("인쇄 제목", "반복할 열 (예: A:A)", formatTitleCols(pageSetupState.title_cols))
        : await ask("인쇄 제목", "반복할 행 (예: 1:1)", formatTitleRows(pageSetupState.title_rows));
      if (v === null) return;
      const titles = cols ? parseTitleCols(v) : parseTitleRows(v);
      if (!titles) return say("인쇄 제목의 범위를 읽을 수 없습니다", true);
      void changePageSetup(cols ? { ...pageSetupState, title_cols: titles } : { ...pageSetupState, title_rows: titles });
    },
    clearPrintTitles: () => pageSetupState && void changePageSetup({ ...pageSetupState, title_rows: null, title_cols: null }),
    pageBreak: async (kind) => {
      const t = tabRef.current;
      if (t.kind !== "sheet") return;
      const f = selectionRef.current.focus;
      if (kind === "insert") await api.insertPageBreak(t.index, f.r, f.c).catch(fail);
      else if (kind === "remove") await api.removePageBreak(t.index, f.r, f.c).catch(fail);
      else await api.resetPageBreaks(t.index).catch(fail);
      setShowPageBreaks(true);
      setPageSetupState(await api.pageSetup(t.index));
      await refreshInfo();
    },
    togglePageBreaks: () => setShowPageBreaks((v) => !v),
    pageBreakPreview: showPreview,
    zoomToSelection: () => {
      const src = sourceRef.current;
      if (!src) return;
      const rg = range();
      const w = src.cols.offset(rg.c1 + 1) - src.cols.offset(rg.c0);
      const h = src.rows.offset(rg.r1 + 1) - src.rows.offset(rg.r0);
      const host = document.querySelector(".grid-host")?.getBoundingClientRect();
      if (!host || w <= 0 || h <= 0) return;
      setZoom(Math.min(4, Math.max(0.1, Math.floor(Math.min((host.width - 60) / w, (host.height - 30) / h) * 10) / 10)));
    },
  };

  for (const name of ONE_RANGE_ACTIONS) {
    const act = actions[name] as (...args: unknown[]) => void;
    (actions as unknown as Record<string, typeof act>)[name] = (...args) => (refuseMulti() ? undefined : act(...args));
  }

  // ---------------------------------------------------------------- rendering
  const onSheetTab = tab.kind === "sheet";
  const editingHere = session !== null && tabKey(session.tab) === tabKey(tab);
  const editorPos = editingHere ? session!.pos : selection.focus;
  const formulaBarText = session ? session.text : shownInput();

  const refBoxes: RefBox[] = useMemo(() => {
    if (!session || tab.kind !== "sheet") return [];
    const viewName = (info?.sheets[tab.index] ?? "").toLowerCase();
    const ownName = session.tab.kind === "sheet" ? (info?.sheets[session.tab.index] ?? "") : "";
    return refSpans(session.text)
      .filter((s) => (s.sheet ?? ownName).toLowerCase() === viewName)
      .map((s) => ({ range: { r0: s.r0, c0: s.c0, r1: s.r1, c1: s.c1 }, color: s.color }));
  }, [session, tab, info]);

  const scrollTarget = session?.point && tabKey(session.tab) === tabKey(tab) ? session.point.focus : selection.focus;
  const mode = !session ? "준비" : session.point ? "참조" : session.mode === "edit" ? "편집" : "입력";
  const fileName = info?.path?.split(/[\\/]/).pop() ?? "통합 문서1";
  const grouped = group.indices.length > 0;
  useEffect(() => {
    document.title = `${info?.dirty ? "● " : ""}${fileName}${grouped ? ` ${tr("[그룹]")}` : ""} - CellX`;
  }, [fileName, info?.dirty, grouped]);

  if (!isTauri()) {
    return (
      <div className="not-tauri">
        <h1>CellX</h1>
        <p>
          {tr("이 화면은 데스크톱 앱 안에서 실행됩니다.")} <code>pnpm tauri dev</code>{tr("로 실행하세요.")}
        </p>
      </div>
    );
  }

  const acList = ac && (
    <ul className="ac-list" onMouseDown={(e) => e.preventDefault()}>
      {ac.items.map((n, i) => (
        <li
          key={n}
          className={i === acIndex % ac.items.length ? "on" : ""}
          onDoubleClick={() => acceptCompletion(n)}
          onClick={() => setAcIndex(i)}
        >
          <span className="fx-ic">ƒx</span>
          {n}
        </li>
      ))}
    </ul>
  );

  const onBarCaret = (caret: number) => {
    const s = sessionRef.current;
    if (s && s.caret !== caret) setSession({ ...s, caret, point: s.point && s.point.end === caret ? s.point : null });
  };

  return (
    <div className="app">
      <div className="titlebar">
        <span className="logo">CX</span>
        <span className="doc-title">
          {info?.dirty ? "● " : ""}
          {fileName} - CellX
        </span>
        {busy && <span className="busy">{busy}…</span>}
        <ThemePicker locale={locale} />
        <label className="language-picker">
          <span>{t("language")}</span>
          <select value={locale} onChange={(event) => setLocale(event.target.value as Locale)} aria-label={t("language")}>
            <option value="ko-KR">{tr("한국어")}</option>
            <option value="en-US">English</option>
            <option value="ja-JP">日本語</option>
            <option value="zh-CN">简体中文</option>
            <option value="zh-TW">繁體中文</option>
          </select>
        </label>
      </div>
      {pqNotice > 0 && (
        <div className="report-banner" role="status">
          <span>{tr("이 통합 문서에 Power Query 쿼리가 있습니다")}: {pqNotice}</span>
          <button onClick={() => { setPqNotice(0); setDialog({ kind: "powerQuery" }); }}>{tr("Power Query 가져오기")}</button>
          <button onClick={() => setPqNotice(0)} aria-label={tr("닫기")}>×</button>
        </div>
      )}
      {failedReports.length > 0 && (
        <div className="report-banner" role="alert">
          <span>{tr("마지막 자동 보고서 실행이 실패했습니다")}: {failedReports.join(", ")}</span>
          <button onClick={() => setDialog({ kind: "reports" })}>{tr("자동 보고서")}</button>
          <button onClick={() => setFailedReports([])} aria-label={tr("닫기")}>×</button>
        </div>
      )}
      <div className="workspace">
      <div className="workspace-body" ref={workspaceBody}>
      <Ribbon
        actions={actions}
        style={onSheetTab ? (detail?.style ?? null) : null}
        canUndo={info?.can_undo ?? false}
        canRedo={info?.can_redo ?? false}
        showGrid={source instanceof SheetSource ? source.showGrid : true}
        sqlOpen={showSql}
        onDataSheet={tab.kind === "data"}
        functions={functions}
        functionTip={fnHelp.tipOn}
        showMemos={showMemos}
        hasMemo={onSheetTab && !!memoAt(selection.focus)}
        hasComment={onSheetTab && !!threadAt(selection.focus)}
        showComments={showComments}
        filterOn={!!filter}
        table={activeTable}
        protectedSheet={!!protection?.protected}
        pageSetup={pageSetupState}
        showPageBreaks={showPageBreaks}
        pagePreview={previewing}
        showFormulas={sheetIndex >= 0 && formulaSheets.has(sheetIndex)}
        protectedBook={!!info?.book_protected}
        date1904={!!info?.date1904}
        quickAnalysis={quickButton}
        iterate={!!info?.iterate}
        painting={!!painter}
        hasArrows={arrows.length > 0}
        focusGrid={focusGrid}
      />

      <div className="formula-bar">
        <input
          ref={nameBox}
          className="name-box"
          defaultValue={
            pictures.find((p) => p.id === selectedPicture)?.name ?? shapes.find((p) => p.id === selectedShape)?.name ?? selectionLabel(selection)
          }
          key={`${tabKey(tab)}:${selectionLabel(selection)}:${pictures.find((p) => p.id === selectedPicture)?.name ?? ""}:${shapes.find((p) => p.id === selectedShape)?.name ?? ""}`}
          onKeyDown={(e) => {
            if (e.key === "Escape") return focusGrid();
            if (e.key !== "Enter") return;
            const v = (e.target as HTMLInputElement).value.trim();
            // With a picture selected, the name box renames it, as in Excel.
            const shape = shapes.find((p) => p.id === selectedShape);
            if (shape) {
              if (v && v !== shape.name) void updateShape({ ...shape, name: v });
              focusGrid();
              return;
            }
            const pic = pictures.find((p) => p.id === selectedPicture);
            if (pic) {
              if (v && v !== pic.name) void updatePicture({ ...pic, name: v });
              focusGrid();
              return;
            }
            void (async () => {
              if (await goTo(v)) return;
              // A new name in the name box names the selection, as in Excel.
              const t = tabRef.current;
              if (ranges().length > 1) refuseMulti();
              else if (t.kind === "sheet" && /^[\p{L}_\\][\p{L}\p{N}_.]*$/u.test(v)) {
                const rg = range();
                const ref = `${quoteSheet(sheetName(t.index))}!$${colName(rg.c0)}$${rg.r0}${rg.r0 === rg.r1 && rg.c0 === rg.c1 ? "" : `:$${colName(rg.c1)}$${rg.r1}`}`;
                try {
                  await api.addName(v, null, `=${ref}`);
                  say(`이름 「${v}」을(를) 정의했습니다: ${ref}`);
                  await refreshInfo();
                } catch (err) {
                  fail(err);
                }
              } else say(`셀 주소나 이름이 올바르지 않습니다: ${v}`, true);
              focusGrid();
            })();
          }}
          onFocus={(e) => e.target.select()}
        />
        <div className="fb-buttons">
          <button title={tr("취소")} disabled={!session} onMouseDown={(e) => e.preventDefault()} onClick={cancelEdit}>
            ✕
          </button>
          <button title={tr("입력")} disabled={!session} onMouseDown={(e) => e.preventDefault()} onClick={() => void commit("none")}>
            ✓
          </button>
          <button title={tr("함수 삽입")} onMouseDown={(e) => e.preventDefault()} onClick={() => void fnHelp.openArgs()}>
            <i>fx</i>
          </button>
        </div>
        <div className="fb-input-wrap">
          <FormulaText
            ref={barInput}
            className="formula-input"
            value={formulaBarText}
            onFocus={() => {
              const s = sessionRef.current;
              if (!s) {
                const input = shownInput();
                const ns = newSession(input, "edit", "bar", input);
                if (ns) setSession(ns);
              } else if (s.origin === "cell") setSession({ ...s, origin: "bar", mode: "edit" });
            }}
            onChange={(text, caret, composing, inputType) => {
              const s = sessionRef.current;
              if (s) setSession(completeEntry({ ...s, text, caret, point: null }, s, composing, inputType));
            }}
            onCaret={onBarCaret}
            onKeyDown={(e) => {
              const s = sessionRef.current;
              if (s && !e.nativeEvent.isComposing) editKey(e, s);
            }}
          />
          {session?.origin === "bar" && acList}
        </div>
      </div>

      <main className="main">
        <div className="grid-host">
          {source && (
            <GridDiagnostics onRender={onGridRender}>
            <Grid
              key={tabKey(tab)}
              source={source}
              selection={selection}
              zoom={zoom}
              scrollTarget={scrollTarget}
              refBoxes={refBoxes}
              copyRange={
                painter && onSheetTab && painter.sheet === sheetName(tab.kind === "sheet" ? tab.index : -1)
                  ? painter.range
                  : copyMark && copyMark.tab === tabKey(tab)
                    ? copyMark.range
                    : null
              }
              painting={!!painter && onSheetTab}
              editorAt={editorPos}
              renderEditor={(rect, font) => {
                const width = editingHere ? editorWidth(session!.text, font, rect.w) : rect.w;
                const lines = editingHere ? session!.text.split("\n").length : 1;
                return (
                <div
                  className={`cell-editor-host ${editingHere ? "editing" : ""}`}
                  style={{ left: rect.x, top: rect.y, width, height: Math.max(rect.h, lines * rect.h * 0.82) }}
                >
                  <FormulaText
                    ref={cellInput}
                    className="cell-editor"
                    font={font}
                    visible={editingHere}
                    value={editingHere ? session!.text : ""}
                    onChange={(text, caret, composing, inputType) => {
                      const s = sessionRef.current;
                      if (s) setSession(completeEntry({ ...s, text, caret, point: null, origin: "cell" }, s, composing, inputType));
                      else if (text) {
                        // Typing (or IME composition) on a selected cell starts entry mode.
                        const ns = newSession(text, "enter", "cell", shownInput());
                        if (ns) setSession(completeEntry({ ...ns, caret }, null, composing, inputType));
                      }
                    }}
                    onCaret={(caret) => {
                      const s = sessionRef.current;
                      if (s && s.caret !== caret) setSession({ ...s, caret, point: s.point && s.point.end === caret ? s.point : null });
                    }}
                    onKeyDown={onCellKeyDown}
                    onCopy={(e) => {
                      if (!sessionRef.current) doCopy(false, e);
                    }}
                    onCut={(e) => {
                      if (sessionRef.current) return;
                      if (tabRef.current.kind === "sheet") doCopy(true, e);
                      else e.preventDefault();
                    }}
                    onPaste={(e) => {
                      if (sessionRef.current) return;
                      e.preventDefault();
                      const text = e.clipboardData.getData("text/plain");
                      // An image alone on the clipboard (a screenshot) becomes a picture, as in Excel.
                      const image = Array.from(e.clipboardData.files).find((f) => f.type.startsWith("image/"));
                      if (image && !text) void pastePicture(image);
                      else void doPaste(text, e.clipboardData.getData("text/html"));
                    }}
                  />
                  {session?.origin === "cell" && editingHere && acList}
                  {editingHere && session?.complete && session.complete.entry.length > session.text.length && session.complete.shown === session.complete.typed && session.text === session.complete.typed && (
                    <div className="entry-hint">{session.complete.entry}</div>
                  )}
                </div>
                );
              }}
              onCellDown={onCellDown}
              onCellDrag={onCellDrag}
              onCellUp={() => {
                fnHelp.pickUp();
                if (fnHelp.picking()) return;
                drag.current = null;
                const lc = linkClick.current;
                linkClick.current = null;
                if (painterRef.current) return void paintSelection();
                const f = selectionRef.current.focus;
                if (lc && Date.now() - lc.t < 500 && f.r === lc.r && f.c === lc.c && selectionRef.current.anchor.r === lc.r) void followLink(lc);
              }}
              filterButtons={
                filter && onSheetTab ? { row: filter.range.r0, c0: filter.range.c0, c1: filter.range.c1, active: filter.columns.map((c) => c.col) } : null
              }
              onFilterButton={(c, x, y) => void openFilterMenu(c, x, y)}
              listButton={listItems && !session ? selection.focus : null}
              outline={outline}
              onOutlineToggle={async (rows, index, level, collapse) => {
                const st = await onSheetOnly("윤곽", (s) => api.toggleGroup(s, rows, index, level, collapse));
                if (st) await afterChange(st);
              }}
              onOutlineLevel={async (rows, level) => {
                const st = await onSheetOnly("윤곽", (s) => api.showOutlineLevel(s, rows, level));
                if (st) await afterChange(st);
              }}
              pageBreaks={pageBreakLines}
              pagePreview={previewing ? pageLayout?.preview : null}
              onPageDrag={(drag) => {
                if (!pageLayout || !pageSetupState) return;
                const next = dragPageLine(pageSetupState, pageLayout.preview, drag, pageLayout.pages);
                if (next) void changePageSetup(next);
              }}
              onListButton={(x, y) => setListOpen({ x, y })}
              onDoubleClick={async (h) => {
                if (sessionRef.current || fnHelp.picking()) return;
                moveTo({ r: h.r, c: h.c });
                // In a pivot table a value shows its source rows and a group's label collapses it.
                const t = tabRef.current;
                const cell = t.kind === "sheet" ? await api.pivotCell(t.index, h.r, h.c).catch(() => null) : null;
                if (t.kind === "sheet" && cell?.kind === "value") return void drillPivot(t.index, h.r, h.c);
                if (cell?.kind === "label" && cell.expandable) return void collapsePivot(cell.pivot, toggled(cell.field!, cell.item!, cell.collapsed));
                const input = await currentInput();
                startEdit(input, "edit", "cell", input);
              }}
              onContextMenu={onContextMenu}
              onAutoFill={
                onSheetTab
                  ? async (src, target) => {
                      const st = await run("채우기", () => api.autoFill(sheetIndex, src, target));
                      if (st) {
                        setSelection({ anchor: { r: target.r0, c: target.c0 }, focus: { r: target.r1, c: target.c1 } });
                        await afterChange(st);
                      }
                    }
                  : undefined
              }
              onColumnResize={(c, w, done) => {
                const all = ranges();
                const cols = all.every((rg) => rg.r0 === 1 && rg.r1 >= rowCount()) && all.some((rg) => c >= rg.c0 && c <= rg.c1) ? all : [{ r0: 1, c0: c, r1: 1, c1: c }];
                for (const [a, b] of lineSpans(cols, false)) for (let x = a; x <= b; x++) source.cols.set(x, w);
                force((v) => v + 1);
                if (done && onSheetTab) void api.editLines(sheetIndex, false, cols, { size: Math.round(w) }).then(() => refreshInfo()).catch(fail);
              }}
              onRowResize={
                onSheetTab
                  ? (r, hpx, done) => {
                      const all = ranges();
                      const rows = all.every((rg) => rg.c0 === 1 && rg.c1 >= colCount()) && all.some((rg) => r >= rg.r0 && r <= rg.r1) ? all : [{ r0: r, c0: 1, r1: r, c1: 1 }];
                      for (const [a, b] of lineSpans(rows, true)) for (let x = a; x <= b; x++) source.rows.set(x, hpx);
                      force((v) => v + 1);
                      if (done) void api.editLines(sheetIndex, true, rows, { size: Math.round(hpx) }).then(() => refreshInfo()).catch(fail);
                    }
                  : undefined
              }
              onAutoFitColumn={(c) => {
                if (wholeCols() && ranges().some((rg) => c >= rg.c0 && c <= rg.c1)) actions.autofitColumns();
                else void autofit(c, c);
              }}
              onZoom={setZoom}
              onPageSize={(n) => (pageRows.current = n)}
              onHover={(h) => {
                const m = h && memoAt({ r: h.r, c: h.c }) ? { r: h.r, c: h.c } : null;
                setHoverMemo((cur) => (cur?.r === m?.r && cur?.c === m?.c ? cur : m));
                const c = h && threadAt({ r: h.r, c: h.c }) ? { r: h.r, c: h.c } : null;
                setHoverComment((cur) => (cur?.r === c?.r && cur?.c === c?.c ? cur : c));
              }}
              renderOverlay={(geo) => {
                const memoPositions: Pos[] = [];
                if (source instanceof SheetSource) {
                  if (showMemos) memoPositions.push(...source.memos().map((m) => ({ r: m.row, c: m.col })));
                  if (hoverMemo && !memoPositions.some((p) => p.r === hoverMemo.r && p.c === hoverMemo.c)) memoPositions.push(hoverMemo);
                }
                if (editMemo) {
                  const i = memoPositions.findIndex((p) => p.r === editMemo.r && p.c === editMemo.c);
                  if (i >= 0) memoPositions.splice(i, 1);
                }
                const box = (p: Pos) => {
                  const rc = geo.cellRect(p.r, p.c);
                  return { x: rc.x + rc.w + 6, y: Math.max(0, rc.y - 4) };
                };
                return (
                  <>
                    <SparklineLayer sparklines={sparklines} geo={geo} />
                    <PivotToggleLayer toggles={pivotToggles} geo={geo} onToggle={(t) => void collapsePivot(t.pivot, toggled(t.field, t.item, t.collapsed))} />
                    <SlicerLayer
                      slicers={slicers}
                      geo={geo}
                      selected={selectedSlicer}
                      onSelect={setSelectedSlicer}
                      onChange={async (s) => {
                        if ((await run("슬라이서", () => api.updateSlicer(s))) !== null) await afterChange();
                      }}
                      onPick={(id, v) => void pickSlicer(id, v)}
                      onPeriod={(id, p) => void pickPeriod(id, p)}
                      onContextMenu={(s, x, y) =>
                        setMenu({
                          x,
                          y,
                          items: [
                            { label: `"${s.caption}"에서 필터 해제`, onClick: () => void (s.timeline ? pickPeriod(s.id, null) : pickSlicer(s.id, null)) },
                            { label: s.timeline ? "시간 표시 막대 설정..." : "슬라이서 설정...", onClick: () => setDialog({ kind: "slicerSettings", slicer: s }) },
                            {
                              label: "개체 인쇄",
                              checked: !s.anchor.no_print,
                              onClick: async () => {
                                if ((await run("슬라이서 설정", () => api.updateSlicer(togglePrint(s)))) !== null) await afterChange();
                              },
                            },
                            { separator: true },
                            {
                              label: `"${s.caption}" 제거`,
                              onClick: async () => {
                                if ((await run("슬라이서 제거", () => api.deleteSlicer(s.id))) !== null) await afterChange();
                              },
                            },
                          ],
                        })
                      }
                    />
                    {source instanceof SheetSource && <TraceLayer arrows={arrows} sheet={source.sheet} geo={geo} />}
                    {source instanceof SheetSource && (
                      <ErrorLayer
                        sheet={source.sheet}
                        version={source.version}
                        geo={geo}
                        prefs={errorPrefs}
                        focus={selection.focus}
                        onMenu={(x, y, error) => setMenu({ x, y, items: errorMenu(error, range(), errorActions(source.sheet)) })}
                      />
                    )}
                    <ShapeLayer
                      shapes={shapes}
                      geo={geo}
                      selected={selectedShape}
                      editing={editingShape}
                      onSelect={(id) => {
                        if (sessionRef.current) void commit("none");
                        setSelectedChart(null);
                        setSelectedPicture(null);
                        setSelectedShape(id);
                        focusGrid();
                      }}
                      onEdit={(id) => {
                        setEditingShape(id);
                        if (id === null) focusGrid();
                      }}
                      onChange={(s) => void updateShape(s)}
                      onContextMenu={(s, x, y) =>
                        setMenu({
                          x,
                          y,
                          items: [
                            ...(s.kind === "line" || s.kind === "arrow" ? [] : [{ label: "텍스트 편집", onClick: () => setEditingShape(s.id) }]),
                            { label: "도형 서식...", onClick: () => setDialog({ kind: "shapeFormat", shape: s }) },
                            { label: "개체 인쇄", checked: !s.anchor.no_print, onClick: () => void updateShape(togglePrint(s)) },
                            { separator: true },
                            { label: "삭제", shortcut: "Delete", onClick: () => void deleteShape(s.id) },
                          ],
                        })
                      }
                    />
                    <PictureLayer
                      pictures={pictures}
                      geo={geo}
                      selected={selectedPicture}
                      onSelect={(id) => {
                        if (sessionRef.current) void commit("none");
                        setSelectedChart(null);
                        setSelectedShape(null);
    setSelectedSlicer(null);
                        setSelectedPicture(id);
                        focusGrid();
                      }}
                      onChange={(p) => void updatePicture(p)}
                      face={(p) => {
                        const data = linkedFaces.get(p.id);
                        return data ? <PictureFace data={data} width="100%" height="100%" /> : null;
                      }}
                      onOpen={(p) => void openPictureSource(p)}
                      onContextMenu={(p, x, y) =>
                        setMenu({
                          x,
                          y,
                          items: [
                            ...(p.link ? [{ label: "원본으로 이동", disabled: p.link === "#REF!", onClick: () => void openPictureSource(p) }] : []),
                            { label: "원래 크기로", onClick: () => void resetPictureSize(p) },
                            {
                              label: "가로세로 비율 맞추기",
                              onClick: () => void updatePicture({ ...p, anchor: { ...p.anchor, height: Math.round(p.anchor.width / (p.ratio || 1)) } }),
                            },
                            { label: "개체 인쇄", checked: !p.anchor.no_print, onClick: () => void updatePicture(togglePrint(p)) },
                            { separator: true },
                            { label: "삭제", shortcut: "Delete", onClick: () => void deletePicture(p.id) },
                          ],
                        })
                      }
                    />
                    <ChartLayer
                      charts={charts}
                      geo={geo}
                      version={chartVersion}
                      selected={selectedChart}
                      onSelect={(id) => {
                        if (sessionRef.current) void commit("none");
                        setSelectedPicture(null);
    setSelectedShape(null);
    setSelectedSlicer(null);
                        setSelectedChart(id);
                        focusGrid();
                      }}
                      onChange={(c) => void updateChart(c)}
                      onEdit={(c) => setDialog({ kind: "chart", chart: c })}
                      onFormat={(c, part) => setChartFormat({ id: c.id, part })}
                      onContextMenu={(c, x, y, part) =>
                        setMenu({
                          x,
                          y,
                          items: [
                            { label: "차트 편집...", onClick: () => setDialog({ kind: "chart", chart: c }) },
                            { label: "차트 서식...", onClick: () => setChartFormat({ id: c.id, part }) },
                            { separator: true },
                            ...kindsFor(CHART_KINDS, c).map((k) => ({ label: k.label, checked: c.kind === k.kind, onClick: () => void updateChart({ ...c, kind: k.kind }) })),
                            { separator: true },
                            { label: "범례", checked: c.legend, onClick: () => void updateChart({ ...c, legend: !c.legend }) },
                            { label: "데이터 레이블", checked: !!c.data_labels, onClick: () => void updateChart({ ...c, data_labels: !c.data_labels }) },
                            { label: "개체 인쇄", checked: !c.anchor.no_print, onClick: () => void updateChart(togglePrint(c)) },
                            { label: "삭제", shortcut: "Delete", onClick: () => void deleteChart(c.id) },
                          ],
                        })
                      }
                    />
                    {memoPositions.map((p) => {
                      const m = memoAt(p);
                      if (!m) return null;
                      const b = box(p);
                      return <MemoBox key={`m${p.r}:${p.c}`} x={b.x} y={b.y} text={m.text} author={m.author} editing={false} />;
                    })}
                    {(() => {
                      if (!(source instanceof SheetSource)) return null;
                      // The open comment stays while its cell is selected; hovering previews the others.
                      const open =
                        openComment?.sheet === source.sheet && openComment.r === selection.focus.r && openComment.c === selection.focus.c ? openComment : null;
                      const p = open ?? hoverComment;
                      const thread = p ? source.threadAt(p.r, p.c) : undefined;
                      if (!p || (!open && !thread)) return null;
                      const sheet = source.sheet;
                      return (
                        <CommentBox
                          key={`c${sheet}:${p.r}:${p.c}:${open ? 1 : 0}`}
                          {...box(p)}
                          thread={thread}
                          author={commentAuthor}
                          preview={!open}
                          onAuthor={(name) => setCommentAuthor(saveCommentAuthor(name))}
                          onAdd={(text) => commentEdit("댓글", () => api.addComment(sheet, p.r, p.c, commentAuthor, text))}
                          onEdit={(id, text) => commentEdit("댓글 편집", () => api.editComment(id, commentAuthor, text))}
                          onDelete={(id) => commentEdit("댓글 삭제", () => api.deleteComment(id, commentAuthor))}
                          onResolve={(id, resolved) => commentEdit(resolved ? "댓글 해결" : "댓글 다시 열기", () => api.resolveComment(id, resolved))}
                          onClose={() => {
                            setOpenComment(null);
                            focusGrid();
                          }}
                        />
                      );
                    })()}
                    {inputTip && !editMemo && !vAlert && (
                      <div
                        className="input-tip"
                        style={{
                          left: geo.cellRect(selection.focus.r, selection.focus.c).x + 12,
                          top: geo.cellRect(selection.focus.r, selection.focus.c).y + geo.cellRect(selection.focus.r, selection.focus.c).h + 4,
                        }}
                      >
                        {inputTip.title && <b>{inputTip.title}</b>}
                        <div>{inputTip.message}</div>
                      </div>
                    )}
                    {editMemo && (
                      <MemoBox
                        key={`edit${editMemo.r}:${editMemo.c}`}
                        x={box(editMemo).x}
                        y={box(editMemo).y}
                        text={memoAt(editMemo)?.text ?? ""}
                        author={memoAt(editMemo)?.author ?? ""}
                        editing
                        onSave={(text) => void saveMemo(editMemo, text)}
                        onCancel={() => {
                          setEditMemo(null);
                          focusGrid();
                        }}
                      />
                    )}
                    <QuickAnalysis
                      range={mainRange(selection)}
                      geo={geo}
                      tabs={quickTabs()}
                      button={quickButton}
                      selectionKey={selection}
                      inTable={!!activeTable}
                      shape={quickShape}
                      onFormat={quickFormat}
                      onChart={(k) => {
                        void insertChart(k);
                        focusGrid();
                      }}
                      onTotal={(fn, dir) => void quickTotal(fn, dir)}
                      onTable={() => void actions.formatAsTable("TableStyleMedium2")}
                      onPivot={() => void openPivotDialog()}
                      onSpark={insertSparklines}
                      onClose={focusGrid}
                    />
                  </>
                );
              }}
            />
            </GridDiagnostics>
          )}
          {findOpen && (
            <FindReplaceDialog
              initialTab={findTab}
              message={findMsg}
              onFind={(o) => void find(o)}
              onReplace={(o) => void replaceOne(o)}
              onReplaceAll={(o) => void replaceAll(o)}
              findAll={findAll}
              sheets={info?.sheets ?? []}
              onGoTo={goToMatch}
              onClose={() => {
                setFindOpen(false);
                setFindMsg(null);
                focusGrid();
              }}
            />
          )}
        </div>
        {showSql && (
          <SqlPanel
            onOpenDashboard={() => void showDashboard(dashboards[0]?.id ?? 0)}
            tables={info?.tables ?? []}
            onExecuted={async (table) => {
              await refreshInfo();
              sources.current.delete(tabKey({ kind: "data", name: table.name }));
              switchTab({ kind: "data", name: table.name });
              say(`${table.name}: ${formatCount(table.rows)}행`);
            }}
            onCreate={async (sql, name) => {
              const run = await runDataJob("쿼리 실행 중", () => api.sqlToTable(sql, name, true));
              if (!run) return;
              const table = run.table;
              await refreshInfo();
              sources.current.delete(tabKey({ kind: "data", name: table.name }));
              switchTab({ kind: "data", name: table.name });
              say(`${table.name}: ${formatCount(table.rows)}행`);
            }}
          />
        )}
      </main>

      {source instanceof DataSource && <DataBar source={source} onChange={() => force((x) => x + 1)} />}
      </div>
      {dashboardTab !== null && (
        <DashboardView
          selected={dashboardTab}
          onSelect={setDashboardTab}
          onChanged={() => void refreshInfo()}
          tables={info?.tables ?? []}
          sheetCount={info?.sheets.length ?? 0}
          refresh={info}
          onBeforePrint={() => setPrintJob(null)}
        />
      )}
      </div>

      <footer className="sheetbar">
        <div className="tabs">
          {info?.sheets.map((name, i) => {
            const meta = info.tabs?.[i];
            if (meta?.hidden) return null;
            const on = dashboardTab === null && tab.kind === "sheet" && tab.index === i;
            const visible = info.tabs?.filter((x) => !x.hidden).length ?? info.sheets.length;
            const anyHidden = info.tabs?.some((x) => x.hidden) ?? false;
            return (
            <button
              key={`s${i}`}
              className={`tab ${on ? "on" : ""} ${group.indices.includes(i) ? "grouped" : ""} ${dragOver === i ? "dragover" : ""}`}
              aria-selected={on || group.indices.includes(i)}
              style={meta?.color ? (on ? { boxShadow: `inset 0 -3px 0 ${meta.color}` } : { background: meta.color, color: "#fff" }) : undefined}
              draggable
              onDragStart={(e) => {
                dragTab.current = i;
                e.dataTransfer.effectAllowed = "copyMove";
              }}
              onDragOver={(e) => {
                if (dragTab.current === null) return;
                e.preventDefault();
                setDragOver(i);
              }}
              onDragLeave={() => setDragOver((d) => (d === i ? null : d))}
              onDrop={(e) => {
                e.preventDefault();
                const from = dragTab.current;
                dragTab.current = null;
                setDragOver(null);
                if (from === null) return;
                // Ctrl+drag copies the sheet, as in Excel.
                if (e.ctrlKey) copySheet(from, i);
                else if (from !== i) moveSheet(from, i);
              }}
              onDragEnd={() => {
                dragTab.current = null;
                setDragOver(null);
              }}
              onMouseDown={(e) => e.preventDefault()}
              onClick={(e) => void clickSheetTab(i, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey })}
              onDoubleClick={() => renameSheet(i)}
              onContextMenu={(e) => {
                e.preventDefault();
                // A tab outside the group is selected alone first, as in Excel.
                if (group.indices.length && !group.indices.includes(i)) switchTab({ kind: "sheet", index: i });
                const at = { x: e.clientX, y: e.clientY - 280 };
                setMenu({
                  x: at.x,
                  y: at.y,
                  items: [
                    { label: "삽입", onClick: insertSheet },
                    { label: "삭제", disabled: visible <= 1, onClick: () => deleteSheet(i) },
                    { label: "이름 바꾸기", onClick: () => renameSheet(i) },
                    { label: "이동/복사...", onClick: () => setSheetDialog({ kind: "move", sheet: i }) },
                    { separator: true },
                    { label: "탭 색...", onClick: () => setTabColorAt({ sheet: i, x: at.x, y: at.y }) },
                    { separator: true },
                    { label: "숨기기", disabled: visible <= 1, onClick: () => hideSheet(i) },
                    { label: "숨기기 취소...", disabled: !anyHidden, onClick: () => setSheetDialog({ kind: "unhide" }) },
                    { separator: true },
                    { label: "모든 시트 선택", disabled: visible <= 1, onClick: () => void selectAllSheets(i) },
                    { label: "시트 그룹 해제", disabled: !group.indices.includes(i), onClick: () => group.apply([]) },
                  ],
                });
              }}
            >
              {info?.protected?.[i] && <span className="lock">🔒</span>}
              {name}
            </button>
            );
          })}
          <button className="tab add" onMouseDown={(e) => e.preventDefault()} onClick={insertSheet} title={tr("새 시트 (Shift+F11)")}>
            ＋
          </button>
          {info?.tables.map((t) => (
            <button
              key={`d${t.name}`}
              className={`tab data ${dashboardTab === null && tab.kind === "data" && tab.name === t.name ? "on" : ""}`}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => {
                const s = sessionRef.current;
                switchTab({ kind: "data", name: t.name }, !!s && pointable(s));
              }}
              title={`${t.name}: ${formatCount(t.rows)}${tr("행")} · ${tr("수식에서")} ${t.name}[${tr("열")}]`}
            >
              <span className="db">DB</span>
              {t.name}
            </button>
          ))}
          {dashboards.map((d, i) => (
            <button
              key={`b${d.id}`}
              className={`tab dash ${dashboardTab === d.id ? "on" : ""}`}
              onMouseDown={(e) => e.preventDefault()}
              draggable
              onDragStart={(e) => {
                dragDashboard.current = d.id;
                e.dataTransfer.effectAllowed = "move";
                e.dataTransfer.setData("text/plain", d.name);
              }}
              onDragOver={(e) => { if (dragDashboard.current !== null) e.preventDefault(); }}
              onDrop={(e) => {
                const id = dragDashboard.current;
                dragDashboard.current = null;
                if (id === null || id === d.id) return;
                e.preventDefault();
                void moveDashboard(id, i);
              }}
              onDragEnd={() => { dragDashboard.current = null; }}
              onClick={() => void showDashboard(d.id)}
              onDoubleClick={() => void renameDashboard(d)}
              onContextMenu={(e) => {
                e.preventDefault();
                setMenu({
                  x: e.clientX,
                  y: e.clientY - 130,
                  items: [
                    { label: "이름 바꾸기", onClick: () => void renameDashboard(d) },
                    { label: "삭제", onClick: () => void deleteDashboard(d) },
                    { separator: true },
                    { label: "왼쪽으로 이동", disabled: i === 0, onClick: () => void moveDashboard(d.id, i - 1) },
                    { label: "오른쪽으로 이동", disabled: i === dashboards.length - 1, onClick: () => void moveDashboard(d.id, i + 1) },
                  ],
                });
              }}
            >
              <span className="db">▦</span>
              {d.name}
            </button>
          ))}
        </div>
      </footer>

      <footer className="statusbar">
        <span className="mode">{tr(mode)}</span>
        {grouped && (
          <span className="sheet-group" role="status">
            <b>{tr("[그룹]")}</b> {tr("선택한 시트")} {group.indices.length} · {tr("편집이 모든 선택한 시트에 적용됩니다")}
            <button onClick={() => group.apply([])}>{tr("시트 그룹 해제")}</button>
          </span>
        )}
        {message && (
          <span className={message.error ? "msg err" : "msg"} onClick={() => setMessage(null)} title={message.text}>
            {message.text}
          </span>
        )}
        {onSheetTab && detail?.bridge_error && <span className="msg err">{detail.bridge_error}</span>}
        {columnOffer && tab.kind === "sheet" && tab.index === columnOffer.sheet && (
          <span className="offer">
            <button
              onClick={async () => {
                const o = columnOffer;
                const st = await run("계산 중", () => api.overwriteCalculatedColumn(o.sheet, o.r, o.c));
                if (st) await afterChange(st);
              }}
            >
              {tr("이 열의 모든 셀을 이 수식으로 덮어쓰기")}
            </button>
            <button className="close" title={tr("닫기")} onClick={() => setColumnOffer(null)}>×</button>
          </span>
        )}
        <span className="spacer" />
        {source instanceof DataSource && (
          <span>{formatCount(source.total)}{tr("행")} · {tr("조회")} {source.lastQueryMs.toFixed(0)} ms</span>
        )}
        {import.meta.env.DEV && source instanceof DataSource && (() => {
          const cache = source.getDiagnosticsSnapshot();
          const heapBytes = (performance as Performance & { memory?: { usedJSHeapSize: number } }).memory?.usedJSHeapSize;
          return <span className="grid-diagnostics" title={tr("개발 전용 진단 정보입니다. JS 힙은 WebView가 제공할 때만 표시됩니다.")}>
            {tr("캐시")} {cache.cachedPages}/{cache.maxCachedPages}p · {(cache.cachedBytes / 1024 / 1024).toFixed(1)}/{(cache.maxCachedBytes / 1024 / 1024).toFixed(0)} MB · {formatCount(cache.cachedRows)}{tr("행")} · {tr("진행 중")} {cache.inflightPages}p{heapBytes ? <> · {tr("JS 힙")} {(heapBytes / 1024 / 1024).toFixed(1)} MB</> : null} · {tr("그리드 렌더")} {gridPerf.current.renderMs.toFixed(1)} ms · {gridPerf.current.commits}{tr("회")}
          </span>;
        })()}
        {stats && onSheetTab && stats.bridge_calls > 0 && <span title={tr("데이터 엔진 계산 시간")}>{tr("데이터 엔진")} {stats.bridge_ms.toFixed(0)} ms</span>}
        {stats?.not_converged && (
          <span className="warn" title={tr("데이터 시트 결과와 셀이 서로를 참조해 계산이 끝나지 않았습니다. 일부 값이 최신이 아닐 수 있습니다. 순환 참조를 확인하세요.")}>
            ⚠ {tr("계산이 수렴하지 않음")}
          </span>
        )}
        {filter && filter.columns.length > 0 && source instanceof SheetSource && (
          <span>
            {tr("표시")} {formatCount(
              Array.from({ length: filter.range.r1 - filter.range.r0 }, (_, i) => filter.range.r0 + 1 + i).filter((r) => source.rows.size(r) > 0).length,
            )} / {tr("전체")} {formatCount(filter.range.r1 - filter.range.r0)}
          </span>
        )}
        {selStats && selStats.count > 1 && (
          <>
            {selStats.average !== null && <span>{tr("평균:")} {formatNumber(selStats.average)}</span>}
            <span>{tr("개수:")} {formatCount(selStats.count)}</span>
            {selStats.numeric_count > 0 && <span>{tr("합계:")} {formatNumber(selStats.sum)}</span>}
          </>
        )}
        {tab.kind === "sheet" && <PageViewButtons preview={previewing} onChange={showPreview} />}
        <span className="zoom">
          <button onClick={() => setZoom((z) => Math.max(0.1, Math.round((z - 0.1) * 10) / 10))}>−</button>
          <input type="range" min={10} max={400} value={Math.round(zoom * 100)} onChange={(e) => setZoom(Number(e.target.value) / 100)} />
          <button onClick={() => setZoom((z) => Math.min(4, Math.round((z + 0.1) * 10) / 10))}>＋</button>
          <span className="zoom-pct" onClick={() => setZoom(1)}>
            {Math.round(zoom * 100)}%
          </span>
        </span>
      </footer>

      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => setMenu(null)} />}
      <DataJobProgress active={dataJob || gridBusy} />
      {fnHelp.tip(session, !!ac, editingHere)}
      {fnHelp.dialogs}
      {dialog?.kind === "importData" && (
        <ImportDataDialog
          path={dialog.path}
          suggested={dialog.suggested}
          csv={dialog.csv}
          spreadsheet={dialog.spreadsheet}
          combineInto={dialog.combineInto}
          preview={(encoding) => api.previewDataFile(dialog.path, locale, encoding)}
          sheets={() => api.spreadsheetSheets(dialog.path)}
          onDone={(v) => {
            dialog.resolve(v);
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "exportEncoding" && (
        <ExportEncodingDialog
          onDone={(v) => {
            dialog.resolve(v);
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "prompt" && (
        <PromptDialog
          title={dialog.title}
          label={dialog.label}
          value={dialog.value}
          onDone={(v) => {
            dialog.resolve(v);
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {filterMenu && filter && (
        <FilterMenu
          key={filterMenu.col}
          x={filterMenu.x}
          y={filterMenu.y}
          col={filterMenu.col}
          values={filterMenu.values}
          numeric={filterMenu.numeric}
          loadColors={() => onSheetOnly("필터", (s) => api.filterColors(s, filterMenu.col)).then((c) => c ?? null)}
          current={filter.columns.find((c) => c.col === filterMenu.col) ?? null}
          onClose={() => {
            setFilterMenu(null);
            focusGrid();
          }}
          sortList={filter.sort?.keys.find((k) => k.col === filterMenu.col)?.list}
          onSort={async (descending, color, list) => {
            setFilterMenu(null);
            const st = await onSheetOnly("정렬", (s) => api.sortRange(s, filter.range, [{ col: filterMenu.col, descending, color, list }], true));
            if (st) await afterChange(st);
            focusGrid();
          }}
          onApply={async (f) => {
            const col = filterMenu.col;
            setFilterMenu(null);
            const st = await onSheetOnly("필터", (s) => api.setFilterColumn(s, f ?? { col, values: null, conditions: [], and: true }));
            if (st) await afterChange(st);
            focusGrid();
          }}
        />
      )}
      {pickList && (
        <ListDropdown
          x={pickList.x}
          y={pickList.y}
          items={pickList.items}
          current={detail?.text ?? ""}
          onClose={() => {
            setPickList(null);
            focusGrid();
          }}
          onPick={async (v) => {
            setPickList(null);
            setSession(null);
            focusGrid();
            const f = selectionRef.current.focus;
            // An apostrophe keeps a text such as "1-2" or "=a" a text.
            const st = await onSheetOnly("입력", (s) => api.setCell(s, f.r, f.c, /^[=+\-'\d]/.test(v) ? `'${v}` : v));
            if (st) await afterChange(st);
          }}
        />
      )}
      {typingOpen && (
        <AutoCorrectDialog
          options={typing}
          onChange={(o) => {
            setTyping(o);
            saveTyping(o);
          }}
          onClose={() => setTypingOpen(false)}
        />
      )}
      {listOpen && listItems && (
        <ListDropdown
          x={listOpen.x}
          y={listOpen.y}
          items={listItems}
          current={detail?.text ?? ""}
          onClose={() => {
            setListOpen(null);
            focusGrid();
          }}
          onPick={async (v) => {
            setListOpen(null);
            const f = selectionRef.current.focus;
            const st = await onSheetOnly("입력", (s) => api.setCell(s, f.r, f.c, v));
            if (st) await afterChange(st);
            focusGrid();
          }}
        />
      )}
      {argAlert && (
        <FormulaProblemAlert
          problem={argAlert.problem}
          onDone={() => {
            const s = argAlert.session;
            setArgAlert(null);
            // Back to editing the same text, caret at the end.
            if (tabKey(tabRef.current) !== tabKey(s.tab)) switchTab(s.tab, true);
            setSession({ ...s, point: null });
            requestAnimationFrame(() => {
              const el = s.origin === "bar" ? barInput.current : cellInput.current;
              if (el) {
                el.focus({ preventScroll: true });
                el.setSelectionRange(s.text.length, s.text.length);
              }
            });
          }}
        />
      )}
      {vAlert && (
        <ValidationAlert
          failure={vAlert.failure}
          onDone={async (choice) => {
            const s = vAlert.session;
            setVAlert(null);
            if (tabKey(tabRef.current) !== tabKey(s.tab)) switchTab(s.tab, true);
            if (choice === "accept") {
              await writeSession(s, false);
              return;
            }
            setSelection({ anchor: s.pos, focus: s.pos });
            if (choice === "retry") {
              // Back into the cell with the rejected entry selected, as in Excel.
              setSession({ ...s, mode: "edit", point: null });
              requestAnimationFrame(() => {
                const el = cellInput.current;
                el?.focus({ preventScroll: true });
                el?.setSelectionRange(0, s.text.length);
              });
            } else focusGrid();
          }}
        />
      )}
      {dialog?.kind === "sort" && (
        <SortDialog
          columns={columnChoices(dialog.range)}
          initialHeader={dialog.header}
          initialCol={selection.focus.c}
          loadColors={(col, hasHeader) => onSheetOnly("정렬", (s) => api.rangeColors(s, dialog.range, col, hasHeader)).then((c) => c ?? null)}
          onDone={async (r) => {
            const rg = dialog.range;
            setDialog(null);
            focusGrid();
            if (!r) return;
            const st = await onSheetOnly("정렬", (s) => api.sortRange(s, rg, r.keys, r.hasHeader));
            if (st) await afterChange(st);
          }}
        />
      )}
      {dialog?.kind === "textToColumns" && (
        <TextToColumnsDialog
          samples={dialog.samples}
          dest={addr({ r: dialog.range.r0, c: dialog.range.c0 })}
          onDone={async (o) => {
            const rg = dialog.range;
            setDialog(null);
            focusGrid();
            if (!o) return;
            const d = parseAddr(o.destText.replace(/\$/g, "").split("!").pop() ?? "") ?? { r: rg.r0, c: rg.c0 };
            const { destText: _ignored, ...opts } = o;
            const st = await onSheetOnly("텍스트 나누기", (s) => api.textToColumns(s, rg, { ...opts, dest_row: d.r, dest_col: d.c }));
            if (st) await afterChange(st);
          }}
        />
      )}
      {dialog?.kind === "duplicates" && (
        <DuplicatesDialog
          columns={columnChoices(dialog.range)}
          initialHeader={dialog.header}
          onDone={async (r) => {
            const rg = dialog.range;
            setDialog(null);
            focusGrid();
            if (!r) return;
            const res = await onSheetOnly("중복 제거", (s) => api.removeDuplicates(s, rg, r.cols, r.hasHeader));
            if (!res) return;
            await afterChange();
            say(
              res.removed
                ? `중복된 값 ${formatCount(res.removed)}개를 찾아 제거했습니다. 고유한 값 ${formatCount(res.remaining)}개가 남아 있습니다.`
                : "중복된 값이 없습니다.",
            );
          }}
        />
      )}
      {dialog?.kind === "validation" && (
        <ValidationDialog
          initial={dialog.current}
          onDone={async (v) => {
            setDialog(null);
            focusGrid();
            if (!v) return;
            const rule = v === "clear" || v.kind === "Any" ? null : v;
            const st = await onSheetOnly("유효성 검사", (s) => api.setValidation(s, ranges(), rule));
            if (st) await afterChange(st);
          }}
        />
      )}
      {dialog?.kind === "powerQuery" && (
        <PowerQueryDialog
          onApplied={(sheet) => {
            void refreshInfo().then(invalidateSheets);
            if (sheet) switchTab({ kind: "data", name: sheet });
          }}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "reports" && (
        <ReportsDialog tables={info?.tables ?? []} sheets={info?.sheets ?? []} onChanged={() => void refreshInfo()} onClose={() => setDialog(null)} />
      )}
      {dialog?.kind === "relationships" && (
        <RelationsDialog tables={info?.tables ?? []} onChanged={() => { void refreshInfo(); void invalidateSheets(); }}onClose={() => setDialog(null)} />
      )}
      {dialog?.kind === "measures" && (
        <MeasuresDialog tables={info?.tables ?? []} onChanged={() => void refreshInfo()} onClose={() => setDialog(null)} />
      )}
      {dialog?.kind === "names" && (
        <NameManagerDialog
          names={dialog.list}
          sheets={info?.sheets ?? []}
          startNew={dialog.startNew}
          suggestion={(() => {
            const rg = range();
            const t = tabRef.current;
            const sn = t.kind === "sheet" ? quoteSheet(sheetName(t.index)) : "Sheet1";
            return `=${sn}!$${colName(rg.c0)}$${rg.r0}${rg.r0 === rg.r1 && rg.c0 === rg.c1 ? "" : `:$${colName(rg.c1)}$${rg.r1}`}`;
          })()}
          onAdd={async (name, scope, formula) => {
            try {
              await api.addName(name, scope, formula);
              setDialog({ kind: "names", list: await api.names(), startNew: false });
              await afterChange();
              return true;
            } catch (e) {
              fail(e);
              return false;
            }
          }}
          onUpdate={async (old, name, scope, formula) => {
            try {
              await api.updateName(old.name, old.scope, name, scope, formula);
              setDialog({ kind: "names", list: await api.names(), startNew: false });
              await afterChange();
              return true;
            } catch (e) {
              fail(e);
              return false;
            }
          }}
          onDelete={async (n) => {
            await api.deleteName(n.name, n.scope).catch(fail);
            setDialog({ kind: "names", list: await api.names(), startNew: false });
            await afterChange();
          }}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "hyperlink" && (
        <HyperlinkDialog
          text={dialog.text}
          current={dialog.current}
          sheets={info?.sheets ?? []}
          onDone={async (r) => {
            setDialog(null);
            focusGrid();
            if (!r) return;
            const f = selectionRef.current.focus;
            const st =
              r === "remove"
                ? await onSheetOnly("링크 제거", (s) => api.deleteLink(s, f.r, f.c))
                : await onSheetOnly("링크", (s) => api.setLink(s, f.r, f.c, r.target, r.internal, r.text || null));
            if (st) await afterChange(st);
          }}
        />
      )}
      {passwordPrompt && <OpenPasswordDialog key={String(passwordPrompt.wrong)} name={passwordPrompt.name} wrong={passwordPrompt.wrong} onDone={passwordPrompt.resolve} />}
      {dialog?.kind === "filePassword" && (
        <FilePasswordDialog
          encrypted={!!info?.encrypted}
          onDone={async (password) => {
            setDialog(null);
            focusGrid();
            if (password === undefined) return;
            const next = await run("암호 설정", () => api.setFilePassword(password));
            if (next) setInfo(next);
          }}
        />
      )}
      {dialog?.kind === "bookProtect" && (
        <BookProtectDialog
          onDone={async (pw) => {
            setDialog(null);
            focusGrid();
            if (pw === undefined) return;
            if ((await run("통합 문서 보호", () => api.protectBook(pw))) !== null) await refreshInfo();
          }}
        />
      )}
      {dialog?.kind === "bookUnprotect" && (
        <PasswordDialog
          title={tr("통합 문서 보호 해제")}
          onDone={async (pw) => {
            setDialog(null);
            focusGrid();
            if (pw === null) return;
            if ((await run("통합 문서 보호 해제", () => api.unprotectBook(pw))) !== null) await refreshInfo();
          }}
        />
      )}
      {dialog?.kind === "customLists" && (
        <CustomListsDialog
          source={onSheetTab ? { sheet: sheetIndex, range: range(), label: rangeLabel({ r: range().r0, c: range().c0 }, { r: range().r1, c: range().c1 }) } : null}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "iteration" && (
        <IterationDialog
          on={!!info?.iterate}
          count={info?.iterate_count ?? 100}
          delta={info?.iterate_delta ?? 0.001}
          onOk={async (on, count, delta) => {
            setDialog(null);
            focusGrid();
            const st = await run("반복 계산 변경", () => api.setIteration(on, count, delta));
            if (st) await afterChange(st);
          }}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "recentFiles" && (
        <RecentFilesDialog
          recent={recent}
          onChange={(next) => changeRecent(() => next)}
          onOpen={(path) => {
            setDialog(null);
            void openRecent(path);
          }}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "inspect" && (
        <DocumentInspector
          onSaveCopy={async () => {
            const before = (await api.bookInfo()).path;
            await saveAs();
            return (await api.bookInfo()).path !== before;
          }}
          onRemoved={(i, category) => {
            // Sheets or data sheets went away: the open tab may be one of them.
            if (category === "hidden_sheets" || category === "data_sheets") resetBook(i);
            else setInfo(i);
            void afterChange();
          }}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog?.kind === "compare" && <CompareDialog bookPath={info?.path ?? null} onClose={() => setDialog(null)} />}
      {spellOpen && !group.indices.length && tabRef.current.kind === "sheet" && (
        <SpellDialog
          sheet={tabRef.current.index}
          row={selectionRef.current.focus.r}
          col={selectionRef.current.focus.c}
          ranges={ranges().length > 1 || range().r0 !== range().r1 || range().c0 !== range().c1 ? ranges() : null}
          onGoTo={(r, c) => setSelection({ anchor: { r, c }, focus: { r, c } })}
          onChanged={afterChange}
          onClose={() => {
            setSpellOpen(false);
            focusGrid();
          }}
        />
      )}
      {charts.filter((c) => c.id === chartFormat?.id).map((c) => (
        <ChartFormatPanel
          key={c.id}
          chart={c}
          part={chartFormat!.part}
          version={chartVersion}
          onPart={(part) => setChartFormat({ id: c.id, part })}
          onChange={(next) => void updateChart(next)}
          onEdit={(chart) => setDialog({ kind: "chart", chart })}
          onClose={() => {
            setChartFormat(null);
            focusGrid();
          }}
        />
      ))}
      {showComments && (
        <CommentsPanel version={watchVersion} sheets={info?.sheets ?? []} onGoTo={goToComment} onClose={() => setShowComments(false)} />
      )}
      {auditOpen && <AuditPanel onGoTo={(ref) => void goTo(ref)} onClose={() => setAuditOpen(false)} />}
      {watchOpen && (
        <WatchPanel
          version={watchVersion}
          onAdd={async () => {
            const t = tabRef.current;
            if (t.kind !== "sheet") {
              say("조사식은 일반 시트의 셀에만 추가할 수 있습니다", true);
              return false;
            }
            const added = await run("조사식 추가", () => api.addWatches(t.index, range()));
            if (!added) return false;
            void refreshInfo();
            return true;
          }}
          onChanged={() => void refreshInfo()}
          onGoTo={(ref) => void goTo(ref)}
          onClose={() => setWatchOpen(false)}
        />
      )}
      {dialog?.kind === "forecast" && (
        <ForecastDialog
          sheet={dialog.sheet}
          range={dialog.range}
          onCreate={async (o) => {
            try {
              const s = await api.forecastSheet(dialog.sheet, o);
              setDialog(null);
              await refreshInfo();
              await afterChange();
              switchTab({ kind: "sheet", index: s });
              return null;
            } catch (e) {
              return String(e);
            }
          }}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "customViews" && (
        <CustomViewsDialog
          active={sheetIndex >= 0 ? sheetIndex : 0}
          zoom={zoom}
          onChanged={() => void refreshInfo()}
          onShown={async (s, scale) => {
            if (scale) setZoom(scale / 100);
            setDialog(null);
            await afterChange();
            switchTab({ kind: "sheet", index: s });
            focusGrid();
          }}
          onError={(e) => say(String(e), true)}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "series" && (
        <SeriesDialog
          defaults={dialog.defaults}
          onDone={async (o) => {
            const rg = dialog.range;
            setDialog(null);
            focusGrid();
            const r = o && (await onSheetOnly("채우기", (s) => api.fillSeries(s, rg, o)));
            if (!r) return;
            await afterChange(r.stats);
            say(`${tr("채운 셀:")} ${formatCount(r.filled)}`);
          }}
        />
      )}
      {dialog?.kind === "analysis" && (
        <AnalysisDialog
          selection={dialog.range}
          header={dialog.header}
          onRun={async (o) => {
            try {
              let r = await api.analyze(dialog.sheet, o);
              if (!r.written) {
                if (!window.confirm(`${tr("출력 범위에 있는 데이터를 덮어씁니다. 계속할까요?")} (${formatCount(r.overwritten)})`)) return null;
                r = await api.analyze(dialog.sheet, { ...o, overwrite: true });
              }
              setDialog(null);
              await refreshInfo();
              await afterChange(r.stats ?? undefined);
              if (r.sheet !== dialog.sheet) switchTab({ kind: "sheet", index: r.sheet });
              focusGrid();
              return null;
            } catch (e) {
              return String(e);
            }
          }}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "consolidate" && (
        <ConsolidateDialog
          dest={`${dialog.sheet}!${addr(dialog.dest)}`}
          onDone={async (o) => {
            const at = dialog.dest;
            setDialog(null);
            focusGrid();
            const r = o && (await onSheetOnly("통합", (s) => api.consolidate(s, at.r, at.c, o)));
            if (!r) return;
            await afterChange(r.stats);
            say(consolidateMessage(r));
          }}
        />
      )}
      {dialog?.kind === "dataTable" && (
        <DataTableDialog
          onDone={async (r) => {
            const rg = dialog.range;
            setDialog(null);
            focusGrid();
            const t = tabRef.current;
            if (!r || t.kind !== "sheet") return;
            const st = await run("데이터 표", () => api.addDataTable(t.index, rg, r.row.trim() || null, r.col.trim() || null));
            if (st) await afterChange(st);
          }}
        />
      )}
      {dialog?.kind === "scenarios" && tab.kind === "sheet" && (
        <ScenarioDialog
          sheet={tab.index}
          selection={dialog.selection}
          onShown={() => void afterChange()}
          onSummary={async (s) => {
            setDialog(null);
            await refreshInfo();
            await afterChange();
            switchTab({ kind: "sheet", index: s });
          }}
          onError={(e) => say(String(e), true)}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "sparkCreate" && (
        <SparklineCreateDialog
          kind={dialog.spark}
          data={dialog.data}
          location={dialog.location}
          onDone={(r) => {
            const k = dialog.spark;
            setDialog(null);
            focusGrid();
            if (r) void createSparklines(k, r.data, r.location);
          }}
        />
      )}
      {dialog?.kind === "sparkStyle" && (
        <SparklineStyleDialog
          group={dialog.group}
          onDone={async (g) => {
            setDialog(null);
            focusGrid();
            if (g && (await run("스파크라인 디자인", () => api.updateSparklineGroup(g))) !== null) await afterChange();
          }}
        />
      )}
      {dialog?.kind === "slicerInsert" && (
        <SlicerInsertDialog
          title={dialog.timeline ? tr("시간 표시 막대 삽입") : undefined}
          table={dialog.table}
          columns={dialog.columns}
          onDone={async (cols) => {
            const { table, pivot, timeline } = dialog;
            setDialog(null);
            focusGrid();
            const t = tabRef.current;
            if (!cols || t.kind !== "sheet") return;
            for (const c of cols)
              await run("슬라이서 삽입", () =>
                pivot === undefined ? api.addSlicer(table, c, t.index) : timeline ? api.addTimeline(pivot, c, t.index) : api.addPivotSlicer(pivot, c, t.index),
              );
            await afterChange();
          }}
        />
      )}
      {dialog?.kind === "slicerSettings" && (
        <SlicerSettingsDialog
          slicer={dialog.slicer}
          onDone={async (s) => {
            setDialog(null);
            focusGrid();
            if (s && (await run("슬라이서 설정", () => api.updateSlicer(s))) !== null) await afterChange();
          }}
        />
      )}
      {dialog?.kind === "shapeFormat" && (
        <ShapeFormatDialog
          shape={dialog.shape}
          onDone={(s) => {
            setDialog(null);
            focusGrid();
            if (s) void updateShape(s);
          }}
        />
      )}
      {dialog?.kind === "evaluate" && (
        <EvaluateDialog
          sheet={dialog.sheet}
          sheetName={sheetName}
          row={dialog.row}
          col={dialog.col}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "errorCheck" && (
        <ErrorCheckDialog
          sheet={dialog.sheet}
          rules={errorPrefs.rules}
          actions={errorActions(dialog.sheet)}
          onSelect={(r, c) => moveTo({ r, c })}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "errorOptions" && (
        <ErrorOptionsDialog
          prefs={errorPrefs}
          onChange={(p) => {
            saveErrorPrefs(p);
            setErrorPrefs(p);
          }}
          onReset={async () => {
            const t = tabRef.current;
            if (t.kind === "sheet" && (await run("무시한 오류 다시 설정", () => api.resetIgnoredErrors(t.index))) !== undefined) await afterChange();
          }}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "formulaGraph" && (
        <FormulaGraphDialog
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
          onSelectCell={(sheet, row, col) => {
            const target = { kind: "sheet" as const, index: sheet };
            if (tabRef.current.kind !== "sheet" || tabRef.current.index !== sheet) switchTab(target);
            const cell = { r: row, c: col };
            setSelection({ anchor: cell, focus: cell });
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "goTo" && (
        <GoToDialog
          names={dialog.names}
          onGo={goTo}
          onSpecial={onSheetTab ? () => setDialog({ kind: "goToSpecial" }) : undefined}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "goToSpecial" && (
        <GoToSpecialDialog
          onDone={(kind) => {
            setDialog(null);
            focusGrid();
            if (kind) void goToSpecial(kind);
          }}
        />
      )}
      {dialog?.kind === "solver" && tab.kind === "sheet" && (
        <SolverDialog
          sheet={tab.index}
          cell={addr(selection.focus)}
          runJob={runDataJob}
          onKept={(st) => {
            setDialog(null);
            focusGrid();
            void afterChange(st);
          }}
          onError={fail}
          onClose={() => {
            setDialog(null);
            focusGrid();
            void refreshInfo();
          }}
        />
      )}
      {dialog?.kind === "goalSeek" && (
        <GoalSeekDialog
          setCell={addr(selection.focus)}
          onDone={async (r) => {
            setDialog(null);
            focusGrid();
            if (!r) return;
            const a = parseAddr(r.setCell.replace(/\$/g, ""));
            const b = parseAddr(r.changing.replace(/\$/g, ""));
            if (!a || !b) return say("셀 주소가 올바르지 않습니다", true);
            const res = await onSheetOnly("목표값 찾기", (s) => api.goalSeek(s, [a.r, a.c], r.target, [b.r, b.c]));
            if (!res) return;
            await afterChange();
            say(
              res.found
                ? `셀 ${r.setCell.toUpperCase()}에 대한 목표값 찾기: 답을 찾았습니다. 목표값 ${r.target}, 현재값 ${formatNumber(res.result)} (${r.changing.toUpperCase()} = ${formatNumber(res.value)})`
                : `셀 ${r.setCell.toUpperCase()}의 목표값을 찾지 못했습니다. 가장 가까운 값: ${formatNumber(res.result)}`,
              !res.found,
            );
          }}
        />
      )}
      {printState && (
        <PrintPreviewDialog
          job={printState.job}
          setup={printState.setup}
          groupCount={group.indices.length}
          selectionOnly={printState.selection}
          hasSelection={(() => {
            const rg = range();
            return ranges().length === 1 && !isOneCell(rg);
          })()}
          onScope={async (sel) => {
            const job = await buildPrintJob(sel);
            if (job) setPrintState((p) => (p ? { ...p, job, selection: sel } : p));
          }}
          onChange={(setup) => {
            const titles = (s: PageSetup) => JSON.stringify([s.title_rows, s.title_cols]);
            const reread = titles(setup) !== titles(printState.setup);
            setPrintState((p) => (p ? { ...p, setup } : p));
            void changePageSetup(setup);
            // New titles may lie outside the range already read.
            if (reread) {
              void buildPrintJob(printState.selection, setup).then((job) => job && setPrintState((p) => (p ? { ...p, job } : p)));
            }
          }}
          onPrint={doPrint}
          onClose={() => {
            setPrintState(null);
            focusGrid();
          }}
        />
      )}
      {printJob && pageSetupState && <PrintView job={printJob} setup={pageSetupState} sheets={printGroup ?? undefined} />}
      {savePrompt && <SaveChangesDialog name={savePrompt.name} onChoose={savePrompt.resolve} />}
      {lostPrompt && <LostOnSaveDialog lost={lostPrompt.lost} overwrites={lostPrompt.overwrites} onChoose={lostPrompt.resolve} />}
      {xlsxPrompt && <XlsxDataSheetsDialog tables={xlsxPrompt.tables} features={xlsxPrompt.features} onChoose={xlsxPrompt.resolve} />}
      {cellMoves.dialog}
      {fillAcrossOpen && (
        <FillAcrossDialog
          onClose={() => setFillAcrossOpen(false)}
          onOk={(what) => {
            setFillAcrossOpen(false);
            void fillAcross(what);
          }}
        />
      )}
      {sheetDialog?.kind === "move" && info && (
        <MoveCopyDialog
          tabs={info.tabs}
          sheet={sheetDialog.sheet}
          onClose={() => setSheetDialog(null)}
          onOk={(to, copy) => {
            setSheetDialog(null);
            if (copy) copySheet(sheetDialog.sheet, to);
            else moveSheet(sheetDialog.sheet, to);
          }}
        />
      )}
      {sheetDialog?.kind === "unhide" && info && (
        <UnhideDialog
          tabs={info.tabs}
          onClose={() => setSheetDialog(null)}
          onOk={(sheet) => {
            setSheetDialog(null);
            unhideSheet(sheet);
          }}
        />
      )}
      {sheetDialog?.kind === "headerFooter" && pageSetupState && (
        <HeaderFooterDialog
          setup={pageSetupState}
          onClose={() => setSheetDialog(null)}
          onOk={(ps) => {
            setSheetDialog(null);
            void changePageSetup(ps);
          }}
        />
      )}
      {tabColorAt && (
        <>
          <div className="menu-backdrop" style={{ position: "fixed", inset: 0, zIndex: 49 }} onMouseDown={() => setTabColorAt(null)} />
          <div className="sheet-color-pop" style={{ left: tabColorAt.x, top: Math.max(8, tabColorAt.y) }}>
            <ColorPicker
              noneLabel={tr("색 없음")}
              onPick={(c) => {
                const sheet = tabColorAt.sheet;
                setTabColorAt(null);
                void sheetOp("탭 색", () => api.setSheetColor(sheet, c));
              }}
            />
          </div>
        </>
      )}
      {recovered.length > 0 && !savePrompt && (
        <RecoveryDialog
          files={recovered}
          onOpen={(id) => void openRecovered(id)}
          onDiscard={(id) => {
            void api.recoveryDiscard(id).catch(fail);
            setRecovered((list) => list.filter((f) => f.id !== id));
          }}
          onClose={() => setRecovered([])}
        />
      )}
      {msgBox && (
        <MessageBox
          message={msgBox}
          onClose={() => {
            setMsgBox(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "subtotal" && (
        <SubtotalDialog
          columns={columnChoices(dialog.range)(true)}
          initialGroup={dialog.range.c0}
          onDone={async (r) => {
            const rg = dialog.range;
            setDialog(null);
            focusGrid();
            if (!r) return;
            const st =
              r === "removeAll"
                ? await onSheetOnly("부분합 제거", (s) => api.removeSubtotals(s, rg))
                : await onSheetOnly("부분합", (s) => api.subtotal(s, rg, { group_col: r.groupCol, func: r.func, value_cols: r.valueCols, replace: r.replace }));
            if (st) await afterChange(st);
          }}
        />
      )}
      {dialog?.kind === "createTable" && (
        <CreateTableDialog
          range={`$${colName(dialog.range.c0)}$${dialog.range.r0}:$${colName(dialog.range.c1)}$${dialog.range.r1}`}
          header={dialog.header}
          onDone={async (r) => {
            const style = dialog.style;
            setDialog(null);
            focusGrid();
            if (!r) return;
            const [a, b] = r.range.replace(/\$/g, "").split(":");
            const pa = parseAddr(a ?? "");
            const pb = parseAddr(b ?? a ?? "");
            if (!pa || !pb) return say("범위가 올바르지 않습니다", true);
            const t = await onSheetOnly("표 만들기", (s) => api.createTable(s, normalize(pa, pb), r.header, style));
            if (t) {
              await afterChange();
              say(`${t.name}을(를) 만들었습니다. 수식에서 ${t.name}[${t.columns[t.columns.length - 1] ?? "열"}]처럼 쓸 수 있습니다.`);
            }
          }}
        />
      )}
      {dialog?.kind === "protect" && (
        <ProtectDialog
          onDone={async (r) => {
            setDialog(null);
            focusGrid();
            if (!r) return;
            await onSheetOnly("시트 보호", (s) => api.protectSheet(s, r.password, r.options));
            await afterChange();
            await refreshInfo();
          }}
        />
      )}
      {dialog?.kind === "unprotect" && (
        <PasswordDialog
          title={tr("시트 보호 해제")}
          onDone={async (pw) => {
            setDialog(null);
            focusGrid();
            if (pw === null) return;
            const ok = await onSheetOnly("보호 해제", (s) => api.unprotectSheet(s, pw).then(() => true));
            if (ok) {
              await afterChange();
              await refreshInfo();
            }
          }}
        />
      )}
      {dialog?.kind === "pasteSpecial" && (
        <PasteSpecialDialog
          onDone={(o) => {
            setDialog(null);
            focusGrid();
            if (o) void pasteSpecialNow(o);
          }}
        />
      )}
      {dialog?.kind === "highlight" && (
        <HighlightDialog
          kind={dialog.cf}
          onDone={(r) => {
            const k = dialog.cf;
            setDialog(null);
            focusGrid();
            if (r) void addCf(highlightRule(k, r.a, r.b, r.style));
          }}
        />
      )}
      {dialog?.kind === "cfManager" && onSheetTab && (
        <CfManagerDialog
          sheet={sheetIndex}
          onChanged={() => void afterChange()}
          onClose={() => {
            setDialog(null);
            focusGrid();
          }}
        />
      )}
      {dialog?.kind === "pivot" && (
        <PivotDialog
          initial={dialog.def}
          tables={(info?.tables ?? []).map((t) => t.name)}
          sheetName={sheetName}
          onDone={async (def, newSheet) => {
            setDialog(null);
            if (!def) return focusGrid();
            const saved = await run("피벗 테이블", () => api.savePivot(def, newSheet));
            if (!saved) return;
            await refreshInfo();
            await afterChange();
            if (tabRef.current.kind !== "sheet" || tabRef.current.index !== saved.sheet) switchTab({ kind: "sheet", index: saved.sheet });
            setSelection({ anchor: { r: saved.row, c: saved.col }, focus: { r: saved.row, c: saved.col } });
          }}
        />
      )}
      {dialog?.kind === "chart" && (
        <ChartDialog
          chart={dialog.chart}
          onDone={(c) => {
            setDialog(null);
            focusGrid();
            if (c) void updateChart(c);
          }}
        />
      )}
      {dialog?.kind === "richText" && detail && (
        <RichTextDialog
          runs={dialog.runs}
          selection={dialog.selection}
          style={source?.cell(dialog.pos.r, dialog.pos.c)?.style}
          base={source?.font ?? ["맑은 고딕", 11]}
          font={detail.run_font}
          onDone={async (runs) => {
            const d = dialog;
            setDialog(null);
            if (!runs) {
              // Back to the entry that was being typed.
              if (d.session) {
                setSession(d.session);
                setCaretSoon(d.session, d.session.caret);
              } else focusGrid();
              return;
            }
            focusGrid();
            const st = await run("서식", () => (runs.length ? api.setRichText(d.sheet, d.pos.r, d.pos.c, runs) : api.setCell(d.sheet, d.pos.r, d.pos.c, "")));
            if (st) await afterChange(st);
          }}
        />
      )}
      {dialog?.kind === "format" && detail && (
        <FormatCellsDialog
          style={detail.style}
          locked={!protection?.unlocked.some((u) => selection.focus.r >= u.r0 && selection.focus.r <= u.r1 && selection.focus.c >= u.c0 && selection.focus.c <= u.c1)}
          onDone={(r) => {
            setDialog(null);
            focusGrid();
            if (r) void applyFormat(r);
          }}
        />
      )}
    </div>
  );
}

function DataBar(props: { source: DataSource; onChange(): void }) {
  const { source } = props;
  const defaultColumn = (source.info.columns.find((c) => c.kind === "Text") ?? source.info.columns[0])?.name ?? "";
  const [column, setColumn] = useState(defaultColumn);
  const [criterion, setCriterion] = useState("");
  useEffect(() => setColumn(defaultColumn), [source, defaultColumn]);
  const apply = (filters: typeof source.filters) => {
    source.setView(source.sort, filters);
    props.onChange();
  };
  return (
    <div className="data-bar">
      <span className="label">{tr("필터")}</span>
      <select value={column} onChange={(e) => setColumn(e.target.value)}>
        {source.info.columns.map((c) => (
          <option key={c.name}>{c.name}</option>
        ))}
      </select>
      <input
        placeholder={tr("조건: 서울, >=100, *카드*, <>취소")}
        value={criterion}
        onChange={(e) => setCriterion(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && criterion.trim()) {
            apply([...source.filters, { column, criterion: criterion.trim() }]);
            setCriterion("");
          }
        }}
      />
      {source.filters.map((f, i) => (
        <span key={i} className="chip">
          {f.column} {f.criterion}
          <button onClick={() => apply(source.filters.filter((_, j) => j !== i))}>×</button>
        </span>
      ))}
      <DataListSort source={source} column={column} onChange={props.onChange} />
      <span className="spacer" />
      <span className="hint">
        {tr("수식에서")} <code>{source.info.name}[{tr("열")}]</code> {tr("· 수식 입력 중 열을 클릭하면 참조가 들어갑니다")}
      </span>
    </div>
  );
}

function SqlPanel(props: { tables: TableInfo[]; onCreate(sql: string, name: string): Promise<void>; onExecuted(table: TableInfo): Promise<void>; onOpenDashboard(): void }) {
  // Bumped when the editor saves a recipe, so the data cleaning list reloads.
  const [recipes, setRecipes] = useState(0);
  const saveRecipe = async (sql: string) => {
    const pipeline = await api.sqlRecipe(sql);
    const name = `${tr("SQL 레시피")}: ${sqlSummary(sql, 80)}`;
    await api.saveTransformPipeline({ id: crypto.randomUUID(), name, pipeline });
    setRecipes((n) => n + 1);
  };
  return (
    <aside className="side">
      <button onClick={props.onOpenDashboard}>{tr("대시보드 열기")}</button>
      <h3>SQL</h3>
      <p className="muted">{tr("SELECT 문만 실행합니다. 결과는 새 데이터 시트가 됩니다.")}</p>
      <SqlEditor tables={props.tables} onSaved={props.onExecuted} onRecipe={saveRecipe} />
      <h4>{tr("데이터 시트")}</h4>
      {props.tables.length === 0 && <p className="muted">{tr("아직 없습니다. 데이터 탭의 「데이터 가져오기」로 CSV를 여세요.")}</p>}
      {props.tables.map((t) => (
        <details key={t.name}>
          <summary>
            {t.name} <span className="muted">{formatCount(t.rows)} {tr("행")}</span>
          </summary>
          <ul>
            {t.columns.map((c) => (
              <li key={c.name}>
                {c.name} <span className="muted">{c.sql_type}</span>
              </li>
            ))}
          </ul>
        </details>
      ))}
      <h4>{tr("시트에서 쓰는 법")}</h4>
      <ul className="muted help">
        <li>{tr("=SUMIFS(표[금액], 표[지역], \"서울\")")}</li>
        <li>{tr("=COUNTIFS(표[상태], \"&lt;&gt;취소\")")}</li>
        <li>{tr("=XLOOKUP(A2, 표[주문번호], 표[금액])")}</li>
        <li>
          {tr("=GROUPBY(표[지역], 표[금액], SUM)")}
          <br />
          {tr("행 필드의 값마다 집계해 시트에 펼칩니다. 이어서 머리글, 합계 깊이, 정렬 순서, 필터 조건을 쓸 수 있습니다.")}
        </li>
        <li>
          {tr("=PIVOTBY(표[지역], 표[연도], 표[금액], SUM)")}
          <br />
          {tr("행 필드와 열 필드로 교차 집계합니다. 함수 자리에는 SUM, AVERAGE, COUNT, PERCENTOF 같은 이름만 씁니다.")}
        </li>
        <li>{tr("=DQUERY(\"SELECT ... FROM 표\")")}</li>
      </ul>
      <TransformPanel tables={props.tables} onExecuted={props.onExecuted} recipes={recipes} />
      <AiPanel tables={props.tables} onCreate={props.onCreate} />
    </aside>
  );
}

const DATE_PART_KINDS: DatePartKind[] = ["year", "quarter", "month", "day", "weekday", "iso_week", "year_month", "hour"];

function TransformPanel(props: { tables: TableInfo[]; onExecuted(table: TableInfo): Promise<void>; recipes?: number }) {
  const [source, setSource] = useState(props.tables[0]?.name ?? "");
  const [columnsText, setColumnsText] = useState(props.tables[0]?.columns.map((c) => c.name).join(", ") ?? "");
  const [filterColumn, setFilterColumn] = useState("");
  const [filterValue, setFilterValue] = useState("");
  const [filterOperator, setFilterOperator] = useState<import("./api").CompareOperator>("equal");
  const [filterValueType, setFilterValueType] = useState<"text" | "number" | "boolean">("text");
  const [filterMode, setFilterMode] = useState<"compare" | "text_match" | "is_null" | "is_not_null">("compare");
  const [filterTextMode, setFilterTextMode] = useState<TextMatchMode>("contains");
  const [filterCaseSensitive, setFilterCaseSensitive] = useState(false);
  const [castColumn, setCastColumn] = useState("");
  const [castTarget, setCastTarget] = useState<CastType>("double");
  const [castInvalidToNull, setCastInvalidToNull] = useState(true);
  const [fillDownText, setFillDownText] = useState("");
  const [fillUp, setFillUp] = useState(false);
  const [removeBlankRows, setRemoveBlankRows] = useState(false);
  const [removeBlankText, setRemoveBlankText] = useState("");
  const [joinTable, setJoinTable] = useState("");
  const [joinLeft, setJoinLeft] = useState("");
  const [joinRight, setJoinRight] = useState("");
  const [unionTable, setUnionTable] = useState("");
  const [unionAll, setUnionAll] = useState(true);
  const [windowFunction, setWindowFunction] = useState<WindowFunction>("row_number");
  const [windowColumn, setWindowColumn] = useState("");
  const [windowPartitionText, setWindowPartitionText] = useState("");
  const [windowOrderColumn, setWindowOrderColumn] = useState("");
  const [windowOrderDescending, setWindowOrderDescending] = useState(false);
  const [windowOffset, setWindowOffset] = useState("1");
  const [windowAsName, setWindowAsName] = useState("window_value");
  // A share of total needs only its value column; the other window functions need an ordering.
  const percentOfTotal = windowFunction === "percent_of_total";
  const windowActive = percentOfTotal ? !!windowColumn : !!windowOrderColumn;
  const [groupColumnsText, setGroupColumnsText] = useState("");
  const [aggregateColumn, setAggregateColumn] = useState("");
  const [aggregateName, setAggregateName] = useState("total");
  const [aggregateFunction, setAggregateFunction] = useState<AggregateFunction>("sum");
  const [dedupeColumnsText, setDedupeColumnsText] = useState("");
  const [fillNullColumn, setFillNullColumn] = useState("");
  const [fillNullValue, setFillNullValue] = useState("");
  const [fillNullValueType, setFillNullValueType] = useState<"text" | "number" | "boolean">("text");
  const [trimColumn, setTrimColumn] = useState("");
  const [caseColumn, setCaseColumn] = useState("");
  const [caseTarget, setCaseTarget] = useState<LetterCase>("upper");
  const [conditional, setConditional] = useState<ConditionalDraft>(emptyConditionalDraft);
  const [extract, setExtract] = useState<ExtractDraft>(emptyExtractDraft);
  const [computed, setComputed] = useState<ComputedDraft>(emptyComputedDraft);
  const [pivot, setPivot] = useState<PivotDraft>(emptyPivotDraft);
  const [replaceColumn, setReplaceColumn] = useState("");
  const [replaceFind, setReplaceFind] = useState("");
  const [replaceWith, setReplaceWith] = useState("");
  const [splitColumn, setSplitColumn] = useState("");
  const [splitDelimiter, setSplitDelimiter] = useState("|");
  const [splitOutputColumnsText, setSplitOutputColumnsText] = useState("part_1, part_2");
  const [splitTrim, setSplitTrim] = useState(true);
  const [mergeColumnsText, setMergeColumnsText] = useState("");
  const [mergeAsName, setMergeAsName] = useState("combined");
  const [mergeSeparator, setMergeSeparator] = useState(" ");
  const [mergeSkipNulls, setMergeSkipNulls] = useState(true);
  const [datePartColumn, setDatePartColumn] = useState("");
  const [datePartKind, setDatePartKind] = useState<DatePartKind>("year_month");
  const [datePartAsName, setDatePartAsName] = useState("year_month");
  const [unpivotColumnsText, setUnpivotColumnsText] = useState("");
  const [unpivotNameColumn, setUnpivotNameColumn] = useState("attribute");
  const [unpivotValueColumn, setUnpivotValueColumn] = useState("value");
  const [unpivotKeepNulls, setUnpivotKeepNulls] = useState(false);
  // The pipeline as an ordered list of steps, when it is edited as one; null
  // while the form's fields make the pipeline (one of each step, fixed order).
  const [stepList, setStepList] = useState<TransformPipeline["steps"] | null>(null);
  const [addKind, setAddKind] = useState<StepKind>("filter");
  // The SQL step being edited in the step list (its index), or null while adding one.
  const [sqlEditing, setSqlEditing] = useState<number | null>(null);
  // The `input` a SQL step reads: the result columns of the steps before it.
  const [sqlInput, setSqlInput] = useState<{ name: string; columns: { name: string }[] } | null>(null);
  const [name, setName] = useState("정제 파이프라인");
  const [output, setOutput] = useState("clean_result");
  const [incrementalMode, setIncrementalMode] = useState(false);
  const [saved, setSaved] = useState<SavedPipeline[]>([]);
  const [connectors, setConnectors] = useState<SavedConnector[]>([]);
  // A workbook picked as a connector source with several sheets: which one to connect.
  const [sheetPick, setSheetPick] = useState<{ connector: SavedConnector; sheets: string[] } | null>(null);
  const [connectorStatuses, setConnectorStatuses] = useState<ConnectorStatus[]>([]);
  const [apiEndpoint, setApiEndpoint] = useState("");
  const [apiName, setApiName] = useState(() => tr("API 데이터"));
  const [apiTable, setApiTable] = useState("api_data");
  const [apiJsonPath, setApiJsonPath] = useState("data");
  const [apiToken, setApiToken] = useState("");
  const [dbKind, setDbKind] = useState<"postgres" | "mysql" | "sqlserver">("postgres");
  const [dbAddress, setDbAddress] = useState("");
  const [dbPassword, setDbPassword] = useState("");
  const [dbQuery, setDbQuery] = useState("");
  const [dbKey, setDbKey] = useState("");
  const [dbName, setDbName] = useState(() => tr("DB 데이터"));
  const [dbTable, setDbTable] = useState("db_data");
  const [selectedId, setSelectedId] = useState("");
  const [preview, setPreview] = useState<TransformPreview | null>(null);
  const [profile, setProfile] = useState<TableProfile | null>(null);
  const [job, setJob] = useState<TransformJobSnapshot | null>(null);
  const [jobHistory, setJobHistory] = useState<TransformJobSnapshot[]>([]);
  const [stepPreviews, setStepPreviews] = useState<{ step: number; preview: TransformPreview }[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const current = props.tables.find((t) => t.name === source);
  // Trim and replace turn the column into text, so offer them only on text columns.
  const textColumns = (current?.columns ?? []).filter((c) => c.kind === "Text");
  const joinedTable = props.tables.find((t) => t.name === joinTable);
  useEffect(() => {
    if (!props.tables.some((t) => t.name === source)) {
      const next = props.tables[0];
      setSource(next?.name ?? "");
      setColumnsText(next?.columns.map((c) => c.name).join(", ") ?? "");
    }
  }, [props.tables, source]);
  useEffect(() => {
    if (props.recipes) void api.transformPipelines().then(setSaved).catch((e) => setError(errorText(e)));
  }, [props.recipes]);
  useEffect(() => {
    void api.transformPipelines().then(setSaved).catch((e) => setError(errorText(e)));
    void api.dataConnectors().then(setConnectors).catch((e) => setError(errorText(e)));
    void api.dataConnectorStatuses().then(setConnectorStatuses).catch((e) => setError(errorText(e)));
    void api.listTransformJobs().then(setJobHistory).catch((e) => setError(errorText(e)));
  }, []);
  useEffect(() => {
    const stored = saved.find((item) => item.id === selectedId && item.pipeline.source_table === source);
    setSqlEditing(null);
    if (!selectedId) {
      setStepList(null);
      setUnionTable("");
      setUnionAll(true);
      setWindowFunction("row_number");
      setWindowColumn("");
      setWindowPartitionText("");
      setWindowOrderColumn("");
      setWindowOrderDescending(false);
      setWindowOffset("1");
      setWindowAsName("window_value");
      setGroupColumnsText("");
      setAggregateColumn("");
      setAggregateFunction("sum");
      setAggregateName("total");
      setDedupeColumnsText("");
      setFillNullColumn("");
      setFillNullValue("");
      setFillNullValueType("text");
      setCastColumn("");
      setCastTarget("double");
      setCastInvalidToNull(true);
      setTrimColumn("");
      setCaseColumn("");
      setCaseTarget("upper");
      setConditional(emptyConditionalDraft());
      setFillDownText("");
      setFillUp(false);
      setRemoveBlankRows(false);
      setRemoveBlankText("");
      setExtract(emptyExtractDraft());
      setComputed(emptyComputedDraft());
      setPivot(emptyPivotDraft());
      setReplaceColumn("");
      setReplaceFind("");
      setReplaceWith("");
      setSplitColumn("");
      setSplitDelimiter("|");
      setSplitOutputColumnsText("part_1, part_2");
      setSplitTrim(true);
      setMergeColumnsText("");
      setMergeAsName("combined");
      setMergeSeparator(" ");
      setMergeSkipNulls(true);
      setDatePartColumn("");
      setDatePartKind("year_month");
      setDatePartAsName("year_month");
      setUnpivotColumnsText("");
      setUnpivotNameColumn("attribute");
      setUnpivotValueColumn("value");
      setUnpivotKeepNulls(false);
    }
    const selected = stored?.pipeline.steps.find((step) => step.type === "select_columns");
    setColumnsText(selected?.type === "select_columns"
      ? selected.columns.join(", ")
      : current?.columns.map((c) => c.name).join(", ") ?? "");
    const filter = stored?.pipeline.steps.find((step) => step.type === "filter");
    if (filter?.type === "filter" && filter.predicate.op === "compare") {
      setFilterColumn(filter.predicate.column);
      setFilterValue(filter.predicate.value.type === "text" ? filter.predicate.value.value : "");
    } else {
      setFilterColumn(current?.columns[0]?.name ?? "");
      setFilterValue("");
    }
    const join = stored?.pipeline.steps.find((step) => step.type === "join");
    if (join?.type === "join") {
      setJoinTable(join.table);
      setJoinLeft(join.left_column);
      setJoinRight(join.right_column);
    } else {
      setJoinTable("");
      setJoinLeft("");
      setJoinRight("");
    }
  }, [source, selectedId, saved]);
  /**
   * The steps the form's fields describe, in the form's fixed order. With
   * `only`, just that kind's step (for adding it to the step list); with
   * `skip`, every step but that kind's.
   */
  // Columns a grouping makes, from the form or the step list, for a share of total to divide.
  const aggregateOutputs = [...new Set([
    ...((groupColumnsText.trim() || aggregateColumn.trim()) && aggregateName.trim() ? [aggregateName.trim()] : []),
    ...(stepList ?? []).flatMap((step) => (step.type === "group_by" ? step.aggregates.map((a) => a.as_name) : [])),
  ])].filter((name) => ![...(current?.columns ?? []), ...(joinedTable?.columns ?? [])].some((c) => c.name === name));
  const buildFormSteps = (only?: StepKind, skip?: StepKind): TransformPipeline["steps"] => {
    const want = (kind: StepKind) => (!only || only === kind) && kind !== skip;
    const steps: TransformPipeline["steps"] = [];
    if (want("union") && unionTable) {
      steps.push({ type: "union", table: unionTable, all: unionAll });
    }
    if (want("remove_blank_rows") && removeBlankRows) {
      steps.push({ type: "remove_blank_rows", columns: removeBlankText.split(",").map((value) => value.trim()).filter(Boolean) });
    }
    if (want("cast_column") && castColumn) {
      steps.push({ type: "cast_column", column: castColumn, target: castTarget, invalid_to_null: castInvalidToNull });
    }
    const fillDownColumns = fillDownText.split(",").map((value) => value.trim()).filter(Boolean);
    if (want("fill_down") && fillDownColumns.length) steps.push({ type: "fill_down", columns: fillDownColumns, up: fillUp });
    const needsValue = filterMode === "compare" || filterMode === "text_match";
    if (want("filter") && filterColumn && (!needsValue || filterValue.trim())) {
      const predicate: import("./api").FilterExpr = filterMode === "is_null"
        ? { op: "is_null", column: filterColumn, negated: false }
        : filterMode === "is_not_null"
          ? { op: "is_null", column: filterColumn, negated: true }
          : filterMode === "text_match"
            ? { op: "text_match", column: filterColumn, mode: filterTextMode, text: filterValue, case_sensitive: filterCaseSensitive }
          : {
              op: "compare",
              column: filterColumn,
              operator: filterOperator,
              value: filterValueType === "number"
                ? { type: "number", value: Number(filterValue) }
                : filterValueType === "boolean"
                  ? { type: "boolean", value: filterValue === "true" }
                  : { type: "text", value: filterValue },
            };
      if (filterMode === "compare" && filterValueType === "number" && !Number.isFinite(Number(filterValue))) {
        throw new Error("숫자 비교 값은 유효한 숫자여야 합니다.");
      }
      steps.push({ type: "filter", predicate });
    }
    if (want("join") && joinTable) {
      if (!joinLeft || !joinRight) throw new Error("조인 기준 열을 모두 선택하세요.");
      steps.push({ type: "join", table: joinTable, left_column: joinLeft, right_column: joinRight, kind: "left", suffix: joinTable });
    }
    if (want("trim_column") && trimColumn) steps.push({ type: "trim_column", column: trimColumn });
    if (want("change_case") && caseColumn) steps.push({ type: "change_case", column: caseColumn, case: caseTarget });
    if (want("extract_text")) {
      const step = extractStep(extract);
      if (step) steps.push(step);
    }
    if (want("replace_text") && replaceColumn && replaceFind) {
      steps.push({ type: "replace_text", column: replaceColumn, find: replaceFind, replace: replaceWith });
    }
    if (want("split_column") && splitColumn) {
      const outputColumns = splitOutputColumnsText.split(",").map((value) => value.trim()).filter(Boolean);
      if (!splitDelimiter) throw new Error("분할 구분자를 입력하세요.");
      if (outputColumns.length < 2) throw new Error("분할 결과 열 이름을 2개 이상 입력하세요.");
      steps.push({ type: "split_column", column: splitColumn, delimiter: splitDelimiter, output_columns: outputColumns, trim: splitTrim });
    }
    const mergeColumns = mergeColumnsText.split(",").map((value) => value.trim()).filter(Boolean);
    if (want("merge_columns") && mergeColumns.length) {
      if (mergeColumns.length < 2) throw new Error("결합할 열을 2개 이상 선택하세요.");
      if (!mergeAsName.trim()) throw new Error("결합 결과 열 이름을 입력하세요.");
      steps.push({ type: "merge_columns", columns: mergeColumns, as_name: mergeAsName.trim(), separator: mergeSeparator, skip_nulls: mergeSkipNulls });
    }
    if (want("date_part") && datePartColumn) {
      if (!datePartAsName.trim()) throw new Error(tr("날짜 부분 결과 열 이름을 입력하세요."));
      steps.push({ type: "date_part", column: datePartColumn, part: datePartKind, as_name: datePartAsName.trim() });
    }
    if (want("computed_column")) {
      const step = computedStep(computed);
      if (step) steps.push(step);
    }
    if (want("conditional_column")) {
      const kinds = Object.fromEntries((current?.columns ?? []).map((c) => [c.name, c.kind]));
      const step = conditionalStep(conditional, kinds);
      if (step) steps.push(step);
    }
    if (want("fill_nulls") && fillNullColumn) {
      const value: import("./api").TransformValue = fillNullValueType === "number"
        ? { type: "number", value: Number(fillNullValue) }
        : fillNullValueType === "boolean"
          ? { type: "boolean", value: fillNullValue === "true" }
          : { type: "text", value: fillNullValue };
      if (fillNullValueType === "number" && !Number.isFinite(Number(fillNullValue))) {
        throw new Error(tr("NULL 대체 값은 유효한 숫자여야 합니다."));
      }
      steps.push({ type: "fill_nulls", column: fillNullColumn, value });
    }
    const dedupeColumns = dedupeColumnsText.split(",").map((v) => v.trim()).filter(Boolean);
    if (want("remove_duplicates") && dedupeColumns.length) steps.push({ type: "remove_duplicates", columns: dedupeColumns });
    const unpivotColumns = unpivotColumnsText.split(",").map((v) => v.trim()).filter(Boolean);
    if (want("unpivot_columns") && unpivotColumns.length) {
      if (!unpivotNameColumn.trim() || !unpivotValueColumn.trim()) throw new Error(tr("피벗 해제 결과 열 이름을 입력하세요."));
      steps.push({
        type: "unpivot_columns",
        columns: unpivotColumns,
        name_column: unpivotNameColumn.trim(),
        value_column: unpivotValueColumn.trim(),
        keep_nulls: unpivotKeepNulls,
      });
    }
    const groups = groupColumnsText.split(",").map((v) => v.trim()).filter(Boolean);
    const aggregates = (aggregateColumn.trim() || aggregateFunction === "count") && aggregateName.trim()
      ? [{ function: aggregateFunction, column: aggregateColumn.trim() || null, as_name: aggregateName.trim() }]
      : [];
    const grouped = groups.length > 0 || aggregates.length > 0;
    if (want("group_by") && grouped) {
      if (!only && windowActive && !percentOfTotal) throw new Error(tr("윈도 함수와 그룹 집계는 현재 한 파이프라인에서 함께 사용할 수 없습니다."));
      steps.push({ type: "group_by", columns: groups, aggregates });
    }
    const pivoted = want("pivot_column") ? pivotStep(pivot) : null;
    if (pivoted) {
      if (!only && grouped) throw new Error(tr("열 피벗과 그룹 집계는 폼에서 함께 쓸 수 없습니다. 단계 목록으로 편집하세요."));
      if (!only && windowActive) throw new Error(tr("열 피벗과 윈도 함수는 폼에서 함께 쓸 수 없습니다. 단계 목록으로 편집하세요."));
      steps.push(pivoted);
    }
    // The form puts no window (but a share of total after a grouping) or column selection
    // after a grouping or a pivot; the step list can.
    const plain = (!grouped && !pivoted) || !!only;
    if (plain || (percentOfTotal && !pivoted)) {
      if (want("window") && windowActive) {
        if (!windowAsName.trim()) throw new Error(tr("결과 열 이름을 입력하세요."));
        const needsColumn = ["lag", "lead", "running_sum", "moving_average", "percent_of_total"].includes(windowFunction);
        if (needsColumn && !windowColumn) throw new Error(tr("윈도 함수 대상 열을 선택하세요."));
        const offset = Number(windowOffset);
        if (["lag", "lead", "moving_average"].includes(windowFunction) && (!Number.isInteger(offset) || offset < 1)) {
          throw new Error(tr("윈도 함수 오프셋은 1 이상의 정수여야 합니다."));
        }
        if (windowFunction === "moving_average" && offset > 100000) {
          throw new Error(tr("이동 평균 구간은 100,000 이하여야 합니다."));
        }
        steps.push({
          type: "window",
          function: windowFunction,
          column: needsColumn ? windowColumn : null,
          partition_by: windowPartitionText.split(",").map((v) => v.trim()).filter(Boolean),
          order_by: percentOfTotal ? [] : [{ column: windowOrderColumn, descending: windowOrderDescending }],
          offset: ["lag", "lead", "moving_average"].includes(windowFunction) ? offset : 0,
          as_name: windowAsName.trim(),
        });
      }
    }
    if (plain) {
      if (want("select_columns")) {
        const typed = columnsText.split(",").map((v) => v.trim()).filter(Boolean);
        // Added on its own, the columns are taken as typed: the list's earlier steps are the user's to match.
        const selected = only ? typed : selectionAfterSteps(typed, steps, {
          sourceColumns: current?.columns.map((c) => c.name),
          tableColumns: (table) => props.tables.find((t) => t.name.toLowerCase() === table.toLowerCase())?.columns.map((c) => c.name),
        });
        if (selected.length) steps.push({ type: "select_columns", columns: selected });
      }
    }
    return steps;
  };
  const buildPipeline = (): TransformPipeline => {
    if (!source) throw new Error("원본 데이터 시트를 선택하세요.");
    return { source_table: source, steps: stepList ?? buildFormSteps() };
  };
  const addListStep = () => {
    setError("");
    try {
      const steps = buildFormSteps(addKind);
      if (!steps.length) throw new Error(tr("추가할 단계의 입력란을 먼저 채우세요."));
      setStepList((list) => [...(list ?? []), ...steps]);
    } catch (e) {
      setError(errorText(e));
    }
  };
  // Steps before the SQL step being written: all of them when adding one.
  const sqlWriting = stepList !== null && (sqlEditing !== null || addKind === "sql");
  const stepsBeforeSql = useMemo(
    () => (stepList ?? []).slice(0, sqlEditing ?? stepList?.length ?? 0),
    [stepList, sqlEditing],
  );
  useEffect(() => {
    if (!sqlWriting || !source) { setSqlInput(null); return; }
    let live = true;
    api.previewTransform({ source_table: source, steps: stepsBeforeSql })
      .then((result) => live && setSqlInput({ name: "input", columns: result.columns.map((name) => ({ name })) }))
      .catch(() => live && setSqlInput(null));
    return () => { live = false; };
  }, [sqlWriting, source, stepsBeforeSql]);
  const previewSqlStep = async (sql: string) => {
    const started = performance.now();
    const result = await api.previewTransform({ source_table: source, steps: [...stepsBeforeSql, { type: "sql", sql, tables: [] }] });
    return transformPreviewAsSql(result, performance.now() - started);
  };
  const explainSqlStep = (sql: string, analyze: boolean) =>
    api.sqlExplainStep({ source_table: source, steps: [...stepsBeforeSql, { type: "sql", sql, tables: [] }] }, analyze);
  const submitSqlStep = (sql: string) => {
    const step: TransformPipeline["steps"][number] = { type: "sql", sql: sql.trim(), tables: [] };
    setStepList((list) => {
      const steps = list ?? [];
      return sqlEditing === null ? [...steps, step] : steps.map((s, i) => (i === sqlEditing ? step : s));
    });
    setSqlEditing(null);
  };
  const runBusy = async (work: () => Promise<void>) => {
    setBusy(true);
    setError("");
    try { await work(); } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  };
  const addConnector = () => runBusy(async () => {
    const picked = await openDialog({
      multiple: false,
      filters: [
        { name: "CSV / TSV / Parquet / Excel", extensions: ["csv", "tsv", "parquet", ...SPREADSHEET_EXTENSIONS] },
      ],
    });
    if (typeof picked !== "string") return;
    const fileName = picked.split(/[\\/]/).pop() ?? "source.csv";
    const baseName = fileName.replace(/\.[^.]+$/, "") || "source";
    const safeName = `data_${baseName.toLowerCase().replace(/[^a-z0-9_]/g, "_")}`.slice(0, 64);
    const connector: SavedConnector = {
      id: crypto.randomUUID(),
      name: baseName.slice(0, 120),
      path: picked,
      table_name: safeName,
      locale: getActiveLocale(),
      schema: [],
      fingerprint: "",
      sheet: null,
      header: true,
      source_type: "local_file",
    };
    const ext = fileName.split(".").pop()?.toLowerCase() ?? "";
    if (SPREADSHEET_EXTENSIONS.includes(ext)) {
      const sheets = await api.spreadsheetSheets(picked);
      if (sheets.length > 1) {
        setSheetPick({ connector: { ...connector, sheet: sheets[0] }, sheets });
        return;
      }
      connector.sheet = sheets[0] ?? null;
    }
    await connect(connector);
  });
  // 폴더 연결: every file of a folder that matches the pattern, in one data sheet.
  const [folderPattern, setFolderPattern] = useState("*.csv");
  const [folderEncoding, setFolderEncoding] = useState("");
  const [folderSheet, setFolderSheet] = useState("");
  const [folderRecursive, setFolderRecursive] = useState(false);
  const addFolderConnector = () => runBusy(async () => {
    const picked = await openDialog({ directory: true, multiple: false });
    if (typeof picked !== "string") return;
    const folderName = picked.split(/[\\/]/).filter(Boolean).pop() ?? "folder";
    await connect({
      id: crypto.randomUUID(),
      name: folderName.slice(0, 120),
      path: picked,
      table_name: `data_${folderName.toLowerCase().replace(/[^\p{L}\p{N}_]/gu, "_")}`.slice(0, 64),
      locale: getActiveLocale(),
      schema: [],
      fingerprint: "",
      sheet: folderSheet.trim() || null,
      header: true,
      source_type: "local_folder",
      pattern: folderPattern.trim() || "*",
      encoding: folderEncoding || null,
      recursive: folderRecursive,
    });
  });
  const connectApi = () => runBusy(async () => {
    const connector: SavedConnector = {
      id: crypto.randomUUID(), name: apiName.trim(), path: apiEndpoint.trim(),
      table_name: apiTable.trim(), locale: getActiveLocale(), schema: [], fingerprint: "",
      source_type: "rest_api", query: apiJsonPath.trim() || null, credential_ref: null,
    };
    const table = await api.saveApiConnector(connector, apiToken || null);
    setApiToken("");
    setConnectors(await api.dataConnectors());
    setConnectorStatuses(await api.dataConnectorStatuses());
    await props.onExecuted(table);
  });
  // The database fetch that can be cancelled now (a connector id).
  const [fetching, setFetching] = useState<string | null>(null);
  const cancellable = async <T,>(id: string, job: () => Promise<T>): Promise<T> => {
    setFetching(id);
    try {
      return await job();
    } finally {
      setFetching(null);
    }
  };
  const connectDb = () => runBusy(async () => {
    const id = crypto.randomUUID();
    const connector: SavedConnector = {
      id, name: dbName.trim(), path: dbAddress.trim(),
      table_name: dbTable.trim(), locale: getActiveLocale(), schema: [], fingerprint: "",
      source_type: dbKind, query: dbQuery.trim(), credential_ref: null,
      incremental_key: dbKey.trim() || null,
    };
    const table = await cancellable(id, () => api.saveDbConnector(connector, dbPassword || null));
    setDbPassword("");
    setConnectors(await api.dataConnectors());
    setConnectorStatuses(await api.dataConnectorStatuses());
    await props.onExecuted(table);
  });
  const connect = async (connector: SavedConnector) => {
    const table = await api.saveDataConnector(connector);
    setConnectors(await api.dataConnectors());
    setConnectorStatuses(await api.dataConnectorStatuses());
    await props.onExecuted(table);
  };
  const profileNow = () => runBusy(async () => { setProfile(await api.profileDataTable(source)); });
  // Fill the pivot values with the column's distinct values after the steps ahead of the pivot.
  const loadPivotValues = () => runBusy(async () => {
    if (!source) throw new Error("원본 데이터 시트를 선택하세요.");
    if (!pivot.column) return;
    // In the form the pivot comes after every step but the window and column
    // selection, which the form leaves out when there is a pivot.
    const steps = stepList ?? buildFormSteps(undefined, "pivot_column").filter((step) => step.type !== "window" && step.type !== "select_columns");
    const at = steps.findIndex((step) => step.type === "pivot_column");
    const before = at < 0 ? steps : steps.slice(0, at);
    const preview = await api.previewTransform({ source_table: source, steps: pivotValueSteps(before, pivot.column) });
    const { values, more } = pivotValuesFromPreview(preview);
    if (!values.length) throw new Error(tr("이 열에 값이 없습니다."));
    setPivot((draft) => ({ ...draft, valuesText: formatPivotValues(values) }));
    if (more) setError(tr("값이 1,024개를 넘어 앞의 1,024개만 넣었습니다."));
  });
  const previewNow = () => runBusy(async () => { setStepPreviews([]); setPreview(await api.previewTransform(buildPipeline())); });
  const previewStepsNow = () => runBusy(async () => {
    const pipeline = buildPipeline();
    if (!pipeline.steps.length) throw new Error("단계가 없습니다. 필터, 열 선택, 조인 또는 그룹 집계를 추가하세요.");
    setPreview(null);
    setStepPreviews([]);
    for (let index = 0; index < pipeline.steps.length; index += 1) {
      const partial = { source_table: pipeline.source_table, steps: pipeline.steps.slice(0, index + 1) };
      const result = await api.previewTransform(partial);
      setStepPreviews((previous) => [...previous, { step: index + 1, preview: result }]);
    }
  });
  const saveNow = () => runBusy(async () => {
    const pipeline = buildPipeline();
    const id = selectedId || crypto.randomUUID();
    const list = await api.saveTransformPipeline({ id, name: name.trim() || "새 파이프라인", pipeline });
    setSaved(list);
    setSelectedId(id);
  });
  const runPipeline = async (
    pipelineId: string,
    outputTable: string,
    incremental = false,
    pipelineOverride: TransformPipeline | null = null,
  ) => {
    const started = await api.startTransformJob(pipelineId, outputTable, incremental, pipelineOverride);
    setJob(started);
    let latest = started;
    while (latest.status === "queued" || latest.status === "running" || latest.status === "cancelling") {
      await new Promise((resolve) => window.setTimeout(resolve, 500));
      latest = await api.getTransformJob(started.id);
      setJob(latest);
    }
    setJobHistory(await api.listTransformJobs());
    if (latest.status === "failed") throw new Error(latest.error || "데이터 변환 작업에 실패했습니다.");
    if (latest.status === "cancelled") return;
    if (!latest.result) throw new Error("작업 결과를 찾을 수 없습니다.");
    await props.onExecuted(latest.result);
  };
  const executeNow = () => runBusy(async () => {
    if (!selectedId) throw new Error("먼저 파이프라인을 저장하세요.");
    await runPipeline(selectedId, output.trim(), incrementalMode);
  });
  const loadSaved = (id: string) => {
    setSelectedId(id);
    const item = saved.find((p) => p.id === id);
    if (!item) return;
    setName(item.name);
    setSource(item.pipeline.source_table);
    // A pipeline the form cannot hold (another order, a repeated or form-less step) opens as a step list.
    setStepList(fitsForm(item.pipeline.steps) ? null : item.pipeline.steps);
    const select = item.pipeline.steps.find((step) => step.type === "select_columns");
    if (select?.type === "select_columns") setColumnsText(select.columns.join(", "));
    const filter = item.pipeline.steps.find((step) => step.type === "filter");
    if (filter?.type === "filter" && filter.predicate.op === "compare") {
      setFilterMode("compare");
      setFilterColumn(filter.predicate.column);
      setFilterOperator(filter.predicate.operator);
      setFilterValueType(filter.predicate.value.type);
      setFilterValue(String(filter.predicate.value.value));
    } else if (filter?.type === "filter" && filter.predicate.op === "text_match") {
      setFilterMode("text_match");
      setFilterColumn(filter.predicate.column);
      setFilterTextMode(filter.predicate.mode);
      setFilterCaseSensitive(filter.predicate.case_sensitive);
      setFilterValue(filter.predicate.text);
    } else if (filter?.type === "filter" && filter.predicate.op === "is_null") {
      setFilterColumn(filter.predicate.column);
      setFilterMode(filter.predicate.negated ? "is_not_null" : "is_null");
      setFilterValue("");
    } else {
      setFilterMode("compare");
      setFilterOperator("equal");
      setFilterValueType("text");
      setFilterValue("");
    }
    const join = item.pipeline.steps.find((step) => step.type === "join");
    if (join?.type === "join") {
      setJoinTable(join.table); setJoinLeft(join.left_column); setJoinRight(join.right_column);
    } else {
      setJoinTable(""); setJoinLeft(""); setJoinRight("");
    }
    const union = item.pipeline.steps.find((step) => step.type === "union");
    setUnionTable(union?.type === "union" ? union.table : "");
    setUnionAll(union?.type === "union" ? union.all : true);
    const window = item.pipeline.steps.find((step) => step.type === "window");
    if (union?.type === "union" || window?.type === "window") setIncrementalMode(false);
    if (window?.type === "window") {
      setWindowFunction(window.function);
      setWindowColumn(window.column ?? "");
      setWindowPartitionText(window.partition_by.join(", "));
      setWindowOrderColumn(window.order_by[0]?.column ?? "");
      setWindowOrderDescending(window.order_by[0]?.descending ?? false);
      setWindowOffset(String(window.offset || 1));
      setWindowAsName(window.as_name);
    } else {
      setWindowFunction("row_number"); setWindowColumn(""); setWindowPartitionText("");
      setWindowOrderColumn(""); setWindowOrderDescending(false); setWindowOffset("1"); setWindowAsName("window_value");
    }

    const cast = item.pipeline.steps.find((step) => step.type === "cast_column");
    setCastColumn(cast?.type === "cast_column" ? cast.column : "");
    setCastTarget(cast?.type === "cast_column" ? cast.target : "double");
    setCastInvalidToNull(cast?.type === "cast_column" ? cast.invalid_to_null : true);
    const trim = item.pipeline.steps.find((step) => step.type === "trim_column");
    setTrimColumn(trim?.type === "trim_column" ? trim.column : "");
    const letterCase = item.pipeline.steps.find((step) => step.type === "change_case");
    setCaseColumn(letterCase?.type === "change_case" ? letterCase.column : "");
    setCaseTarget(letterCase?.type === "change_case" ? letterCase.case : "upper");
    const replace = item.pipeline.steps.find((step) => step.type === "replace_text");
    if (replace?.type === "replace_text") {
      setReplaceColumn(replace.column);
      setReplaceFind(replace.find);
      setReplaceWith(replace.replace);
    } else {
      setReplaceColumn(""); setReplaceFind(""); setReplaceWith("");
    }
    const split = item.pipeline.steps.find((step) => step.type === "split_column");
    if (split?.type === "split_column") {
      setSplitColumn(split.column); setSplitDelimiter(split.delimiter);
      setSplitOutputColumnsText(split.output_columns.join(", ")); setSplitTrim(split.trim);
    } else {
      setSplitColumn(""); setSplitDelimiter("|"); setSplitOutputColumnsText("part_1, part_2"); setSplitTrim(true);
    }
    const merge = item.pipeline.steps.find((step) => step.type === "merge_columns");
    if (merge?.type === "merge_columns") {
      setMergeColumnsText(merge.columns.join(", ")); setMergeAsName(merge.as_name);
      setMergeSeparator(merge.separator); setMergeSkipNulls(merge.skip_nulls);
    } else {
      setMergeColumnsText(""); setMergeAsName("combined"); setMergeSeparator(" "); setMergeSkipNulls(true);
    }
    const datePart = item.pipeline.steps.find((step) => step.type === "date_part");
    if (datePart?.type === "date_part") {
      setDatePartColumn(datePart.column); setDatePartKind(datePart.part); setDatePartAsName(datePart.as_name);
    } else {
      setDatePartColumn(""); setDatePartKind("year_month"); setDatePartAsName("year_month");
    }
    const fillDown = item.pipeline.steps.find((step) => step.type === "fill_down");
    setFillDownText(fillDown?.type === "fill_down" ? fillDown.columns.join(", ") : "");
    setFillUp(fillDown?.type === "fill_down" ? fillDown.up : false);
    const blankRows = item.pipeline.steps.find((step) => step.type === "remove_blank_rows");
    setRemoveBlankRows(blankRows?.type === "remove_blank_rows");
    setRemoveBlankText(blankRows?.type === "remove_blank_rows" ? blankRows.columns.join(", ") : "");
    const extractSaved = item.pipeline.steps.find((step) => step.type === "extract_text");
    setExtract((extractSaved && extractDraft(extractSaved)) || emptyExtractDraft());
    const computedSaved = item.pipeline.steps.find((step) => step.type === "computed_column");
    setComputed((computedSaved && computedDraft(computedSaved)) || emptyComputedDraft());
    const pivotSaved = item.pipeline.steps.find((step) => step.type === "pivot_column");
    setPivot((pivotSaved && pivotDraft(pivotSaved)) || emptyPivotDraft());
    const conditionalSaved = item.pipeline.steps.find((step) => step.type === "conditional_column");
    setConditional((conditionalSaved && conditionalDraft(conditionalSaved)) || emptyConditionalDraft());
    const unpivot = item.pipeline.steps.find((step) => step.type === "unpivot_columns");
    if (unpivot?.type === "unpivot_columns") {
      setUnpivotColumnsText(unpivot.columns.join(", ")); setUnpivotNameColumn(unpivot.name_column);
      setUnpivotValueColumn(unpivot.value_column); setUnpivotKeepNulls(unpivot.keep_nulls);
    } else {
      setUnpivotColumnsText(""); setUnpivotNameColumn("attribute"); setUnpivotValueColumn("value"); setUnpivotKeepNulls(false);
    }
    const fill = item.pipeline.steps.find((step) => step.type === "fill_nulls");
    if (fill?.type === "fill_nulls") {
      setFillNullColumn(fill.column);
      setFillNullValueType(fill.value.type);
      setFillNullValue(String(fill.value.value));
    } else {
      setFillNullColumn("");
      setFillNullValueType("text");
      setFillNullValue("");
    }
    const dedupe = item.pipeline.steps.find((step) => step.type === "remove_duplicates");
    setDedupeColumnsText(dedupe?.type === "remove_duplicates" ? dedupe.columns.join(", ") : "");
    const group = item.pipeline.steps.find((step) => step.type === "group_by");
    if (group?.type === "group_by") {
      setGroupColumnsText(group.columns.join(", "));
      const aggregate = group.aggregates[0];
      if (aggregate) {
        setAggregateFunction(aggregate.function);
        setAggregateColumn(aggregate.column ?? "");
        setAggregateName(aggregate.as_name);
      }
    } else {
      setGroupColumnsText(""); setAggregateColumn("");
    }
    setPreview(null);
  };
  return (
    <section style={{ borderTop: "1px solid var(--border)", marginTop: 16, paddingTop: 12 }}>
      <h4>{tr("로컬 파일 연결")}</h4>
      <p className="muted">{tr("CSV, TSV, Parquet, Excel 파일을 로컬에서 가져오고 필요할 때 다시 불러옵니다. 파일 경로는 .cellx 프로젝트에 이 PC의 로컬 경로로 저장됩니다. CellX가 자동 전송하지 않지만 프로젝트 파일을 공유하면 경로 문자열도 함께 전달될 수 있습니다.")}</p>
      <button disabled={busy} onClick={() => void addConnector()}>{tr("로컬 파일 연결 추가")}</button>
      <p className="muted">{tr("폴더 연결은 폴더에서 패턴에 맞는 파일을 모두 한 데이터 시트로 합치고(source_file 열 추가), 새로 고칠 때 새로 생긴 파일까지 넣습니다. 하위 폴더는 '하위 폴더 포함'을 선택한 연결만 읽습니다.")}</p>
      <div style={{ display: "flex", flexWrap: "wrap", alignItems: "end", gap: 6 }}>
        <label>{tr("파일 패턴")}<input value={folderPattern} onChange={(e) => setFolderPattern(e.target.value)} placeholder="*.csv, sales_*.xlsx" /></label>
        <label>{tr("CSV 인코딩")}
          <select value={folderEncoding} onChange={(e) => setFolderEncoding(e.target.value)}>
            <option value="">{tr("자동 감지")}</option>
            {TEXT_ENCODINGS.map((e) => <option key={e.value} value={e.value}>{e.label}</option>)}
          </select>
        </label>
        <label>{tr("Excel 시트 (비우면 첫 시트)")}<input value={folderSheet} onChange={(e) => setFolderSheet(e.target.value)} /></label>
        <label><input type="checkbox" checked={folderRecursive} onChange={(e) => setFolderRecursive(e.target.checked)} /> {tr("하위 폴더 포함")}</label>
        <button disabled={busy} onClick={() => void addFolderConnector()}>{tr("폴더 연결 추가")}</button>
      </div>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(2, minmax(0, 1fr))", gap: 6, marginTop: 8 }}>
        <label>{tr("API 이름")}<input value={apiName} onChange={(e) => setApiName(e.target.value)} /></label>
        <label>{tr("대상 테이블")}<input value={apiTable} onChange={(e) => setApiTable(e.target.value)} /></label>
        <label style={{ gridColumn: "1 / -1" }}>{tr("REST API URL")}<input value={apiEndpoint} onChange={(e) => setApiEndpoint(e.target.value)} placeholder="https://api.example.com/v1/items" /></label>
        <label>{tr("JSON 배열 경로")}<input value={apiJsonPath} onChange={(e) => setApiJsonPath(e.target.value)} placeholder="data.items" /></label>
        <label>{tr("Bearer 토큰 (선택)")}<input type="password" value={apiToken} onChange={(e) => setApiToken(e.target.value)} autoComplete="new-password" /></label>
      </div>
      <button disabled={busy || !apiEndpoint.trim() || !apiName.trim() || !apiTable.trim()} onClick={() => void connectApi()}>{tr("REST API 연결 및 가져오기")}</button>
      <h4>{tr("데이터베이스 연결")}</h4>
      <p className="muted">{tr("조회 쿼리 하나를 읽기 전용 트랜잭션으로 실행해 결과를 데이터 시트로 가져옵니다. 비밀번호는 OS 자격 증명 저장소에 보관되고, 입력한 서버로만 보냅니다.")}</p>
      <div style={{ display: "grid", gridTemplateColumns: "repeat(2, minmax(0, 1fr))", gap: 6 }}>
        <label style={{ gridColumn: "1 / -1" }}>{tr("데이터베이스 종류")}
          <select value={dbKind} onChange={(e) => setDbKind(e.target.value as "postgres" | "mysql" | "sqlserver")}>
            <option value="postgres">PostgreSQL</option>
            <option value="mysql">MySQL / MariaDB</option>
            <option value="sqlserver">SQL Server</option>
          </select>
        </label>
        <label>{tr("연결 이름")}<input value={dbName} onChange={(e) => setDbName(e.target.value)} /></label>
        <label>{tr("대상 테이블")}<input value={dbTable} onChange={(e) => setDbTable(e.target.value)} /></label>
        <label style={{ gridColumn: "1 / -1" }}>{tr("연결 주소")}<input value={dbAddress} onChange={(e) => setDbAddress(e.target.value)} placeholder={{
          postgres: "postgres://user@db.example.com:5432/sales?sslmode=require",
          mysql: "mysql://user@db.example.com:3306/sales?sslmode=require",
          sqlserver: "sqlserver://user@db.example.com:1433/sales?sslmode=require",
        }[dbKind]} /></label>
        <label style={{ gridColumn: "1 / -1" }}>{tr("비밀번호 (선택)")}<input type="password" value={dbPassword} onChange={(e) => setDbPassword(e.target.value)} autoComplete="new-password" /></label>
        <label style={{ gridColumn: "1 / -1" }}>{tr("조회 쿼리")}<textarea rows={4} value={dbQuery} onChange={(e) => setDbQuery(e.target.value)} placeholder="SELECT * FROM orders WHERE order_date >= '2026-01-01'" /></label>
        <label style={{ gridColumn: "1 / -1" }} title={tr("새로 고칠 때 이 열의 값이 이미 가져온 최댓값보다 큰 행만 가져와 덧붙입니다")}>{tr("증분 키 열 (선택)")}<input value={dbKey} onChange={(e) => setDbKey(e.target.value)} placeholder="id, updated_at" /></label>
      </div>
      <button disabled={busy || !dbAddress.trim() || !dbQuery.trim() || !dbName.trim() || !dbTable.trim()} onClick={() => void connectDb()}>{tr("데이터베이스 연결 및 가져오기")}</button>
      {fetching && <button onClick={() => void api.cancelConnectorFetch(fetching)}>{tr("쿼리 취소")}</button>}
      {sheetPick && (
        <div style={{ display: "flex", alignItems: "center", gap: 6, marginTop: 6 }}>
          <label>
            {tr("시트")}{" "}
            <select
              value={sheetPick.connector.sheet ?? ""}
              onChange={(e) => setSheetPick({ ...sheetPick, connector: { ...sheetPick.connector, sheet: e.target.value } })}
            >
              {sheetPick.sheets.map((s) => (
                <option key={s} value={s}>{s}</option>
              ))}
            </select>
          </label>
          <label className="check">
            <input
              type="checkbox"
              checked={sheetPick.connector.header !== false}
              onChange={(e) => setSheetPick({ ...sheetPick, connector: { ...sheetPick.connector, header: e.target.checked } })}
            />
            {tr("첫 행을 열 이름으로 사용")}
          </label>
          <button disabled={busy} onClick={() => void runBusy(async () => {
            const connector = sheetPick.connector;
            setSheetPick(null);
            await connect(connector);
          })}>{tr("연결")}</button>
          <button disabled={busy} onClick={() => setSheetPick(null)}>{tr("취소")}</button>
        </div>
      )}
      {connectors.map((connector) => (
        <div key={connector.id} style={{ display: "flex", alignItems: "center", gap: 6, marginTop: 6 }}>
          <span style={{ flex: 1 }}>{connector.name} <span className="muted">→ {connector.table_name}{connector.source_type === "local_folder" ? ` · ${connector.pattern ?? "*"}` : ""}{connector.recursive ? ` · ${tr("하위 폴더 포함")}` : ""}</span>
            <span className="muted"> · {(() => {
              const status = connectorStatuses.find((item) => item.id === connector.id);
              return tr(["postgres", "mysql", "sqlserver"].includes(connector.source_type ?? "") ? "DB 연결 설정됨" : connector.source_type === "rest_api" ? "API 연결 설정됨" : !status ? "상태 확인 중" : !status.available ? (connector.source_type === "local_folder" ? "맞는 파일 없음" : "원본 파일 없음") : status.changed ? "파일 변경 감지" : "최신 상태");
            })()}</span>
          </span>
          <select title={tr("자동 새로 고침 간격")} value={connector.refresh_minutes ?? 0} disabled={busy} onChange={(e) => void runBusy(async () => {
            const minutes = Number(e.target.value);
            setConnectors(await api.setConnectorRefresh(connector.id, minutes > 0 ? minutes : null));
          })}>
            <option value={0}>{tr("자동 새로 고침 안 함")}</option>
            {[5, 15, 30, 60, 240, 1440].map((m) => <option key={m} value={m}>{m < 60 ? `${m}${tr("분마다")}` : `${m / 60}${tr("시간마다")}`}</option>)}
          </select>
          <button disabled={busy} onClick={() => void runBusy(async () => {
            let table: TableInfo;
            try {
              table = await cancellable(connector.id, () => api.refreshDataConnector(connector.id, false));
            } catch (cause) {
              const message = errorText(cause);
              if (!message.includes("SCHEMA_DRIFT")) throw cause;
              const detail = message.replace(/^SCHEMA_DRIFT:\\s*/, "");
              if (!window.confirm(detail)) return;
              table = await api.refreshDataConnector(connector.id, true);
            }
            setConnectors(await api.dataConnectors());
            setConnectorStatuses(await api.dataConnectorStatuses());
            await props.onExecuted(table);
          })}>{tr("새로 고침")}</button>
          <button disabled={busy} onClick={() => void runBusy(async () => {
            setConnectors(await api.deleteDataConnector(connector.id));
          })}>{tr("연결 해제")}</button>
        </div>
      ))}
      <h4>{tr("데이터 변환 파이프라인")}</h4>
      <label>{tr("저장된 파이프라인")}
        <select value={selectedId} onChange={(e) => loadSaved(e.target.value)}>
          <option value="">{tr("새 파이프라인")}</option>
          {saved.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select>
      </label>
      {(() => {
        const origin = saved.find((item) => item.id === selectedId)?.power_query;
        if (!origin) return null;
        return (
          <details className="pq-origin">
            <summary>{tr("Power Query에서 가져옴")}: {origin.query}</summary>
            {origin.step_names.some((n) => n) && (
              <ol>
                {origin.step_names.map((n, i) => <li key={i}>{n || tr("(원본 열 이름 맞춤)")}</li>)}
              </ol>
            )}
            {origin.stopped_at && <div className="err-text">{tr("멈춘 단계")}: {origin.stopped_at}</div>}
            <pre className="pq-code">{origin.m_code}</pre>
          </details>
        );
      })()}
      <label>{tr("파이프라인 이름")}
        <input value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <label>{tr("원본 데이터 시트")}
        <select value={source} onChange={(e) => { setSource(e.target.value); setSelectedId(""); setPreview(null); }}>
          {props.tables.map((t) => <option key={t.name} value={t.name}>{t.name}</option>)}
        </select>
      </label>
      <label>{tr("출력 열 (쉼표로 구분)")}
        <input value={columnsText} onChange={(e) => setColumnsText(e.target.value)} placeholder={tr("열 이름, 열 이름")} />
      </label>
      <details>
        <summary>{tr("UNION 데이터 결합")}</summary>
        <label>{tr("추가할 데이터 시트")}
          <select value={unionTable} onChange={(e) => { setUnionTable(e.target.value); if (e.target.value) setIncrementalMode(false); }}>
            <option value="">{tr("결합 안 함")}</option>
            {props.tables.filter((t) => t.name !== source).map((t) => <option key={t.name} value={t.name}>{t.name}</option>)}
          </select>
        </label>
        {unionTable && <label className="check">
          <input type="checkbox" checked={unionAll} onChange={(e) => setUnionAll(e.target.checked)} />
          {tr("중복 행 포함 (UNION ALL)")}
        </label>}
        <p className="muted">{tr("두 데이터 시트의 열 이름과 구성이 같아야 합니다. UNION은 중복 행을 제거하고 UNION ALL은 모두 유지합니다.")}</p>
      </details>
      <details>
        <summary>{tr("고급 필터")}</summary>
        <label>{tr("조건 열")}
          <select value={filterColumn} onChange={(e) => setFilterColumn(e.target.value)}>
            <option value="">{tr("필터 사용 안 함")}</option>
            {(current?.columns ?? []).map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        <label>{tr("조건 유형")}
          <select value={filterMode} onChange={(e) => setFilterMode(e.target.value as typeof filterMode)}>
            <option value="compare">{tr("값 비교")}</option>
            <option value="text_match">{tr("텍스트 일부")}</option>
            <option value="is_null">{tr("NULL인 값")}</option>
            <option value="is_not_null">{tr("NULL이 아닌 값")}</option>
          </select>
        </label>
        {filterMode === "compare" && <>
          <label>{tr("비교 연산자")}
            <select value={filterOperator} onChange={(e) => setFilterOperator(e.target.value as import("./api").CompareOperator)}>
              <option value="equal">{tr("같음 (=)")}</option>
              <option value="not_equal">{tr("다름 (≠)")}</option>
              <option value="greater_than">{tr("초과 (>)")}</option>
              <option value="greater_than_or_equal">{tr("이상 (≥)")}</option>
              <option value="less_than">{tr("미만 (<)")}</option>
              <option value="less_than_or_equal">{tr("이하 (≤)")}</option>
            </select>
          </label>
          <label>{tr("값 형식")}
            <select value={filterValueType} onChange={(e) => {
              const next = e.target.value as typeof filterValueType;
              setFilterValueType(next);
              setFilterValue(next === "boolean" ? "true" : "");
            }}>
              <option value="text">{tr("문자열")}</option>
              <option value="number">{tr("숫자")}</option>
              <option value="boolean">{tr("논리값")}</option>
            </select>
          </label>
          {filterValueType === "boolean"
            ? <label>{tr("필터 값")}
                <select value={filterValue} onChange={(e) => setFilterValue(e.target.value)}>
                  <option value="true">TRUE</option><option value="false">FALSE</option>
                </select>
              </label>
            : <label>{tr("필터 값")}
                <input type={filterValueType === "number" ? "number" : "text"} value={filterValue}
                  onChange={(e) => setFilterValue(e.target.value)} placeholder={tr("비우면 필터 미적용")} />
              </label>}
        </>}
        {filterMode === "text_match" && <>
          <label>{tr("텍스트 조건")}
            <select value={filterTextMode} onChange={(e) => setFilterTextMode(e.target.value as TextMatchMode)}>
              <option value="contains">{tr("포함")}</option>
              <option value="not_contains">{tr("포함하지 않음")}</option>
              <option value="starts_with">{tr("시작 문자")}</option>
              <option value="ends_with">{tr("끝 문자")}</option>
            </select>
          </label>
          <label>{tr("찾을 텍스트")}
            <input value={filterValue} onChange={(e) => setFilterValue(e.target.value)} placeholder={tr("비우면 필터 미적용")} />
          </label>
          <label className="check">
            <input type="checkbox" checked={filterCaseSensitive} onChange={(e) => setFilterCaseSensitive(e.target.checked)} />
            {tr("대/소문자 구분")}
          </label>
        </>}
      </details>
      <details>
        <summary>{tr("데이터 정제")}</summary>
        <label>{tr("형식 바꿀 열")}
          <select value={castColumn} onChange={(e) => setCastColumn(e.target.value)}>
            <option value="">{tr("형식 바꾸기 안 함")}</option>
            {(current?.columns ?? []).map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        {castColumn && <>
          <label>{tr("바꿀 형식")}
            <select value={castTarget} onChange={(e) => setCastTarget(e.target.value as CastType)}>
              {CAST_TYPES.map((type) => <option key={type} value={type}>{castTypeLabel(type)}</option>)}
            </select>
          </label>
          <label className="check">
            <input type="checkbox" checked={castInvalidToNull} onChange={(e) => setCastInvalidToNull(e.target.checked)} />
            {tr("바꿀 수 없는 값은 빈 값(NULL)으로")}
          </label>
        </>}
        <label className="check">
          <input type="checkbox" checked={removeBlankRows} onChange={(e) => setRemoveBlankRows(e.target.checked)} />
          {tr("빈 행 제거 (값이 모두 비었거나 공백뿐인 행)")}
        </label>
        {removeBlankRows && <label>{tr("빈 값인지 볼 열 (쉼표로 구분, 비우면 모든 열)")}
          <input value={removeBlankText} onChange={(e) => setRemoveBlankText(e.target.value)} placeholder={tr("예: 지역, 팀")} />
        </label>}
        <label>{tr("빈 값을 위 행 값으로 채울 열 (쉼표로 구분)")}
          <input value={fillDownText} onChange={(e) => setFillDownText(e.target.value)} placeholder={tr("예: 지역, 팀")} />
        </label>
        {fillDownText.trim() && <label className="check">
          <input type="checkbox" checked={fillUp} onChange={(e) => setFillUp(e.target.checked)} />
          {tr("아래 행 값으로 채우기 (위로 채우기)")}
        </label>}
        <label>{tr("공백 제거 열")}
          <select value={trimColumn} onChange={(e) => setTrimColumn(e.target.value)}>
            <option value="">{tr("공백 제거 안 함")}</option>
            {textColumns.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        <label>{tr("대/소문자 바꿀 열")}
          <select value={caseColumn} onChange={(e) => setCaseColumn(e.target.value)}>
            <option value="">{tr("대/소문자 바꾸지 않음")}</option>
            {textColumns.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        {caseColumn && <label>{tr("바꿀 형태")}
          <select value={caseTarget} onChange={(e) => setCaseTarget(e.target.value as LetterCase)}>
            {LETTER_CASES.map((c) => <option key={c} value={c}>{letterCaseLabel(c)}</option>)}
          </select>
        </label>}
        <ExtractTextForm draft={extract} columns={textColumns.map((c) => c.name)} onChange={setExtract} />
        <label>{tr("문자열 치환 열")}
          <select value={replaceColumn} onChange={(e) => setReplaceColumn(e.target.value)}>
            <option value="">{tr("문자열 치환 안 함")}</option>
            {textColumns.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        {replaceColumn && <>
          <label>{tr("찾을 문자열")}
            <input value={replaceFind} onChange={(e) => setReplaceFind(e.target.value)} />
          </label>
          <label>{tr("바꿀 문자열")}
            <input value={replaceWith} onChange={(e) => setReplaceWith(e.target.value)} />
          </label>
        </>}
        <h5>{tr("열 분할")}</h5>
        <label>{tr("분할 대상 열")}
          <select value={splitColumn} onChange={(e) => setSplitColumn(e.target.value)}>
            <option value="">{tr("분할 안 함")}</option>
            {(current?.columns ?? []).map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        {splitColumn && <>
          <label>{tr("구분자")}
            <input value={splitDelimiter} onChange={(e) => setSplitDelimiter(e.target.value)} />
          </label>
          <label>{tr("결과 열 이름 (쉼표로 구분, 2개 이상)")}
            <input value={splitOutputColumnsText} onChange={(e) => setSplitOutputColumnsText(e.target.value)} />
          </label>
          <label className="check">
            <input type="checkbox" checked={splitTrim} onChange={(e) => setSplitTrim(e.target.checked)} />
            {tr("분할 결과 앞뒤 공백 제거")}
          </label>
        </>}
        <h5>{tr("열 결합")}</h5>
        <label>{tr("결합할 열 이름 (쉼표로 구분)")}
          <input value={mergeColumnsText} onChange={(e) => setMergeColumnsText(e.target.value)} placeholder={tr("열 이름, 열 이름")} />
        </label>
        {mergeColumnsText.trim() && <>
          <label>{tr("결과 열 이름")}
            <input value={mergeAsName} onChange={(e) => setMergeAsName(e.target.value)} />
          </label>
          <label>{tr("구분자")}
            <input value={mergeSeparator} onChange={(e) => setMergeSeparator(e.target.value)} />
          </label>
          <label className="check">
            <input type="checkbox" checked={mergeSkipNulls} onChange={(e) => setMergeSkipNulls(e.target.checked)} />
            {tr("NULL 값은 건너뛰기")}
          </label>
        </>}
        <h5>{tr("날짜 부분 열 추가")}</h5>
        <label>{tr("날짜 열")}
          <select value={datePartColumn} onChange={(e) => setDatePartColumn(e.target.value)}>
            <option value="">{tr("추가 안 함")}</option>
            {(current?.columns ?? []).map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        {datePartColumn && <>
          <label>{tr("날짜 부분")}
            <select value={datePartKind} onChange={(e) => {
              const next = e.target.value as DatePartKind;
              // Keep a name the user typed; follow the part while it is still a default name.
              if (DATE_PART_KINDS.includes(datePartAsName as DatePartKind)) setDatePartAsName(next);
              setDatePartKind(next);
            }}>
              <option value="year_month">{tr("연-월 (2025-03)")}</option>
              <option value="year">{tr("연도")}</option>
              <option value="quarter">{tr("분기")}</option>
              <option value="month">{tr("월")}</option>
              <option value="day">{tr("일")}</option>
              <option value="weekday">{tr("요일 (일요일=1)")}</option>
              <option value="iso_week">{tr("주 (ISO 주차)")}</option>
              <option value="hour">{tr("시")}</option>
            </select>
          </label>
          <label>{tr("결과 열 이름")}
            <input value={datePartAsName} onChange={(e) => setDatePartAsName(e.target.value)} />
          </label>
        </>}
        <ComputedColumnForm draft={computed} columns={(current?.columns ?? []).map((c) => c.name)} onChange={setComputed} />
        <ConditionalColumnForm draft={conditional} columns={(current?.columns ?? []).map((c) => c.name)} onChange={setConditional} />
        <h5>{tr("열 피벗 해제")}</h5>
        <label>{tr("행으로 바꿀 열 이름 (쉼표로 구분)")}
          <input value={unpivotColumnsText} onChange={(e) => setUnpivotColumnsText(e.target.value)} placeholder={tr("예: 1월, 2월, 3월")} />
        </label>
        {unpivotColumnsText.trim() && <>
          <label>{tr("이름 열")}
            <input value={unpivotNameColumn} onChange={(e) => setUnpivotNameColumn(e.target.value)} />
          </label>
          <label>{tr("값 열")}
            <input value={unpivotValueColumn} onChange={(e) => setUnpivotValueColumn(e.target.value)} />
          </label>
          <label className="check">
            <input type="checkbox" checked={unpivotKeepNulls} onChange={(e) => setUnpivotKeepNulls(e.target.checked)} />
            {tr("빈 값(NULL)도 행으로 남기기")}
          </label>
        </>}
        <label>{tr("NULL 대체 열")}
          <select value={fillNullColumn} onChange={(e) => setFillNullColumn(e.target.value)}>
            <option value="">{tr("NULL 대체 안 함")}</option>
            {(current?.columns ?? []).map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        {fillNullColumn && <>
          <label>{tr("대체 값 형식")}
            <select value={fillNullValueType} onChange={(e) => setFillNullValueType(e.target.value as "text" | "number" | "boolean")}>
              <option value="text">{tr("텍스트")}</option><option value="number">{tr("숫자")}</option><option value="boolean">{tr("논리값")}</option>
            </select>
          </label>
          {fillNullValueType === "boolean"
            ? <label>{tr("대체 값")}
                <select value={fillNullValue} onChange={(e) => setFillNullValue(e.target.value)}>
                  <option value="true">TRUE</option><option value="false">FALSE</option>
                </select>
              </label>
            : <label>{tr("대체 값")}
                <input type={fillNullValueType === "number" ? "number" : "text"} value={fillNullValue} onChange={(e) => setFillNullValue(e.target.value)} />
              </label>}
        </>}
        <label>{tr("중복 제거 기준 열 (쉼표 구분)")}
          <input value={dedupeColumnsText} onChange={(e) => setDedupeColumnsText(e.target.value)} placeholder={tr("주문번호, 지역")} />
        </label>
        <p className="muted">{tr("중복 제거는 기준 열 값이 같은 행 중 원본 순서상 첫 행을 유지합니다.")}</p>
      </details>
      <details>
        <summary>{tr("테이블 조인")}</summary>
        <label>{tr("조인할 데이터 시트")}
          <select value={joinTable} onChange={(e) => {
            const table = e.target.value;
            setJoinTable(table);
            setJoinLeft(current?.columns[0]?.name ?? "");
            setJoinRight(props.tables.find((t) => t.name === table)?.columns[0]?.name ?? "");
          }}>
            <option value="">{tr("조인 안 함")}</option>
            {props.tables.filter((t) => t.name !== source).map((t) => <option key={t.name} value={t.name}>{t.name}</option>)}
          </select>
        </label>
        {joinTable && <>
          <label>{tr("원본 조인 열")}
            <select value={joinLeft} onChange={(e) => setJoinLeft(e.target.value)}>
              {(current?.columns ?? []).map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
            </select>
          </label>
          <label>{tr("대상 조인 열")}
            <select value={joinRight} onChange={(e) => setJoinRight(e.target.value)}>
              {(joinedTable?.columns ?? []).map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
            </select>
          </label>
        </>}
      </details>
      <details>
        <summary>{tr("윈도 함수")}</summary>
        <label>{tr("함수")}
          <select value={windowFunction} onChange={(e) => setWindowFunction(e.target.value as WindowFunction)}>
            <option value="row_number">ROW_NUMBER</option>
            <option value="rank">RANK</option>
            <option value="dense_rank">DENSE_RANK</option>
            <option value="lag">LAG</option>
            <option value="lead">LEAD</option>
            <option value="running_sum">RUNNING SUM</option>
            <option value="moving_average">MOVING AVERAGE</option>
            <option value="percent_of_total">{tr("전체 대비 비율")}</option>
          </select>
        </label>
        {["lag", "lead", "running_sum", "moving_average", "percent_of_total"].includes(windowFunction) && <label>{tr("대상 열")}
          <select value={windowColumn} onChange={(e) => { setWindowColumn(e.target.value); if (percentOfTotal && e.target.value) setIncrementalMode(false); }}>
            <option value="">{tr("열 선택")}</option>
            {[...(current?.columns ?? []), ...(joinedTable?.columns ?? [])].map((c, i) => <option key={i} value={c.name}>{c.name}</option>)}
            {percentOfTotal && aggregateOutputs.map((name) => <option key={`agg-${name}`} value={name}>{name}</option>)}
          </select>
        </label>}
        <label>{tr("분할 기준 열 (쉼표 구분)")}
          <input value={windowPartitionText} onChange={(e) => setWindowPartitionText(e.target.value)} placeholder={tr("지역, 상품군")} />
        </label>
        {!percentOfTotal && <><label>{tr("정렬 기준 열")}
          <select value={windowOrderColumn} onChange={(e) => { setWindowOrderColumn(e.target.value); if (e.target.value) setIncrementalMode(false); }}>
            <option value="">{tr("정렬 열 선택")}</option>
            {[...(current?.columns ?? []), ...(joinedTable?.columns ?? [])].map((c, i) => <option key={i} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        <label className="check">
          <input type="checkbox" checked={windowOrderDescending} onChange={(e) => setWindowOrderDescending(e.target.checked)} />
          {tr("내림차순 정렬")}
        </label></>}
        {["lag", "lead", "moving_average"].includes(windowFunction) && <label>{tr("오프셋 / 이전 행 범위")}
          <input type="number" min={1} max={1000000} value={windowOffset} onChange={(e) => setWindowOffset(e.target.value)} />
        </label>}
        <label>{tr("결과 열 이름")}
          <input value={windowAsName} onChange={(e) => setWindowAsName(e.target.value)} />
        </label>
        {percentOfTotal && <p className="muted">{tr("대상 열의 값을 전체 합계(분할 기준 열이 있으면 그 그룹 합계)로 나눕니다. 0.25는 25%입니다. 그룹 집계 결과 열에도 쓸 수 있습니다.")}</p>}
        <p className="muted">{tr("윈도 함수는 파티션과 정렬 순서를 기준으로 행별 순위·이전 값·누적 합계·이동 평균을 계산합니다. 증분 실행은 지원하지 않습니다.")}</p>
      </details>
      <details>
        <summary>{tr("그룹 및 집계")}</summary>
        <label>{tr("그룹 기준 열 (쉼표 구분)")}
          <input value={groupColumnsText} onChange={(e) => setGroupColumnsText(e.target.value)} placeholder={tr("지역, 상품군")} />
        </label>
        <label>{tr("집계 함수")}
          <select value={aggregateFunction} onChange={(e) => setAggregateFunction(e.target.value as AggregateFunction)}>
            {AGGREGATE_FUNCTIONS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
        </label>
        <label>{tr("집계 대상 열")}
          <select value={aggregateColumn} onChange={(e) => setAggregateColumn(e.target.value)}>
            <option value="">{tr("COUNT(*) 또는 미사용")}</option>
            {[...(current?.columns ?? []), ...(joinedTable?.columns ?? [])].map((c, i) => <option key={i} value={c.name}>{c.name}</option>)}
          </select>
        </label>
        <label>{tr("집계 결과 열 이름")}
          <input value={aggregateName} onChange={(e) => setAggregateName(e.target.value)} />
        </label>
      </details>
      <details>
        <summary>{tr("열 피벗")}</summary>
        <PivotColumnForm draft={pivot} columns={(current?.columns ?? []).map((c) => c.name)} busy={busy || !source}
          onChange={setPivot} onLoadValues={loadPivotValues} />
      </details>
      <details open={stepList !== null}>
        <summary>{tr("단계 목록")}{stepList ? ` (${stepList.length})` : ""}</summary>
        {stepList === null ? <>
          <p className="muted">{tr("위 입력란은 단계마다 한 번씩 정해진 순서로 쌓입니다. 순서를 바꾸거나 같은 단계를 여러 번 쓰려면 단계 목록으로 편집하세요.")}</p>
          <button disabled={busy || !source} onClick={() => {
            setError("");
            try { setStepList(buildFormSteps()); } catch (e) { setError(errorText(e)); }
          }}>{tr("단계 목록으로 편집")}</button>
        </> : <>
          <ol className="transform-step-list">
            {stepList.map((step, index) => (
              <li key={index}>
                <span>{describeStep(step)}</span>
                <button title={tr("위로")} aria-label={tr("위로")} disabled={index === 0} onClick={() => setStepList(moveStep(stepList, index, -1))}>↑</button>
                <button title={tr("아래로")} aria-label={tr("아래로")} disabled={index === stepList.length - 1} onClick={() => setStepList(moveStep(stepList, index, 1))}>↓</button>
                {step.type === "sql" && <button title={tr("SQL 편집")} aria-label={tr("SQL 편집")} onClick={() => setSqlEditing(index)}>✎</button>}
                <button title={tr("삭제")} aria-label={tr("삭제")} onClick={() => { setSqlEditing(null); setStepList(stepList.filter((_, i) => i !== index)); }}>✕</button>
              </li>
            ))}
          </ol>
          {!stepList.length && <p className="muted">{tr("단계가 없습니다.")}</p>}
          <label>{tr("추가할 단계")}
            <select value={addKind} onChange={(e) => setAddKind(e.target.value as StepKind)}>
              {LIST_KINDS.map((kind) => <option key={kind} value={kind}>{stepKindLabel(kind)}</option>)}
            </select>
          </label>
          {sqlWriting && <>
            <p className="muted">{tr("앞 단계 결과를 input으로 읽는 SELECT 문입니다. 다른 데이터 시트도 읽을 수 있습니다. 증분 실행은 할 수 없습니다.")}</p>
            <SqlEditor
              key={sqlEditing ?? "new"}
              tables={props.tables}
              step={{
                input: sqlInput,
                preview: previewSqlStep,
                explain: explainSqlStep,
                submitLabel: sqlEditing === null ? tr("SQL 단계 추가") : tr("SQL 단계 바꾸기"),
                onSubmit: submitSqlStep,
                initialSql: sqlEditing === null ? undefined : (stepList[sqlEditing] as { sql?: string } | undefined)?.sql,
              }}
            />
            {sqlEditing !== null && <button onClick={() => setSqlEditing(null)}>{tr("편집 취소")}</button>}
          </>}
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            {addKind !== "sql" && <button disabled={busy || !source} onClick={addListStep}>{tr("위 입력란으로 단계 추가")}</button>}
            <button disabled={busy} onClick={() => { setSqlEditing(null); setStepList(null); }}>{tr("입력란으로 돌아가기")}</button>
          </div>
          <p className="muted">{tr("단계는 목록 순서대로 실행됩니다. 위 입력란에 단계 내용을 넣고 종류를 골라 추가하세요. 입력란으로 돌아가면 목록은 버려집니다.")}</p>
        </>}
      </details>
      <label>{tr("결과 데이터 시트 이름")}
        <input value={output} onChange={(e) => setOutput(e.target.value)} />
      </label>
      <label style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <input type="checkbox" checked={incrementalMode} disabled={!!unionTable || windowActive} onChange={(e) => setIncrementalMode(e.target.checked)} />
        {tr("추가된 행만 증분 실행")}
      </label>
      {incrementalMode && <p className="muted">
        {tr("첫 실행은 전체 결과를 생성하고 이후에는 새로 추가된 행만 처리합니다. 기존 행의 수정·삭제, 파일 재가져오기·새로 고침, 조인·UNION·윈도 함수·집계·정렬·행 제한은 반영하지 않으므로 해당 기능을 사용하면 전체 실행을 사용하세요.")}
      </p>}
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <button disabled={busy || !source} onClick={() => void profileNow()}>{tr("데이터 프로파일")}</button>
        <button disabled={busy || !source} onClick={() => void previewNow()}>{tr("미리보기")}</button>
        <button disabled={busy || !source} onClick={() => void previewStepsNow()}>{tr("단계별 미리보기")}</button>
        <button disabled={busy || !source} onClick={() => void saveNow()}>{tr("저장")}</button>
        <button disabled={busy || !selectedId} onClick={() => void executeNow()}>{incrementalMode ? tr("증분 실행") : tr("새 데이터 시트로 실행")}</button>
        {job && (job.status === "queued" || job.status === "running" || job.status === "cancelling") && <button onClick={() => {
          void api.cancelTransformJob(job.id).then(setJob).catch((e) => setError(errorText(e)));
        }}>{tr("실행 취소")}</button>}
        {selectedId && <button disabled={busy} onClick={() => void runBusy(async () => {
          const list = await api.deleteTransformPipeline(selectedId);
          setSaved(list); setSelectedId(""); setPreview(null);
        })}>{tr("삭제")}</button>}
      </div>
      {error && <p role="alert" style={{ color: "var(--danger, #b42318)" }}>{error}</p>}
      {job && <p className="muted" role="status">{tr("백그라운드 작업:")} {job.phase}{job.status === "failed" && job.error ? ` · ${job.error}` : ""}</p>}
      {jobHistory.length > 0 && <details>
        <summary>{tr("최근 변환 실행 이력")} ({jobHistory.length})</summary>
        <div style={{ overflow: "auto", maxHeight: 220 }}>
          <table>
            <thead><tr><th>{tr("실행 시각")}</th><th>{tr("파이프라인")}</th><th>{tr("대상 시트")}</th><th>{tr("실행 방식")}</th><th>{tr("상태")}</th><th>{tr("결과 행")}</th><th>{tr("오류")}</th><th>{tr("작업")}</th></tr></thead>
            <tbody>{jobHistory.map((item) => <tr key={item.id}>
              <td>{new Date(item.started_at_ms).toLocaleString()}</td>
              <td>{saved.find((entry) => entry.id === item.pipeline_id)?.name ?? item.pipeline_id}</td>
              <td>{item.output_table}</td><td>{item.incremental ? tr("증분") : tr("전체")}</td><td>{item.status}</td>
              <td>{(item.result_rows ?? item.result?.rows)?.toLocaleString() ?? "—"}</td>
              <td>{item.error ?? "—"}</td>
              <td><button disabled={busy || item.status === "queued" || item.status === "running" || item.status === "cancelling" || !item.pipeline}
                onClick={() => void runBusy(() => runPipeline(item.pipeline_id, item.output_table, item.incremental, item.pipeline))}>{tr("다시 실행")}</button></td>
            </tr>)}</tbody>
          </table>
        </div>
      </details>}
      {source && <QualityPanel table={source} columns={current?.columns ?? []} onSaved={props.onExecuted} />}
      {profile && profile.table === source && <div>
        <p className="muted">{tr("데이터 프로파일")} · {profile.row_count.toLocaleString()} {tr("행")} · {profile.columns.length} {tr("열")}</p>
        <div style={{ overflow: "auto", maxHeight: 220 }}>
          <table>
            <thead><tr><th>{tr("열")}</th><th>{tr("형식")}</th><th>NULL</th><th>{tr("빈 문자열")}</th><th>{tr("고유값")}</th><th>{tr("최솟값")}</th><th>{tr("최댓값")}</th></tr></thead>
            <tbody>{profile.columns.map((column) => {
              const display = (value: typeof column.min) => value == null || value.t === "Empty" ? "—" : value.t === "Number" || value.t === "Bool" ? String(value.v) : value.v;
              return <tr key={column.name}>
                <td>{column.name}</td><td>{column.sql_type}</td>
                <td>{column.null_count.toLocaleString()}</td><td>{column.empty_count.toLocaleString()}</td>
                <td>{column.distinct_count.toLocaleString()}</td><td>{display(column.min)}</td><td>{display(column.max)}</td>
              </tr>;
            })}</tbody>
          </table>
        </div>
      </div>}
      {stepPreviews.length > 0 && <div>
        <p className="muted">{tr("단계별 결과")}</p>
        {stepPreviews.map(({ step, preview: result }) => (
          <details key={step}>
            <summary>{tr("단계")} {step} · {result.rows.length}{tr("행")}{result.truncated ? " " + tr("이상") : ""} · {result.columns.length}{tr("열")}</summary>
            <div style={{ overflow: "auto", maxHeight: 160 }}>
              <table><thead><tr>{result.columns.map((column) => <th key={column}>{column}</th>)}</tr></thead>
                <tbody>{result.rows.slice(0, 10).map((row, rowIndex) => <tr key={rowIndex}>{row.map((value, colIndex) => <td key={colIndex}>{value.t === "Empty" ? "" : value.t === "Number" ? value.v : value.t === "Bool" ? String(value.v) : value.v}</td>)}</tr>)}</tbody>
              </table>
            </div>
          </details>
        ))}
      </div>}
      {preview && <>
        <p className="muted">{tr("미리보기:")} {preview.rows.length}{tr("행")}{preview.truncated ? " " + tr("이상") : ""} · {preview.columns.length}{tr("열")}</p>
        <div style={{ overflow: "auto", maxHeight: 220 }}>
          <table><thead><tr>{preview.columns.map((c) => <th key={c}>{c}</th>)}</tr></thead>
            <tbody>{preview.rows.map((row, i) => <tr key={i}>{row.map((v, j) => <td key={j}>{v.t === "Empty" ? "" : v.t === "Number" ? v.v : v.t === "Bool" ? String(v.v) : v.v}</td>)}</tr>)}</tbody>
          </table>
        </div>
      </>}
    </section>
  );
}
