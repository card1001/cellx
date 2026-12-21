import { useEffect, useRef, useState } from "react";
import { api, errorText, type ColumnKind, type Dashboard, type DashboardFilter } from "../api";
import { tr } from "../i18n";
import { filterSummary } from "../dashboardExport";

type Props = {
  dashboard: Dashboard;
  editing: boolean;
  refresh: unknown;
  onChange(update: (filters: DashboardFilter[]) => DashboardFilter[]): void;
};

export function DashboardFilters({ dashboard, editing, refresh, onChange }: Props) {
  const [columns, setColumns] = useState<Record<string, ColumnKind>>({});
  const [field, setField] = useState("");
  const [range, setRange] = useState(false);
  const [error, setError] = useState("");
  const [open, setOpen] = useState<number | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const close = () => {
    trigger.current?.focus();
    setOpen(null);
  };
  const filters = dashboard.filters ?? [];
  useEffect(() => {
    let live = true;
    setError("");
    api.dashboardFilterColumns(dashboard.id).then((fields) => {
      if (live) setColumns(fields);
    }).catch((e) => live && setError(errorText(e)));
    return () => { live = false; };
  }, [dashboard.id, dashboard.items, refresh]);

  const column = Object.hasOwn(columns, field) ? field : Object.keys(columns)[0];
  const kind = columns[column] === "Number" ? "number"
    : ["Date", "Timestamp", "Text"].includes(columns[column]) ? "date" : null;
  const add = () => {
    const filter: DashboardFilter = range && kind
      ? { type: "range", kind, column, from: null, to: null }
      : { type: "values", column, values: [] };
    onChange((latest) => [...latest, filter]);
    setOpen(filters.length);
  };

  return <div className="dashboard-filters">
    <strong>{tr("전체 필터")}</strong>
    {filters.map((filter, i) => (
      <div key={i} className="dashboard-filter">
        <button ref={open === i ? trigger : undefined} aria-expanded={open === i} onClick={() => setOpen(open === i ? null : i)}>
          {filterSummary(filter)} ▾
        </button>
        {editing && <button aria-label={`${tr("필터 삭제")} · ${filter.column}`} title={tr("필터 삭제")} onClick={() => {
          setOpen(null);
          onChange((latest) => latest.filter((_, j) => j !== i));
        }}>×</button>}
        {open === i && <FilterEditor key={JSON.stringify(filter)} id={dashboard.id} filter={filter}
          close={close} apply={(next) => {
            close();
            onChange((latest) => latest.map((f, j) => j === i ? next : f));
          }} />}
      </div>
    ))}
    {editing && (column ? <>
      <select aria-label={tr("필터 열")} value={column} onChange={(e) => setField(e.target.value)}>
        {Object.keys(columns).map((c) => <option key={c}>{c}</option>)}
      </select>
      <select aria-label={tr("필터 종류")} value={range && kind ? "range" : "values"} onChange={(e) => setRange(e.target.value === "range")}>
        <option value="values">{tr("값 필터")}</option>
        <option value="range" disabled={!kind}>{kind === "date" ? tr("날짜 범위 필터") : tr("범위 필터")}</option>
      </select>
      <button onClick={add}>{tr("필터 추가")}</button>
    </> : <span className="muted">{tr("먼저 지표 카드를 추가하세요.")}</span>)}
    {error && <span className="error">{error}</span>}
  </div>;
}

// Commit the entire selection as one dashboard edit, including in view mode.
function FilterEditor({ id, filter, close, apply }: {
  id: number;
  filter: DashboardFilter;
  close(): void;
  apply(next: DashboardFilter): void;
}) {
  const [draft, setDraft] = useState(filter);
  const [search, setSearch] = useState("");
  const [choices, setChoices] = useState<string[]>([]);
  const [error, setError] = useState("");
  useEffect(() => {
    if (filter.type !== "values") return;
    let live = true;
    const timer = window.setTimeout(() => {
      api.dashboardFilterValues(id, filter.column, search).then((values) => {
        if (live) { setChoices(values); setError(""); }
      }).catch((e) => live && setError(errorText(e)));
    }, 150);
    return () => { live = false; clearTimeout(timer); };
  }, [id, filter.type, filter.column, search]);

  const inputType = draft.type === "range" ? draft.kind : "search";
  return <form className="dashboard-filter-menu" onSubmit={(e) => { e.preventDefault(); apply(draft); }}
    onKeyDown={(e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } }}>
    {draft.type === "values" ? <>
      <input type="search" autoFocus aria-label={tr("고유값 검색")} placeholder={tr("고유값 검색")} value={search} onChange={(e) => setSearch(e.target.value)} />
      <div className="dashboard-choices">
        {[...new Set([...choices.slice(0, 1000), ...draft.values])].map((v) => (
          <label key={v}>
            <input type="checkbox" checked={draft.values.includes(v)} onChange={(e) => setDraft({
              ...draft, values: e.target.checked ? [...draft.values, v] : draft.values.filter((x) => x !== v),
            })} />
            {v || tr("(빈 값)")}
          </label>
        ))}
      </div>
      {choices.length > 1000 && <small>{tr("처음 1,000개만 표시합니다. 검색으로 범위를 좁히세요.")}</small>}
      {error && <span className="error">{error}</span>}
    </> : <>
      <label>{tr("시작값 (포함)")}<input autoFocus type={inputType} step="any" value={draft.from ?? ""}
        onChange={(e) => setDraft({ ...draft, from: e.target.value || null })} /></label>
      <label>{tr("끝값 (포함)")}<input type={inputType} step="any" min={draft.from ?? undefined} value={draft.to ?? ""}
        onChange={(e) => setDraft({ ...draft, to: e.target.value || null })} /></label>
    </>}
    <div>
      <button type="button" onClick={() => setDraft(draft.type === "values"
        ? { ...draft, values: [] } : { ...draft, from: null, to: null })}>{tr("전체")}</button>
      <button type="button" onClick={close}>{tr("취소")}</button>
      <button className="primary" type="submit">{tr("적용")}</button>
    </div>
  </form>;
}
