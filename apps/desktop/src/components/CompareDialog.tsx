// 검토 → 통합 문서 비교: two xlsx files (or a file and the open workbook)
// side by side, like Excel's Spreadsheet Compare (docs/design/workbook-compare.md).
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import { errorText, api } from "../api";
import type { CellDiff, CompareReport, SheetDiff, WindowCell } from "../api";
import {
  DIFF_CLASS,
  DIFF_LABELS,
  FORMAT_PART_LABELS,
  RULE_CHANGE_LABELS,
  RULE_KIND_LABELS,
  colName,
  diffAnchor,
  flatDiffs,
  pairedRow,
  rowSegments,
  sheetDiffCount,
  sideKey,
  visibleDiffs,
  windowStart,
} from "../compare";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

const WIN_ROWS = 12;
const WIN_COLS = 8;
const XLSX = [{ name: "Excel", extensions: ["xlsx", "xlsm"] }];

const baseName = (p: string) => p.split(/[\\/]/).pop() ?? p;

interface SideGrid {
  /** Row number of each shown row on this side; null where the other side has a row with no counterpart. */
  rows: (number | null)[];
  /** Column of each shown column on this side; null likewise. */
  cols: (number | null)[];
  /** Cells by `row:col`. */
  cells: Map<string, WindowCell>;
}

/** Reads the shown cells of one side, a block of consecutive rows and columns per call. */
async function loadSide(side: "old" | "new", sheet: number | undefined, rows: (number | null)[], cols: (number | null)[]): Promise<SideGrid> {
  const cells = new Map<string, WindowCell>();
  if (sheet !== undefined) {
    for (const [a, b] of rowSegments(rows)) {
      for (const [c, d] of rowSegments(cols)) {
        const got = await api.compareCells(side, sheet, [a, b], [c, d]);
        got.forEach((r, i) => r.forEach((cell, j) => cells.set(`${a + i}:${c + j}`, cell)));
      }
    }
  }
  return { rows, cols, cells };
}

function Grid(props: { title: string; grid: SideGrid | null; marks: Map<string, string>; current: string | null; rowMarks: Set<number>; colMarks: Set<number>; rowClass: string }) {
  const cols = props.grid?.cols ?? [];
  return (
    <div className="cmp-side">
      <div className="cmp-side-title" title={props.title}>{props.title}</div>
      <table className="cmp-grid">
        <thead>
          <tr>
            <th />
            {cols.map((c, j) => (
              <th key={j} className={c === null ? "cmp-gap" : props.colMarks.has(c) ? props.rowClass : ""}>
                {c === null ? "" : colName(c)}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {(props.grid?.rows ?? []).map((r, i) => {
            return (
              <tr key={i} className={r === null ? "cmp-gap" : props.rowMarks.has(r) ? props.rowClass : ""}>
                <th>{r ?? ""}</th>
                {cols.map((c, j) => {
                  const key = `${r}:${c}`;
                  const cell = r === null || c === null ? undefined : props.grid!.cells.get(key);
                  const gap = c === null ? "cmp-gap" : props.colMarks.has(c) ? props.rowClass : "";
                  const cls = [gap, props.marks.get(key) ?? "", props.current === key ? "cmp-current" : ""].join(" ").trim();
                  return (
                    <td key={j} className={cls} title={cell?.input || undefined}>
                      {cell?.text ?? ""}
                    </td>
                  );
                })}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

export function CompareDialog(props: { bookPath: string | null; onClose(): void }) {
  const [oldPath, setOldPath] = useState("");
  const [newPath, setNewPath] = useState<string | null>(null);
  const [align, setAlign] = useState(true);
  const [formats, setFormats] = useState(true);
  const [report, setReport] = useState<CompareReport | null>(null);
  const [sheetIdx, setSheetIdx] = useState(0);
  const [pos, setPos] = useState(0);
  const [grids, setGrids] = useState<{ old: SideGrid | null; new: SideGrid | null } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => () => void api.compareClose().catch(() => undefined), []);

  const pick = async (set: (p: string) => void) => {
    const p = await openDialog({ multiple: false, filters: XLSX });
    if (p && !Array.isArray(p)) set(p);
  };

  const [saved, setSaved] = useState("");
  // 차이 보고서 xlsx or the new workbook with its differences colored.
  const exportAs = async (kind: "report" | "marked") => {
    const stem = baseName(newPath ?? props.bookPath ?? "Book1").replace(/\.[^.]+$/, "");
    const path = await saveDialog({ defaultPath: `${stem}-${kind === "report" ? tr("비교 보고서") : tr("차이 표시")}.xlsx`, filters: [{ name: "Excel", extensions: ["xlsx"] }] });
    if (!path) return;
    setError("");
    setSaved("");
    try {
      await api.compareExport(kind, path);
      setSaved(`${tr("저장했습니다:")} ${baseName(path)}`);
    } catch (e) {
      setError(errorText(e));
    }
  };

  const run = async () => {
    setBusy(true);
    setError("");
    try {
      const r = await api.compareWorkbooks(oldPath, newPath, true, align);
      setReport(r);
      setSaved("");
      const first = r.sheets.findIndex((s) => s.status !== "same");
      setSheetIdx(Math.max(0, first));
      setPos(0);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const sheet: SheetDiff | undefined = report?.sheets[sheetIdx];
  const diffs = useMemo(() => (sheet ? visibleDiffs(sheet, formats) : []), [sheet, formats]);
  const all = useMemo(() => (report ? flatDiffs(report, formats) : []), [report, formats]);
  const current: CellDiff | undefined = diffs[pos];

  // Reads both sides around the current difference.
  useEffect(() => {
    if (!sheet) return setGrids(null);
    let stale = false;
    const anchor = current ? diffAnchor(current) : { side: "new" as const, row: 1, col: 1 };
    const start = windowStart(anchor.row, anchor.col, WIN_ROWS, WIN_COLS);
    const own = Array.from({ length: WIN_ROWS }, (_, i) => start.row + i);
    const ownCols = Array.from({ length: WIN_COLS }, (_, i) => start.col + i);
    const other = anchor.side === "new" ? "old" : "new";
    const unpairedOwn = anchor.side === "new" ? sheet.inserted_rows : sheet.deleted_rows;
    const unpairedOwnCols = (anchor.side === "new" ? sheet.inserted_cols : sheet.deleted_cols) ?? [];
    const otherRows = own.map((r) => pairedRow(sheet.row_runs, anchor.side, r, unpairedOwn));
    const otherCols = ownCols.map((c) => pairedRow(sheet.col_runs ?? [], anchor.side, c, unpairedOwnCols));
    const index = (s: "old" | "new") => (s === "old" ? sheet.old_index : sheet.new_index);
    void (async () => {
      try {
        const [a, b] = await Promise.all([loadSide(anchor.side, index(anchor.side), own, ownCols), loadSide(other, index(other), otherRows, otherCols)]);
        if (!stale) setGrids(anchor.side === "new" ? { new: a, old: b } : { old: a, new: b });
      } catch (e) {
        if (!stale) setError(errorText(e));
      }
    })();
    return () => {
      stale = true;
    };
  }, [sheet, current]);

  const marks = useMemo(() => {
    const o = new Map<string, string>();
    const n = new Map<string, string>();
    for (const d of diffs) {
      const ok = sideKey(d, "old");
      const nk = sideKey(d, "new");
      if (ok) o.set(ok, DIFF_CLASS[d.kind]);
      if (nk) n.set(nk, DIFF_CLASS[d.kind]);
    }
    return { o, n };
  }, [diffs]);

  /** Moves through every listed difference, across sheets. */
  const step = (by: number) => {
    const at = all.findIndex((f) => f.sheet === sheetIdx && f.diff === current);
    const next = all[(at < 0 ? (by > 0 ? -1 : 0) : at) + by];
    if (!next) return;
    setSheetIdx(next.sheet);
    setPos(visibleDiffs(report!.sheets[next.sheet], formats).indexOf(next.diff));
  };

  const newLabel = newPath ? baseName(newPath) : props.bookPath ? `${baseName(props.bookPath)} (${tr("열린 통합 문서")})` : tr("열린 통합 문서");
  const statusLabel = (s: SheetDiff) =>
    s.status === "added" ? tr("새 시트") : s.status === "removed" ? tr("없어진 시트") : s.status === "same" ? tr("같음") : String(sheetDiffCount(s, formats));

  return (
    <Modal title={tr("통합 문서 비교")} wide onClose={props.onClose}>
      <div className="modal-body cmp-body">
        <div className="cmp-files">
          <label>
            {tr("이전")}
            <span className="cmp-path" title={oldPath}>{oldPath ? baseName(oldPath) : tr("파일을 고르세요")}</span>
            <button onClick={() => void pick(setOldPath)}>{tr("찾아보기...")}</button>
          </label>
          <label>
            {tr("새")}
            <span className="cmp-path" title={newPath ?? ""}>{newLabel}</span>
            <button onClick={() => void pick(setNewPath)}>{tr("찾아보기...")}</button>
            {newPath && <button onClick={() => setNewPath(null)}>{tr("열린 통합 문서")}</button>}
          </label>
          <label className="rcheck">
            <input type="checkbox" checked={align} onChange={(e) => setAlign(e.target.checked)} /> {tr("삽입·삭제된 행·열 맞추기")}
          </label>
          <button className="primary" disabled={busy || !oldPath} onClick={() => void run()}>{busy ? tr("비교 중…") : tr("비교")}</button>
        </div>
        {error && <p className="error">{error}</p>}
        {report && (
          <>
            <div className="cmp-summary">
              {report.sheets.every((s) => s.status === "same") && report.rules.length === 0 ? (
                <span>{tr("두 통합 문서가 같습니다.")}</span>
              ) : (
                <span>
                  {tr("셀 차이")} {all.length.toLocaleString()} · {tr("삽입된 행")} {report.counts.inserted_rows} · {tr("삭제된 행")} {report.counts.deleted_rows} · {tr("삽입된 열")} {report.counts.inserted_cols ?? 0} · {tr("삭제된 열")} {report.counts.deleted_cols ?? 0}
                  {report.rules.length > 0 && ` · ${tr("규칙 차이")} ${report.rules.length}`}
                  {report.truncated && ` · ${tr("목록은 상한까지만 표시합니다")}`}
                </span>
              )}
              <label className="rcheck">
                <input type="checkbox" checked={formats} onChange={(e) => (setFormats(e.target.checked), setPos(0))} /> {tr("서식 차이 표시")}
              </label>
              <button disabled={all.length === 0} onClick={() => step(-1)} title={tr("이전 차이")}>▲ {tr("이전 차이")}</button>
              <button disabled={all.length === 0} onClick={() => step(1)} title={tr("다음 차이")}>▼ {tr("다음 차이")}</button>
              <button onClick={() => void exportAs("report")} title={tr("요약, 시트별 차이 목록, 규칙 차이를 xlsx로 저장합니다")}>{tr("보고서 내보내기...")}</button>
              <button onClick={() => void exportAs("marked")} title={tr("새 통합 문서의 사본에서 차이를 색으로 표시하고 이전 내용을 메모로 남깁니다")}>{tr("색칠한 사본 저장...")}</button>
              {saved && <span className="muted">{saved}</span>}
            </div>
            <div className="cmp-main">
              <table className="cf-table cmp-sheets">
                <thead>
                  <tr>
                    <th>{tr("시트")}</th>
                    <th>{tr("차이")}</th>
                  </tr>
                </thead>
                <tbody>
                  {report.sheets.map((s, i) => (
                    <tr key={`${s.name}-${i}`} className={i === sheetIdx ? "on" : ""} tabIndex={0} onClick={() => (setSheetIdx(i), setPos(0))}>
                      <td>{s.name}</td>
                      <td>{statusLabel(s)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <div className="cmp-view">
                {sheet && !sheet.aligned && <p className="muted">{tr("시트가 커서 행·열을 맞추지 않고 위치대로 비교했습니다.")}</p>}
                <div className="cmp-grids">
                  <Grid title={`${tr("이전")}: ${baseName(oldPath)}`} grid={grids?.old ?? null} marks={marks.o} current={current ? sideKey(current, "old") : null} rowMarks={new Set(sheet?.deleted_rows)} colMarks={new Set(sheet?.deleted_cols)} rowClass="cmp-removed" />
                  <Grid title={`${tr("새")}: ${newLabel}`} grid={grids?.new ?? null} marks={marks.n} current={current ? sideKey(current, "new") : null} rowMarks={new Set(sheet?.inserted_rows)} colMarks={new Set(sheet?.inserted_cols)} rowClass="cmp-added" />
                </div>
                <div className="cmp-list">
                  <table className="cf-table">
                    <thead>
                      <tr>
                        <th>{tr("셀")}</th>
                        <th>{tr("종류")}</th>
                        <th>{tr("이전")}</th>
                        <th>{tr("새")}</th>
                        <th>{tr("영향")}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {diffs.length === 0 && (
                        <tr>
                          <td colSpan={5} className="muted">{tr("이 시트에는 차이가 없습니다.")}</td>
                        </tr>
                      )}
                      {diffs.map((d, i) => (
                        <tr key={i} className={i === pos ? "on" : ""} tabIndex={0} onClick={() => setPos(i)}>
                          <td>{d.cell}</td>
                          <td>
                            {tr(DIFF_LABELS[d.kind])}
                            {d.format?.length ? ` (${d.format.map((f) => tr(FORMAT_PART_LABELS[f] ?? f)).join(", ")})` : ""}
                          </td>
                          <td title={d.old?.value}>{d.old?.input ?? ""}</td>
                          <td title={d.new?.value}>{d.new?.input ?? ""}</td>
                          <td title={tr("이 입력에 기대는 수식 수")}>{d.impact ?? ""}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </div>
            </div>
            {report.rules.length > 0 && (
              <div className="cmp-list cmp-rules">
                <table className="cf-table">
                  <thead>
                    <tr>
                      <th>{tr("규칙")}</th>
                      <th>{tr("종류")}</th>
                      <th>{tr("시트")}</th>
                      <th>{tr("이전")}</th>
                      <th>{tr("새")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {report.rules.map((r, i) => (
                      <tr key={i}>
                        <td>{tr(RULE_KIND_LABELS[r.kind])}</td>
                        <td>{tr(RULE_CHANGE_LABELS[r.change])}</td>
                        <td>{r.sheet ?? ""}</td>
                        <td title={r.old?.rule}>{r.old ? `${r.old.range} ${r.old.rule}` : ""}</td>
                        <td title={r.new?.rule}>{r.new ? `${r.new.range} ${r.new.rule}` : ""}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            <div className="cmp-legend">
              <span className="cmp-added">{tr("추가")}</span>
              <span className="cmp-removed">{tr("삭제")}</span>
              <span className="cmp-value">{tr("값 변경")}</span>
              <span className="cmp-formula">{tr("수식 변경")}</span>
              <span className="cmp-format">{tr("서식만 변경")}</span>
            </div>
          </>
        )}
      </div>
    </Modal>
  );
}
