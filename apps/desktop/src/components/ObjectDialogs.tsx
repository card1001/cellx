// Dialogs for paste special, conditional formatting, pivot tables, charts and memos.
import { ErrorBarFields } from "./ErrorBars";
import { tr } from "../i18n";
import { useEffect, useState } from "react";
import { groupModelFields, parseModelField } from "../pivotModel";
import { groupMeasures, toggleMeasure } from "../measures";
import { errorText, type Aggregate, api, type CfView, type Chart, type ChartData, type ChartGrouping, type ChartKind, type PasteSpecial, type Measure, type PivotDef, type PivotSource, type DateGroup } from "../api";
import { SHOW_AS, baseFields, dropLostBases, duplicateValue, removeValue, setShowAs, showAsKey } from "../pivotValues";
import { isCalculated } from "../pivotCalc";
import { SUBTOTALS, type SubtotalAt, hasGroups, setSubtotal, subtotalAt } from "../pivotSubtotals";
import { CF_STYLES, type CfStyle, describeRule, HIGHLIGHT, type HighlightKind } from "../cf";
import { CHART_KINDS, STACKABLE_KINDS, TRENDLINE_KINDS } from "./Chart";
import { ChartKindFields } from "./ChartKinds";
import { kindsFor, PivotChartSource } from "./PivotChart";
import { Modal } from "./Dialogs";
import { PivotCalcFields } from "./PivotCalcFields";

// ---------------------------------------------------------------- 선택하여 붙여넣기

export function PasteSpecialDialog(props: { onDone(opts: PasteSpecial | null): void }) {
  const [o, setO] = useState<PasteSpecial>({ what: "All", op: "None", skip_blanks: false, transpose: false });
  const whats: [PasteSpecial["what"], string][] = [
    ["All", "모두"],
    ["Formulas", "수식"],
    ["Values", "값"],
    ["Formats", "서식"],
    ["ColumnWidths", "열 너비"],
    ["AllExceptBorders", "테두리만 제외"],
    ["FormulasAndNumberFormats", "수식 및 숫자 서식"],
    ["ValuesAndNumberFormats", "값 및 숫자 서식"],
    ["Comments", "메모 및 댓글"],
    ["Validation", "유효성 검사"],
  ];
  const ops: [PasteSpecial["op"], string][] = [
    ["None", "없음"],
    ["Add", "더하기"],
    ["Subtract", "빼기"],
    ["Multiply", "곱하기"],
    ["Divide", "나누기"],
  ];
  return (
    <Modal title={tr("선택하여 붙여넣기")} onClose={() => props.onDone(null)}>
      <div className="modal-body">
        <fieldset className="radio-group">
          <legend>{tr("붙여넣기")}</legend>
          {whats.map(([v, l]) => (
            <label key={v} className="check">
              <input type="radio" checked={o.what === v} onChange={() => setO({ ...o, what: v })} /> {tr(l)}
            </label>
          ))}
        </fieldset>
        <fieldset className="radio-group">
          <legend>{tr("연산")}</legend>
          {ops.map(([v, l]) => (
            <label key={v} className="check">
              <input type="radio" checked={o.op === v} disabled={["Formats", "ColumnWidths", "Comments", "Validation"].includes(o.what)} onChange={() => setO({ ...o, op: v })} /> {tr(l)}
            </label>
          ))}
        </fieldset>
        <div className="row-checks">
          <label className="check">
            <input type="checkbox" checked={o.skip_blanks} onChange={(e) => setO({ ...o, skip_blanks: e.target.checked })} /> {tr("내용 있는 셀만 붙여넣기")}
          </label>
          <label className="check">
            <input type="checkbox" checked={o.transpose} disabled={o.what === "ColumnWidths"} onChange={(e) => setO({ ...o, transpose: e.target.checked })} /> {tr("행/열 바꿈")}
          </label>
        </div>
        <div className="actions">
          <button className="primary" autoFocus onClick={() => props.onDone(o)}>
            {tr("확인")}
          </button>
          <button onClick={() => props.onDone(null)}>{tr("취소")}</button>
          {/* As in Excel, a link can be pasted only with no other choice made. */}
          <button disabled={o.what !== "All" || o.op !== "None" || o.skip_blanks || o.transpose} onClick={() => props.onDone({ ...o, what: "Link" })}>
            {tr("연결하여 붙여넣기")}
          </button>
        </div>
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------- 셀 강조 규칙

export function HighlightDialog(props: { kind: HighlightKind; onDone(r: { a: string; b: string; style: CfStyle } | null): void }) {
  const spec = HIGHLIGHT[props.kind];
  const [a, setA] = useState(props.kind === "Top10" || props.kind === "Bottom10" ? "10" : "");
  const [b, setB] = useState("");
  const [style, setStyle] = useState(0);
  return (
    <Modal title={tr(spec.title)} onClose={() => props.onDone(null)}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          if (spec.values > 0 && !a.trim()) return;
          props.onDone({ a, b, style: CF_STYLES[style] });
        }}
      >
        <div>{tr(spec.prompt)}</div>
        <div className="cf-row">
          {spec.values >= 1 && <input autoFocus value={a} onChange={(e) => setA(e.target.value)} placeholder={tr("값 또는 =A1")} />}
          {spec.values === 2 && (
            <>
              <span>~</span>
              <input value={b} onChange={(e) => setB(e.target.value)} />
            </>
          )}
          <span>{tr("적용할 서식:")}</span>
          <select value={style} onChange={(e) => setStyle(Number(e.target.value))}>
            {CF_STYLES.map((s, i) => (
              <option key={s.label} value={i}>
                {tr(s.label)}
              </option>
            ))}
          </select>
        </div>
        <div className="cf-preview" style={{ background: CF_STYLES[style].fill, color: CF_STYLES[style].font }}>
          {tr("가나다 AaBbCc 123")}
        </div>
        <div className="actions">
          <button type="submit" className="primary">
            {tr("확인")}
          </button>
          <button type="button" onClick={() => props.onDone(null)}>
            {tr("취소")}
          </button>
        </div>
      </form>
    </Modal>
  );
}

// ---------------------------------------------------------------- 규칙 관리

export function CfManagerDialog(props: { sheet: number; onChanged(): void; onClose(): void }) {
  const [rules, setRules] = useState<CfView[]>([]);
  const [sel, setSel] = useState<number | null>(null);
  const load = () => api.conditionalFormats(props.sheet).then(setRules).catch(() => setRules([]));
  useEffect(() => {
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.sheet]);
  return (
    <Modal title={tr("조건부 서식 규칙 관리자")} wide onClose={props.onClose}>
      <div className="modal-body">
        <table className="cf-table">
          <thead>
            <tr>
              <th>{tr("규칙 (우선 순위 순)")}</th>
              <th>{tr("적용 대상")}</th>
            </tr>
          </thead>
          <tbody>
            {rules.length === 0 && (
              <tr>
                <td colSpan={2} className="muted">
                  {tr("이 시트에는 규칙이 없습니다.")}
                </td>
              </tr>
            )}
            {rules.map((r) => (
              <tr key={r.index} className={sel === r.index ? "on" : ""} onClick={() => setSel(r.index)}>
                <td>{describeRule(r.cf_rule)}</td>
                <td>={r.range}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <div className="actions">
          <button
            disabled={sel === null}
            onClick={async () => {
              if (sel === null) return;
              await api.deleteConditionalFormat(props.sheet, sel);
              setSel(null);
              await load();
              props.onChanged();
            }}
          >
            {tr("규칙 삭제")}
          </button>
          <span className="spacer" />
          <button className="primary" onClick={props.onClose}>
            {tr("닫기")}
          </button>
        </div>
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------- 피벗 테이블

const AGGS: [Aggregate, string][] = [
  ["Sum", "합계"],
  ["Count", "개수"],
  ["Average", "평균"],
  ["Max", "최대"],
  ["Min", "최소"],
];

export function PivotDialog(props: {
  initial: PivotDef;
  tables: string[];
  sheetName(i: number): string;
  onDone(def: PivotDef | null, newSheet: boolean): void;
}) {
  const [def, setDefState] = useState<PivotDef>(props.initial);
  const setDef = (next: PivotDef) => setDefState(dropLostBases(next));
  const [fields, setFields] = useState<string[]>([]);
  const [measures, setMeasures] = useState<Measure[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [newSheet, setNewSheet] = useState(props.initial.id === 0);
  const [location, setLocation] = useState("");
  const source = def.source;

  useEffect(() => {
    let live = true;
    api
      .pivotFields(source, def.sheet)
      .then((f) => {
        if (!live) return;
        setFields(f);
        setError(null);
      })
      .catch((e) => live && (setFields([]), setError(errorText(e))));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [JSON.stringify(source)]);

  useEffect(() => {
    if (source.kind !== "Model") return;
    let live = true;
    api.measures().then((m) => live && setMeasures(m)).catch((e) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [source.kind]);

  const used = new Set([...def.rows, ...(def.columns ? [def.columns] : []), ...def.values.map((v) => v.field)]);
  const toggle = (f: string, on: boolean) => {
    if (!on) {
      setDef({ ...def, rows: def.rows.filter((x) => x !== f), columns: def.columns === f ? null : def.columns, values: def.values.filter((v) => v.field !== f) });
      return;
    }
    // Excel: numeric-looking fields go to 값, others to 행.
    // In the data model the table name (e.g. "sales") says nothing about the column.
    const name = source.kind === "Model" ? (parseModelField(f)?.column ?? f) : f;
    const numeric = /금액|수량|가격|합계|매출|비용|점수|amount|qty|price|total|sales|count|value/i.test(name);
    if (numeric) setDef({ ...def, values: [...def.values, { field: f, agg: "Sum" }] });
    else setDef({ ...def, rows: [...def.rows, f] });
  };
  const move = (f: string, to: "rows" | "columns" | "values") => {
    const base = { ...def, rows: def.rows.filter((x) => x !== f), columns: def.columns === f ? null : def.columns, values: def.values.filter((v) => v.field !== f) };
    if (to === "rows") base.rows.push(f);
    if (to === "columns") {
      if (base.columns) base.rows.push(base.columns);
      base.columns = f;
    }
    if (to === "values") base.values.push({ field: f, agg: "Sum" });
    setDef(base);
  };
  const area = (f: string) => (def.rows.includes(f) ? "rows" : def.columns === f ? "columns" : def.values.some((v) => v.field === f) ? "values" : "");
  const aggs: [Aggregate, string][] = source.kind === "Model" ? [...AGGS, ["CountDistinct", "고유 개수"]] : AGGS;
  const fieldRow = (f: string, label: string) => (
    <div key={f} className="pivot-field">
      <label className="check">
        <input type="checkbox" checked={used.has(f)} onChange={(e) => toggle(f, e.target.checked)} /> {label}
      </label>
      <select value={area(f)} onChange={(e) => e.target.value && move(f, e.target.value as "rows")}>
        <option value="">—</option>
        <option value="rows">{tr("행")}</option>
        <option value="columns">{tr("열")}</option>
        <option value="values">{tr("값")}</option>
      </select>
    </div>
  );

  return (
    <Modal title={tr(props.initial.id ? "피벗 테이블 필드" : "피벗 테이블 만들기")} wide onClose={() => props.onDone(null, false)}>
      <div className="modal-body pivot-body">
        <label>
          {tr("표 또는 범위")}
          <div className="cf-row">
            <select
              value={source.kind === "Table" ? `t:${source.name}` : source.kind === "Model" ? "model" : "range"}
              onChange={(e) => {
                const v = e.target.value;
                const s: PivotSource = v === "model" ? { kind: "Model" } : v === "range" ? { kind: "Range", range: source.kind === "Range" ? source.range : "" } : { kind: "Table", name: v.slice(2) };
                // Field names differ between sources, so field settings are dropped.
                setDef({ ...def, source: s, rows: [], columns: null, values: [], calculated: [], filters: [], date_groups: [], periods: [], sort: null });
              }}
            >
              <option value="range">{tr("시트 범위")}</option>
              {(props.tables.length > 0 || source.kind === "Model") && <option value="model">{tr("데이터 모델")}</option>}
              {props.tables.map((t) => (
                <option key={t} value={`t:${t}`}>
                  {tr("데이터 시트:")} {t}
                </option>
              ))}
            </select>
            {source.kind === "Range" && (
              <input
                value={source.range}
                onChange={(e) => setDef({ ...def, source: { kind: "Range", range: e.target.value }, rows: [], columns: null, values: [] })}
                placeholder="Sheet1!A1:F500"
              />
            )}
          </div>
        </label>
        {error && <div className="err-text">{error}</div>}
        {props.initial.id === 0 && (
          <div className="cf-row">
            <label className="check">
              <input type="radio" checked={newSheet} onChange={() => setNewSheet(true)} /> {tr("새 워크시트")}
            </label>
            <label className="check">
              <input type="radio" checked={!newSheet} onChange={() => setNewSheet(false)} /> {tr("기존 워크시트")}
            </label>
            {!newSheet && <input value={location} onChange={(e) => setLocation(e.target.value)} placeholder={`${props.sheetName(def.sheet)}!H1`} />}
          </div>
        )}
        <div className="pivot-grid">
          <div className="pivot-fields">
            <div className="pivot-head">{tr("보고서에 추가할 필드 선택:")}</div>
            {source.kind === "Model"
              ? groupModelFields(fields).map((g) => (
                  <details key={g.table} open>
                    <summary>{g.table}</summary>
                    {g.fields.map((x) => fieldRow(x.field, x.label))}
                  </details>
                ))
              : fields.map((f) => fieldRow(f, f))}
            {source.kind === "Model" &&
              groupMeasures(measures).map((g) => (
                <details key={g.table} open>
                  <summary>{tr("측정값")} · {g.table}</summary>
                  {g.measures.map((m) => (
                    <div key={m.name} className="pivot-field">
                      <label className="check">
                        <input type="checkbox" checked={def.values.some((v) => v.measure === m.name)} onChange={(e) => setDef(toggleMeasure(def, m.name, e.target.checked))} /> {m.name}
                      </label>
                    </div>
                  ))}
                </details>
              ))}
            {source.kind !== "Model" && (fields.length > 0 || !!def.calculated?.length) && <PivotCalcFields def={def} fields={fields} onChange={setDef} />}
            {source.kind === "Model" && <div className="muted">{tr("여러 표의 필드는 관계(데이터 탭 → 관계)로 이어져 있어야 합니다.")}</div>}
            {fields.length === 0 && !error && <div className="muted">{tr("머리글 행이 있는 범위를 지정하세요.")}</div>}
          </div>
          <div className="pivot-areas">
            <div className="pivot-area">
              <div className="pivot-head">{tr("열")}</div>
              {def.columns && <div className="pivot-chip">{def.columns}</div>}
            </div>
            <div className="pivot-area">
              <div className="pivot-head">{tr("행")}</div>
              {def.rows.map((r) => (
                <div key={r} className={hasGroups(def, r) ? "pivot-chip pivot-value" : "pivot-chip"}>
                  {r}
                  {hasGroups(def, r) && (
                    <select aria-label={`${r} ${tr("소계")}`} title={tr("소계")} value={subtotalAt(def, r)} onChange={(e) => setDef(setSubtotal(def, r, e.target.value as SubtotalAt))}>
                      {SUBTOTALS.map(([at, label]) => <option key={at} value={at}>{tr(label)}</option>)}
                    </select>
                  )}
                </div>
              ))}
            </div>
            <div className="pivot-area">
              <div className="pivot-head">{tr("값")}</div>
              {def.values.map((v, i) => (
                <div key={i} className="pivot-chip pivot-value">
                  <div className="pivot-value-name">
                    {v.measure ? (
                      <span>{tr("측정값")}: {v.measure}</span>
                    ) : isCalculated(def, v.field) ? (
                      <span>{tr("합계")} : {v.field}</span>
                    ) : (
                      <span>
                        <select
                          value={v.agg}
                          onChange={(e) => {
                            const values = [...def.values];
                            values[i] = { ...v, agg: e.target.value as Aggregate };
                            setDef({ ...def, values });
                          }}
                        >
                          {aggs.map(([a, l]) => (
                            <option key={a} value={a}>
                              {tr(l)}
                            </option>
                          ))}
                        </select>
                        : {v.field}
                      </span>
                    )}
                    <button type="button" title={tr("같은 값을 한 번 더 추가")} aria-label={tr("같은 값을 한 번 더 추가")} onClick={() => setDef(duplicateValue(def, i))}>＋</button>
                    <button type="button" title={tr("값 제거")} aria-label={tr("값 제거")} onClick={() => setDef(removeValue(def, i))}>×</button>
                  </div>
                  <select aria-label={`${v.field} ${tr("값 표시 형식")}`} title={tr("값 표시 형식")} value={showAsKey(v.show_as)} onChange={(e) => setDef(setShowAs(def, i, e.target.value))}>
                    <option value="">{tr("계산 없음")}</option>
                    {SHOW_AS.map(([kind, label]) => <option key={kind} value={kind}>{tr(label)}</option>)}
                    {baseFields(def).map((f) => <option key={`run:${f}`} value={`run:${f}`}>{tr("누계")}: {f}</option>)}
                  </select>
                </div>
              ))}
            </div>
          </div>
        </div>
        <PivotOptions def={def} fields={fields} onChange={setDef} />
        <div className="actions">
          <button
            className="primary"
            onClick={() => {
              let out = def;
              if (!newSheet && location.trim()) {
                const m = /^(?:(.+)!)?\$?([A-Za-z]+)\$?(\d+)$/.exec(location.trim());
                if (!m) return setError(tr("위치를 A1 형식으로 입력하세요"));
                let col = 0;
                for (const ch of m[2].toUpperCase()) col = col * 26 + ch.charCodeAt(0) - 64;
                out = { ...def, row: Number(m[3]), col };
              }
              props.onDone(out, newSheet);
            }}
          >
            {tr("확인")}
          </button>
          <button onClick={() => props.onDone(null, false)}>{tr("취소")}</button>
        </div>
      </div>
    </Modal>
  );
}

const DATE_GROUPS: [DateGroup | "", string][] = [["", "그룹 없음"], ["Year", "연"], ["Quarter", "분기"], ["YearMonth", "연-월"], ["Month", "월"]];

/** Report filter, date grouping and row order for a pivot. */
function PivotOptions(props: { def: PivotDef; fields: string[]; onChange(def: PivotDef): void }) {
  const { def } = props;
  const [filterField, setFilterField] = useState("");
  const [choices, setChoices] = useState<string[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const filters = def.filters ?? [];
  const groups = def.date_groups ?? [];
  const grouped = [...def.rows, ...(def.columns ? [def.columns] : [])];
  const current = filters.find((f) => f.field === filterField);
  const setFilter = (values: string[]) => {
    const rest = filters.filter((f) => f.field !== filterField);
    props.onChange({ ...def, filters: values.length ? [...rest, { field: filterField, values }] : rest });
  };
  return (
    <details className="pivot-options">
      <summary>{tr("필터·날짜 그룹·정렬")}</summary>
      {(def.periods ?? []).map((p) => (
        <div key={p.field} className="cf-row">
          <span>{tr("기간 필터")}: {p.field} ({p.from} ~ {p.to})</span>
          <button onClick={() => props.onChange({ ...def, periods: def.periods?.filter((x) => x !== p) })}>{tr("필터 해제")}</button>
        </div>
      ))}
      <div className="cf-row">
        <label>{tr("필터 필드")}
          <select value={filterField} onChange={(e) => { setFilterField(e.target.value); setChoices(null); }}>
            <option value="">—</option>
            {props.fields.map((f) => <option key={f} value={f}>{f}{filters.some((x) => x.field === f) ? " ✓" : ""}</option>)}
          </select>
        </label>
        <button disabled={!filterField} onClick={() => {
          setError(null);
          api.pivotFieldValues(def, filterField).then(setChoices).catch((e) => setError(errorText(e)));
        }}>{tr("값 목록 불러오기")}</button>
        {current && <button onClick={() => setFilter([])}>{tr("필터 해제")}</button>}
      </div>
      {error && <div className="err-text">{error}</div>}
      {choices && filterField && (
        <div className="pivot-filter-values">
          {choices.map((v) => {
            const on = current ? current.values.includes(v) : false;
            return (
              <label key={v} className="check">
                <input type="checkbox" checked={on} onChange={(e) => {
                  const base = current?.values ?? [];
                  setFilter(e.target.checked ? [...base, v] : base.filter((x) => x !== v));
                }} /> {v === "" ? tr("(빈 값)") : v}
              </label>
            );
          })}
        </div>
      )}
      {grouped.map((f) => (
        <div key={f} className="cf-row">
          <label>{f} · {tr("날짜 그룹")}
            <select value={groups.find((g) => g.field === f)?.group ?? ""} onChange={(e) => {
              const rest = groups.filter((g) => g.field !== f);
              const group = e.target.value as DateGroup | "";
              props.onChange({ ...def, date_groups: group ? [...rest, { field: f, group }] : rest });
            }}>
              {DATE_GROUPS.map(([value, label]) => <option key={value} value={value}>{tr(label)}</option>)}
            </select>
          </label>
        </div>
      ))}
      <div className="cf-row">
        <label>{tr("행 정렬")}
          <select value={def.sort ? `${def.sort.value}:${def.sort.descending ? "d" : "a"}` : ""} onChange={(e) => {
            const v = e.target.value;
            props.onChange({ ...def, sort: v ? { value: Number(v.split(":")[0]), descending: v.endsWith(":d") } : null });
          }}>
            <option value="">{tr("레이블 순")}</option>
            {def.values.map((v, i) => [
              <option key={`${i}d`} value={`${i}:d`}>{v.field} · {tr("큰 값부터")}</option>,
              <option key={`${i}a`} value={`${i}:a`}>{v.field} · {tr("작은 값부터")}</option>,
            ])}
          </select>
        </label>
        <label>{tr("상위 행 수 (비우면 전체)")}
          <input type="number" min={1} value={def.top ?? ""} onChange={(e) => props.onChange({ ...def, top: e.target.value ? Math.max(1, Number(e.target.value)) : null })} />
        </label>
      </div>
    </details>
  );
}

// ---------------------------------------------------------------- 차트

export function ChartDialog(props: { chart: Chart; onDone(c: Chart | null): void }) {
  const [c, setC] = useState<Chart>(props.chart);
  const [data, setData] = useState<ChartData | null>(null);
  const seriesNames = data?.series.map((series) => series.name) ?? [];
  useEffect(() => {
    let alive = true;
    api.chartData(props.chart.id).then((data) => {
      if (alive) setData(data);
    }).catch(() => {
      if (alive) setData(null);
    });
    return () => { alive = false; };
  }, [props.chart.id]);
  const comboKinds: ChartKind[] = ["Column", "Line", "Area"];
  const seriesKind = (index: number) => c.series_kinds?.[index] ?? null;
  const secondary = new Set(c.secondary_axis_series ?? []);
  const updateSeriesKind = (index: number, value: string) => {
    const kinds = [...(c.series_kinds ?? [])];
    kinds[index] = value === "default" ? null : value as ChartKind;
    setC({ ...c, series_kinds: kinds });
  };
  const updateSecondary = (index: number, checked: boolean) => {
    const indexes = new Set(c.secondary_axis_series ?? []);
    if (checked) indexes.add(index); else indexes.delete(index);
    setC({ ...c, secondary_axis_series: [...indexes].sort((a, b) => a - b) });
  };
  const stackable = STACKABLE_KINDS.includes(c.kind);
  const hasAxes = !["Pie", "Doughnut", "Radar", "Funnel", "Treemap"].includes(c.kind);
  const isCombo = seriesNames.length > 1 && comboKinds.includes(c.kind);
  return (
    <Modal title={tr("차트 편집")} onClose={() => props.onDone(null)}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          const activeKinds = (c.series_kinds ?? []).filter((k) => k != null);
          if (activeKinds.some((k) => !comboKinds.includes(k as ChartKind))) {
            window.alert(tr("복합 차트는 세로 막대형, 꺾은선형, 영역형만 조합할 수 있습니다."));
            return;
          }
          if (c.secondary_axis_min != null && c.secondary_axis_max != null && c.secondary_axis_min >= c.secondary_axis_max) {
            window.alert(tr("보조축 최소값은 최대값보다 작아야 합니다."));
            return;
          }
          props.onDone(c);
        }}
      >
        <label>
          {tr("차트 종류")}
          <select value={c.kind} onChange={(e) => setC({ ...c, kind: e.target.value as ChartKind, series_kinds: [], secondary_axis_series: [] })}>
            {kindsFor(CHART_KINDS, props.chart).map((k) => (
              <option key={k.kind} value={k.kind}>{tr(k.label)}</option>
            ))}
          </select>
        </label>
        {stackable && (
          <label>
            {tr("계열 묶기")}
            <select value={c.grouping ?? "Clustered"} onChange={(e) => setC({ ...c, grouping: e.target.value as ChartGrouping })}>
              <option value="Clustered">{tr("누적 안 함")}</option>
              <option value="Stacked">{tr("누적")}</option>
              <option value="Percent">{tr("100% 기준 누적")}</option>
            </select>
          </label>
        )}
        <ChartKindFields chart={c} saved={props.chart} data={data} onChange={setC} />
        <label>
          {tr("차트 제목 (비우면 자동)")}
          <input value={c.title} onChange={(e) => setC({ ...c, title: e.target.value })} />
        </label>
        {c.pivot != null ? <PivotChartSource range={c.range} /> : (
          <label>
            {tr("데이터 범위")}
            <input value={c.range} onChange={(e) => setC({ ...c, range: e.target.value })} />
          </label>
        )}
        <div className="cf-row">
          {c.pivot == null && (
            <>
              <label className="check">
                <input type="radio" checked={!c.series_in_rows} onChange={() => setC({ ...c, series_in_rows: false, totals: [] })} /> {tr("열 방향 계열")}
              </label>
              <label className="check">
                <input type="radio" checked={c.series_in_rows} onChange={() => setC({ ...c, series_in_rows: true, totals: [] })} /> {tr("행 방향 계열")}
              </label>
            </>
          )}
          <label className="check">
            <input type="checkbox" checked={c.legend} onChange={(e) => setC({ ...c, legend: e.target.checked })} /> {tr("범례")}
          </label>
          <label className="check">
            <input type="checkbox" checked={!!c.trendline} disabled={!TRENDLINE_KINDS.includes(c.kind) || (stackable && (c.grouping ?? "Clustered") !== "Clustered")} onChange={(e) => setC({ ...c, trendline: e.target.checked })} /> {tr("추세선(선형)")}
          </label>
          <label className="check">
            <input type="checkbox" checked={!!c.data_labels} onChange={(e) => setC({ ...c, data_labels: e.target.checked })} /> {tr("데이터 레이블")}
          </label>
          <label className="check">
            <input type="checkbox" checked={!!c.show_hidden} onChange={(e) => setC({ ...c, show_hidden: e.target.checked })} /> {tr("숨겨진 셀 데이터 표시")}
          </label>
        </div>
        {hasAxes && (
          <>
            <label>
              {tr("항목 축 제목")}
              <input value={c.category_axis_title ?? ""} onChange={(e) => setC({ ...c, category_axis_title: e.target.value })} />
            </label>
            <label>
              {tr("값 축 제목")}
              <input value={c.value_axis_title ?? ""} onChange={(e) => setC({ ...c, value_axis_title: e.target.value })} />
            </label>
          </>
        )}
        <ErrorBarFields chart={c} data={data} onChange={setC} />
        {isCombo && (
          <section className="chart-series-editor">
            <strong>{tr("계열별 차트 및 축 설정")}</strong>
            {seriesNames.map((name, index) => (
              <div className="cf-row" key={index}>
                <span>{name}</span>
                <select aria-label={`${name} ${tr("차트 종류")}`} value={seriesKind(index) ?? "default"} onChange={(e) => updateSeriesKind(index, e.target.value)}>
                  <option value="default">{tr("기본 차트 종류")}</option>
                  {comboKinds.map((kind) => <option key={kind} value={kind}>{tr(CHART_KINDS.find((x) => x.kind === kind)?.label ?? kind)}</option>)}
                </select>
                <label className="check">
                  <input type="checkbox" checked={secondary.has(index)} onChange={(e) => updateSecondary(index, e.target.checked)} />
                  {tr("보조축")}
                </label>
              </div>
            ))}
            {secondary.size > 0 && (
              <div className="cf-row">
                <label>{tr("보조축 최소값")}<input type="number" value={c.secondary_axis_min ?? ""} onChange={(e) => setC({ ...c, secondary_axis_min: e.target.value === "" ? null : Number(e.target.value) })} /></label>
                <label>{tr("보조축 최대값")}<input type="number" value={c.secondary_axis_max ?? ""} onChange={(e) => setC({ ...c, secondary_axis_max: e.target.value === "" ? null : Number(e.target.value) })} /></label>
              </div>
            )}
          </section>
        )}
        <div className="actions">
          <button type="submit" className="primary">{tr("확인")}</button>
          <button type="button" onClick={() => props.onDone(null)}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}

// ---------------------------------------------------------------- 메모

/** A memo box next to a cell: read-only on hover, editable with Shift+F2. */
export function MemoBox(props: {
  x: number;
  y: number;
  text: string;
  author: string;
  editing: boolean;
  onSave?(text: string): void;
  onCancel?(): void;
}) {
  const [text, setText] = useState(props.text);
  useEffect(() => setText(props.text), [props.text]);
  return (
    <div className="memo-box" style={{ left: props.x, top: props.y }} onMouseDown={(e) => e.stopPropagation()}>
      {props.author && <div className="memo-author">{props.author}:</div>}
      {props.editing ? (
        <textarea
          autoFocus
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              props.onCancel?.();
            } else if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              props.onSave?.(text);
            }
          }}
          onBlur={() => props.onSave?.(text)}
        />
      ) : (
        <div className="memo-text">{props.text}</div>
      )}
    </div>
  );
}
