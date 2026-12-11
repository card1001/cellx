// 검토 → 통합 문서 비교: two xlsx files (or a file and the open workbook)
// side by side, like Excel's Spreadsheet Compare (docs/design/workbook-compare.md).
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useState } from "react";
import { api } from "../api";
import type { CellDiff, CompareReport, SheetDiff, WindowCell } from "../api";
import {
  DIFF_CLASS,
  DIFF_LABELS,
  FORMAT_PART_LABELS,
  colName,
  diffAnchor,
  flatDiffs,
  pairedRow,
  rowSegments,
  sheetDiffCount,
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
  cells: Map<number, WindowCell[]>;
}

/** Reads the shown rows of one side, a run of consecutive rows per call. */
async function loadSide(side: "old" | "new", sheet: number | undefined, rows: (number | null)[], col: number): Promise<SideGrid> {
  const cells = new Map<number, WindowCell[]>();
  if (sheet !== undefined) {
    for (const [a, b] of rowSegments(rows)) {
      const got = await api.compareCells(side, sheet, [a, b], [col, col + WIN_COLS - 1]);
      got.forEach((r, i) => cells.set(a + i, r));
    }
  }
  return { rows, cells };
}

function Grid(props: { title: string; grid: SideGrid | null; col: number; marks: Map<string, string>; current: string | null; rowMarks: Set<number>; rowClass: string }) {
  const cols = Array.from({ length: WIN_COLS }, (_, i) => props.col + i);
  return (
    <div className="cmp-side">
      <div className="cmp-side-title" title={props.title}>{props.title}</div>
      <table className="cmp-grid">
        <thead>
          <tr>
            <th />
            {cols.map((c) => (
              <th key={c}>{colName(c)}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {(props.grid?.rows ?? []).map((r, i) => {
            const cells = r === null ? undefined : props.grid!.cells.get(r);
            return (
              <tr key={i} className={r === null ? "cmp-gap" : props.rowMarks.has(r) ? props.rowClass : ""}>
                <th>{r ?? ""}</th>
                {cols.map((c, j) => {
                  const key = `${r}:${c}`;
                  const cell = cells?.[j];
                  const cls = [props.marks.get(key) ?? "", props.current === key ? "cmp-current" : ""].join(" ").trim();
                  return (
                    <td key={c} className={cls} title={cell?.input || undefined}>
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
  const [grids, setGrids] = useState<{ old: SideGrid | null; new: SideGrid | null; col: number } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => () => void api.compareClose().catch(() => undefined), []);

  const pick = async (set: (p: string) => void) => {
    const p = await openDialog({ multiple: false, filters: XLSX });
    if (p && !Array.isArray(p)) set(p);
  };

  const run = async () => {
    setBusy(true);
    setError("");
    try {
      const r = await api.compareWorkbooks(oldPath, newPath, true, align);
      setReport(r);
      const first = r.sheets.findIndex((s) => s.status !== "same");
      setSheetIdx(Math.max(0, first));
      setPos(0);
    } catch (e) {
      setError(String(e));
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
    const anchor = current ? diffAnchor(current) : { side: "new" as const, row: 1 };
    const start = windowStart(anchor.row, current?.col ?? 1, WIN_ROWS, WIN_COLS);
    const own = Array.from({ length: WIN_ROWS }, (_, i) => start.row + i);
    const other = anchor.side === "new" ? "old" : "new";
    const unpairedOwn = anchor.side === "new" ? sheet.inserted_rows : sheet.deleted_rows;
    const otherRows = own.map((r) => pairedRow(sheet.row_runs, anchor.side, r, unpairedOwn));
    const index = (s: "old" | "new") => (s === "old" ? sheet.old_index : sheet.new_index);
    void (async () => {
      try {
        const [a, b] = await Promise.all([loadSide(anchor.side, index(anchor.side), own, start.col), loadSide(other, index(other), otherRows, start.col)]);
        if (!stale) setGrids(anchor.side === "new" ? { new: a, old: b, col: start.col } : { old: a, new: b, col: start.col });
      } catch (e) {
        if (!stale) setError(String(e));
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
      if (d.old) o.set(`${d.old.row}:${d.col}`, DIFF_CLASS[d.kind]);
      if (d.new) n.set(`${d.new.row}:${d.col}`, DIFF_CLASS[d.kind]);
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
            <input type="checkbox" checked={align} onChange={(e) => setAlign(e.target.checked)} /> {tr("삽입·삭제된 행 맞추기")}
          </label>
          <button className="primary" disabled={busy || !oldPath} onClick={() => void run()}>{busy ? tr("비교 중…") : tr("비교")}</button>
        </div>
        {error && <p className="error">{error}</p>}
        {report && (
          <>
            <div className="cmp-summary">
              {report.sheets.every((s) => s.status === "same") ? (
                <span>{tr("두 통합 문서가 같습니다.")}</span>
              ) : (
                <span>
                  {tr("셀 차이")} {all.length.toLocaleString()} · {tr("삽입된 행")} {report.counts.inserted_rows} · {tr("삭제된 행")} {report.counts.deleted_rows}
                  {report.truncated && ` · ${tr("목록은 상한까지만 표시합니다")}`}
                </span>
              )}
              <label className="rcheck">
                <input type="checkbox" checked={formats} onChange={(e) => (setFormats(e.target.checked), setPos(0))} /> {tr("서식 차이 표시")}
              </label>
              <button disabled={all.length === 0} onClick={() => step(-1)} title={tr("이전 차이")}>▲ {tr("이전 차이")}</button>
              <button disabled={all.length === 0} onClick={() => step(1)} title={tr("다음 차이")}>▼ {tr("다음 차이")}</button>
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
                {sheet && !sheet.aligned && <p className="muted">{tr("시트가 커서 행을 맞추지 않고 위치대로 비교했습니다.")}</p>}
                <div className="cmp-grids">
                  <Grid title={`${tr("이전")}: ${baseName(oldPath)}`} grid={grids?.old ?? null} col={grids?.col ?? 1} marks={marks.o} current={current?.old ? `${current.old.row}:${current.col}` : null} rowMarks={new Set(sheet?.deleted_rows)} rowClass="cmp-removed" />
                  <Grid title={`${tr("새")}: ${newLabel}`} grid={grids?.new ?? null} col={grids?.col ?? 1} marks={marks.n} current={current?.new ? `${current.new.row}:${current.col}` : null} rowMarks={new Set(sheet?.inserted_rows)} rowClass="cmp-added" />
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
