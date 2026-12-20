import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import {
  api,
  errorText,
  type CardAggregate,
  type Chart,
  type ChartData,
  type Dashboard,
  type DashboardItem,
  type DashboardItemView,
  type Measure,
  type PivotDef,
  type TableInfo,
} from "../api";
import { cardFilterNotice, dashboardSvg, exportItem, isActiveFilter, PAGE_HEIGHT, svgToPng, type SvgPage } from "../dashboardExport";
import { tr } from "../i18n";
import { ChartSvg } from "./Chart";
import { DashboardFilters } from "./DashboardFilters";
import { DashboardEdits } from "../dashboardEdits";

const AGGREGATES: [CardAggregate, string][] = [
  ["sum", "합계"],
  ["count", "개수"],
  ["count_distinct", "고유 개수"],
  ["average", "평균"],
  ["min", "최솟값"],
  ["max", "최댓값"],
];

type NewKind = "card" | "chart" | "pivot";

/** One chart as the dashboard draws it: the chart's own settings, its current data. */
function DashboardChart(props: { chart: Chart | undefined; refresh: unknown; width: number }) {
  const [data, setData] = useState<ChartData | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!props.chart) return;
    let live = true;
    api.chartData(props.chart.id).then((d) => live && (setData(d), setError(null))).catch((e) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [props.chart?.id, props.refresh]);
  if (!props.chart) return <p className="muted">{tr("차트가 삭제되었습니다")}</p>;
  if (error) return <p className="error">{error}</p>;
  if (!data) return <p className="muted">…</p>;
  const c = props.chart;
  return (
    <ChartSvg
      kind={c.kind}
      data={data}
      width={props.width}
      height={240}
      legend={c.legend}
      trendline={c.trendline}
      seriesKinds={c.series_kinds}
      secondaryAxisSeries={c.secondary_axis_series}
      secondaryAxisMin={c.secondary_axis_min}
      secondaryAxisMax={c.secondary_axis_max}
    />
  );
}

/**
 * Dashboards: cards with one number from a data sheet, and the workbook's
 * charts and pivot tables, on a four-column grid. Shown values are read again
 * whenever the workbook's data changes (`refresh`).
 */
export function DashboardView(props: {
  /** The dashboard on screen (its tab); 0 when there is none yet. */
  selected: number;
  onSelect(id: number): void;
  /** A dashboard was added, changed or deleted. */
  onChanged(): void;
  tables: TableInfo[];
  sheetCount: number;
  refresh: unknown;
  onBeforePrint(): void;
}) {
  const [dashboards, setDashboards] = useState<Dashboard[]>([]);
  const [edits] = useState(() => new DashboardEdits(api, setDashboards));
  const selected = props.selected;
  const [views, setViews] = useState<DashboardItemView[]>([]);
  const [charts, setCharts] = useState<Chart[]>([]);
  const [pivots, setPivots] = useState<PivotDef[]>([]);
  const [measures, setMeasures] = useState<Measure[]>([]);
  const [modelFields, setModelFields] = useState<string[]>([]);
  const [editing, setEditing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  // Counts the workbook's data changes, so charts know to read their data again.
  const [version, setVersion] = useState(0);
  useEffect(() => setVersion((v) => v + 1), [props.refresh]);
  // New item form.
  const [kind, setKind] = useState<NewKind>("card");
  const [title, setTitle] = useState("");
  const [table, setTable] = useState("");
  const [measureName, setMeasureName] = useState("");
  const [aggregate, setAggregate] = useState<CardAggregate>("sum");
  const [column, setColumn] = useState("");
  const [filterColumn, setFilterColumn] = useState("");
  const [filterValues, setFilterValues] = useState("");
  const [prefix, setPrefix] = useState("");
  const [suffix, setSuffix] = useState("");
  const [decimals, setDecimals] = useState(0);
  const [objectId, setObjectId] = useState(0);
  const [span, setSpan] = useState(1);

  const current = dashboards.find((d) => d.id === selected);
  const filtered = current?.filters?.some(isActiveFilter);
  const measure = measures.find((m) => m.name === measureName);
  const tableInfo = props.tables.find((t) => t.name === (table || props.tables[0]?.name));

  const run = async (job: () => Promise<void>) => {
    setError(null);
    try {
      await job();
    } catch (e) {
      setError(errorText(e));
    }
  };

  useEffect(() => {
    void run(async () => {
      await edits.refresh();
      const all: Chart[] = [];
      for (let sheet = 0; sheet < props.sheetCount; sheet += 1) all.push(...(await api.charts(sheet)));
      setCharts(all);
      setPivots(await api.listPivots());
      const list2 = await api.measures();
      setMeasures(list2);
      // Condition columns of a measure card: any table the measure reaches.
      setModelFields(list2.length ? await api.pivotFields({ kind: "Model" }, 0) : []);
    });
  }, [props.sheetCount, props.refresh]);

  useEffect(() => {
    if (!selected) {
      setViews([]);
      return;
    }
    let live = true;
    api.dashboardView(selected).then((v) => live && setViews(v)).catch((e) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [selected, props.refresh, tick, current]);

  const save = (update: (latest: Dashboard) => Dashboard) => {
    const saving = edits.edit(selected, update);
    if (saving) void run(async () => {
      try { await saving; } finally { props.onChanged(); }
    });
  };

  const addItem = () => {
    if (!current) return;
    let item: DashboardItem;
    if (kind === "card") {
      const tableName = table || props.tables[0]?.name || "";
      const values = filterValues.split(",").map((v) => v.trim()).filter(Boolean);
      item = {
        span,
        widget: measure ? {
          type: "card",
          title: title.trim() || measure.name,
          table: measure.table,
          column: null,
          aggregate: "sum",
          measure: measure.name,
          filter: filterColumn && values.length ? { column: filterColumn, values } : null,
          prefix,
          suffix,
          decimals,
        } : {
          type: "card",
          title: title.trim() || `${tr(AGGREGATES.find((a) => a[0] === aggregate)?.[1] ?? "")} ${column}`.trim(),
          table: tableName,
          column: aggregate === "count" && !column ? null : column || tableInfo?.columns[0]?.name || null,
          aggregate,
          filter: filterColumn && values.length ? { column: filterColumn, values } : null,
          prefix,
          suffix,
          decimals,
        },
      };
    } else if (kind === "chart") {
      const id = objectId || charts[0]?.id;
      if (!id) return setError(tr("통합 문서에 차트가 없습니다"));
      item = { span: Math.max(span, 2), widget: { type: "chart", chart_id: id } };
    } else {
      const id = objectId || pivots[0]?.id;
      if (!id) return setError(tr("통합 문서에 피벗 테이블이 없습니다"));
      item = { span: Math.max(span, 2), widget: { type: "pivot", pivot_id: id } };
    }
    save((d) => ({ ...d, items: [...d.items, item] }));
    setTitle("");
  };

  const move = (index: number, by: number) => {
    if (!current) return;
    const items = [...current.items];
    const target = index + by;
    if (target < 0 || target >= items.length) return;
    [items[index], items[target]] = [items[target], items[index]];
    save((d) => ({ ...d, items }));
  };

  const width = useMemo(() => 260, []);

  // Printing and saving as a picture draw the dashboard again, as SVG.
  const [printPages, setPrintPages] = useState<SvgPage[] | null>(null);
  const exportItems = async () => {
    if (!current) return null;
    await edits.idle();
    const list = await api.dashboardView(current.id);
    return Promise.all(list.map(async (view, i) => {
      const chart = view.type === "chart" ? charts.find((c) => c.id === view.chart_id) : undefined;
      return exportItem(current.items[i], view, chart, chart ? await api.chartData(chart.id) : undefined);
    }));
  };
  const print = () =>
    run(async () => {
      const items = await exportItems();
      if (!items) return;
      props.onBeforePrint();
      setPrintPages(dashboardSvg(current!.name, items, PAGE_HEIGHT, current!.filters));
    });
  const savePicture = () =>
    run(async () => {
      const items = await exportItems();
      if (!items) return;
      const name = current!.name.replace(/[\\/:*?"<>|]/g, "_");
      const path = await saveDialog({ defaultPath: `${name}.png`, filters: [{ name: "PNG", extensions: ["png"] }] });
      if (path) await api.savePng(path, await svgToPng(dashboardSvg(current!.name, items, Infinity, current!.filters)[0]));
    });
  useEffect(() => {
    if (!printPages) return;
    // Two frames: the pages must be laid out before the print dialog takes them.
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => api.printPage().catch(() => window.print()));
    });
    return () => cancelAnimationFrame(frame);
  }, [printPages]);
  useEffect(() => setPrintPages(null), [selected]);
  // Ctrl+P prints the dashboard, not the sheet behind it.
  const printRef = useRef(print);
  printRef.current = print;
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== "p") return;
      e.preventDefault();
      e.stopImmediatePropagation();
      void printRef.current();
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, []);

  return (
    <div className="dashboard-view" role="region" aria-label={tr("대시보드")}>
      <header className="dashboard-bar">
        <strong>{current?.name ?? tr("대시보드")}</strong>
        <button onClick={() => void run(async () => {
          await edits.idle();
          const saved = await api.saveDashboard({ id: 0, name: `${tr("대시보드")} ${dashboards.length + 1}`, items: [] });
          await edits.refresh();
          props.onSelect(saved.id);
          props.onChanged();
          setEditing(true);
        })}>{tr("새 대시보드")}</button>
        {current && <>
          <button onClick={() => setEditing(!editing)}>{editing ? tr("편집 끝") : tr("편집")}</button>
          <button onClick={() => setTick((t) => t + 1)}>{tr("새로 고침")}</button>
          <button onClick={() => void print()}>{tr("인쇄")}</button>
          <button onClick={() => void savePicture()}>{tr("그림으로 저장")}</button>
        </>}
      </header>
      {error && <p className="error">{error}</p>}
      {printPages && createPortal(
        <div id="print-root">
          <style>{"@page { size: A4 landscape; margin: 10mm; }"}</style>
          {printPages.map((page, i) => (
            <div key={i} className="print-dashboard-page" dangerouslySetInnerHTML={{ __html: page.svg }} />
          ))}
        </div>,
        document.body,
      )}
      {current && (editing || !!current.filters?.length) && (
        <DashboardFilters key={current.id} dashboard={current} editing={editing} refresh={props.refresh}
          onChange={(update) => save((d) => ({ ...d, filters: update(d.filters ?? []) }))} />
      )}
      {current && editing && (
        <div className="dashboard-editor">
          <label>{tr("이름")}<input value={current.name}
            onChange={(e) => edits.edit(selected, (d) => ({ ...d, name: e.target.value }), false)}
            onBlur={() => save((d) => d)} /></label>
          <button onClick={() => void run(async () => {
            if (!window.confirm(tr("이 대시보드를 삭제할까요? 차트·피벗·데이터는 지워지지 않습니다."))) return;
            await edits.idle();
            await api.deleteDashboard(current.id);
            const list = await edits.refresh();
            if (list) props.onSelect(list[0]?.id ?? 0);
            props.onChanged();
          })}>{tr("대시보드 삭제")}</button>
          <div className="dashboard-form">
            <label>{tr("항목")}
              <select value={kind} onChange={(e) => { setKind(e.target.value as NewKind); setObjectId(0); }}>
                <option value="card">{tr("지표 카드")}</option>
                <option value="chart">{tr("차트")}</option>
                <option value="pivot">{tr("피벗 테이블")}</option>
              </select>
            </label>
            {kind === "card" && <>
              <label>{tr("제목")}<input value={title} onChange={(e) => setTitle(e.target.value)} /></label>
              {measures.length > 0 && <label>{tr("측정값")}
                <select value={measure?.name ?? ""} onChange={(e) => {
                  setMeasureName(e.target.value);
                  setFilterColumn("");
                  const digits = measures.find((m) => m.name === e.target.value)?.decimals;
                  if (digits != null) setDecimals(digits);
                }}>
                  <option value="">—</option>
                  {measures.map((m) => <option key={m.name} value={m.name}>{m.name}</option>)}
                </select>
              </label>}
              {!measure && <>
                <label>{tr("데이터 시트")}
                  <select value={table || props.tables[0]?.name || ""} onChange={(e) => { setTable(e.target.value); setColumn(""); setFilterColumn(""); }}>
                    {props.tables.map((t) => <option key={t.name} value={t.name}>{t.name}</option>)}
                  </select>
                </label>
                <label>{tr("집계")}
                  <select value={aggregate} onChange={(e) => setAggregate(e.target.value as CardAggregate)}>
                    {AGGREGATES.map(([a, l]) => <option key={a} value={a}>{tr(l)}</option>)}
                  </select>
                </label>
                <label>{tr("열")}
                  <select value={column} onChange={(e) => setColumn(e.target.value)}>
                    {aggregate === "count" && <option value="">{tr("(행 수)")}</option>}
                    {tableInfo?.columns.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
                  </select>
                </label>
              </>}
              <label>{tr("조건 열 (선택)")}
                <select value={filterColumn} onChange={(e) => setFilterColumn(e.target.value)}>
                  <option value="">—</option>
                  {measure
                    ? modelFields.map((f) => <option key={f} value={f}>{f}</option>)
                    : tableInfo?.columns.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
                </select>
              </label>
              {filterColumn && <label>{tr("조건 값 (쉼표 구분)")}<input value={filterValues} onChange={(e) => setFilterValues(e.target.value)} /></label>}
              <label>{tr("앞 글자")}<input value={prefix} onChange={(e) => setPrefix(e.target.value)} placeholder="₩" style={{ width: 50 }} /></label>
              <label>{tr("뒤 글자")}<input value={suffix} onChange={(e) => setSuffix(e.target.value)} placeholder={tr("건")} style={{ width: 50 }} /></label>
              <label>{tr("소수 자릿수")}<input type="number" min={0} max={6} value={decimals} onChange={(e) => setDecimals(Number(e.target.value))} style={{ width: 50 }} /></label>
            </>}
            {kind === "chart" && <label>{tr("차트")}
              <select value={objectId || charts[0]?.id || 0} onChange={(e) => setObjectId(Number(e.target.value))}>
                {charts.map((c) => <option key={c.id} value={c.id}>{c.title || `${tr("차트")} ${c.id}`} · {c.range}</option>)}
              </select>
            </label>}
            {kind === "pivot" && <label>{tr("피벗 테이블")}
              <select value={objectId || pivots[0]?.id || 0} onChange={(e) => setObjectId(Number(e.target.value))}>
                {pivots.map((p) => <option key={p.id} value={p.id}>{[...p.rows, p.columns].filter(Boolean).join(" · ") || `${tr("피벗")} ${p.id}`}</option>)}
              </select>
            </label>}
            <label>{tr("너비")}
              <select value={span} onChange={(e) => setSpan(Number(e.target.value))}>
                {[1, 2, 3, 4].map((n) => <option key={n} value={n}>{n}/4</option>)}
              </select>
            </label>
            <button className="primary" disabled={kind === "card" && props.tables.length === 0} onClick={addItem}>{tr("추가")}</button>
          </div>
        </div>
      )}
      {!current && <p className="muted dashboard-empty">{tr("「새 대시보드」로 시작하세요. 데이터 시트의 지표 카드와 통합 문서의 차트·피벗 테이블을 한 화면에 모아 봅니다.")}</p>}
      {current && (
        <div className="dashboard-grid">
          {current.items.map((item, i) => {
            const view = views[i];
            const notice = view?.type === "card" ? cardFilterNotice(view) : "";
            return (
              <section key={i} className="dashboard-item" style={{ gridColumn: `span ${item.span}` }}>
                {editing && (
                  <div className="dashboard-item-tools">
                    <button onClick={() => move(i, -1)} title={tr("앞으로")}>←</button>
                    <button onClick={() => move(i, 1)} title={tr("뒤로")}>→</button>
                    <select value={item.span} onChange={(e) => save((d) => ({ ...d, items: d.items.map((x, j) => (j === i ? { ...x, span: Number(e.target.value) } : x)) }))}>
                      {[1, 2, 3, 4].map((n) => <option key={n} value={n}>{n}/4</option>)}
                    </select>
                    <button onClick={() => save((d) => ({ ...d, items: d.items.filter((_, j) => j !== i) }))}>{tr("삭제")}</button>
                  </div>
                )}
                {!view && <p className="muted">…</p>}
                {filtered && item.widget.type !== "card" && <small className="dashboard-skipped">{tr("필터 미적용")}</small>}
                {filtered && notice && <small className="dashboard-skipped">{notice}</small>}
                {view?.type === "card" && <div className="dashboard-card"><div className="muted">{view.title}</div><div className="dashboard-number">{view.text}</div></div>}
                {view?.type === "chart" && <>
                  <div className="muted">{view.title}</div>
                  <DashboardChart chart={charts.find((c) => c.id === view.chart_id)} refresh={`${tick}:${version}`} width={width * item.span} />
                </>}
                {view?.type === "pivot" && <>
                  <div className="muted">{view.title}</div>
                  <div className="dashboard-pivot">
                    <table><tbody>{view.cells.map((row, r) => <tr key={r}>{row.map((cell, c) => <td key={c}>{cell}</td>)}</tr>)}</tbody></table>
                  </div>
                </>}
                {view?.type === "missing" && <p className="error">{view.message}</p>}
              </section>
            );
          })}
        </div>
      )}
    </div>
  );
}
