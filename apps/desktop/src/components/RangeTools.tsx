// 홈 → 채우기 → 계열 and 데이터 → 통합 dialogs.
import { tr } from "../i18n";
import { useState } from "react";
import type { ConsolidateFunction, ConsolidateOptions, ConsolidateResult, SeriesDefaults, SeriesOptions } from "../api";
import { colName } from "../grid/model";
import { Modal } from "./Dialogs";

function Radios<T extends string>(props: { legend: string; name: string; value: T; items: [T, string][]; disabled?: boolean; onChange(v: T): void }) {
  return (
    <fieldset className="radio-group" disabled={props.disabled}>
      <legend>{props.legend}</legend>
      {props.items.map(([v, label]) => (
        <label className="check" key={v}>
          <input type="radio" name={props.name} checked={props.value === v} onChange={() => props.onChange(v)} /> {label}
        </label>
      ))}
    </fieldset>
  );
}

/** Which inputs the chosen type uses, as in Excel's dialog. */
export function seriesInputs(o: SeriesOptions) {
  const trend = o.kind === "linear" || o.kind === "growth";
  const steps = o.kind !== "auto_fill" && !(trend && o.trend);
  return { trend, unit: o.kind === "date", step: steps, stop: steps };
}

export function SeriesDialog(props: { defaults: SeriesDefaults; onDone(o: SeriesOptions | null): void }) {
  const [o, setO] = useState<SeriesOptions>({
    by_columns: props.defaults.by_columns,
    kind: props.defaults.date ? "date" : "linear",
    unit: "day",
    step: String(props.defaults.step),
    stop: "",
    trend: false,
  });
  const set = (part: Partial<SeriesOptions>) => setO((x) => ({ ...x, ...part }));
  const on = seriesInputs(o);
  return (
    <Modal title={tr("연속 데이터")} onClose={() => props.onDone(null)}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          props.onDone({ ...o, trend: on.trend && o.trend, stop: on.stop ? o.stop : "" });
        }}
      >
        <Radios
          legend={tr("방향")}
          name="series-dir"
          value={o.by_columns ? "columns" : "rows"}
          items={[["rows", tr("행")], ["columns", tr("열")]]}
          onChange={(v) => set({ by_columns: v === "columns" })}
        />
        <Radios
          legend={tr("유형")}
          name="series-kind"
          value={o.kind}
          items={[["linear", tr("선형")], ["growth", tr("급수")], ["date", tr("날짜")], ["auto_fill", tr("자동 채우기")]]}
          onChange={(kind) => set({ kind })}
        />
        <Radios
          legend={tr("날짜 단위")}
          name="series-unit"
          value={o.unit}
          disabled={!on.unit}
          items={[["day", tr("일")], ["weekday", tr("평일")], ["month", tr("월")], ["year", tr("년")]]}
          onChange={(unit) => set({ unit })}
        />
        <label className="check">
          <input type="checkbox" checked={on.trend && o.trend} disabled={!on.trend} onChange={(e) => set({ trend: e.target.checked })} /> {tr("추세")}
        </label>
        <label>
          {tr("단계 값(S):")}
          <input autoFocus value={o.step} disabled={!on.step} onChange={(e) => set({ step: e.target.value })} />
        </label>
        <label>
          {tr("정지 값(O):")}
          <input value={o.stop} disabled={!on.stop} onChange={(e) => set({ stop: e.target.value })} />
        </label>
        <div className="hint">{tr("셀 하나만 선택했으면 정지 값까지 채웁니다. 추세는 이미 있는 값도 맞춘 값으로 바꿉니다.")}</div>
        <div className="actions">
          <button type="submit" className="primary">{tr("확인")}</button>
          <button type="button" onClick={() => props.onDone(null)}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}

// ---------------------------------------------------------------- 통합

const FUNCTIONS: () => [ConsolidateFunction, string][] = () => [
  ["sum", tr("합계")],
  ["count", tr("개수")],
  ["average", tr("평균")],
  ["max", tr("최대")],
  ["min", tr("최소")],
  ["product", tr("곱")],
  ["count_numbers", tr("숫자 개수")],
  ["std_dev_sample", tr("표본 표준 편차")],
  ["std_dev", tr("표준 편차")],
  ["var_sample", tr("표본 분산")],
  ["var", tr("분산")],
];

/** The list with a typed reference added, unless it is empty or already there. */
export function withReference(list: string[], typed: string): string[] {
  const t = typed.trim();
  return !t || list.some((x) => x.toLowerCase() === t.toLowerCase()) ? list : [...list, t];
}

export function consolidateMessage(r: ConsolidateResult): string {
  const { r0, c0, r1, c1 } = r.range;
  const parts = [`${tr("통합 결과:")} ${colName(c0)}${r0}:${colName(c1)}${r1}`];
  if (r.overwritten) parts.push(`${tr("덮어쓴 셀:")} ${r.overwritten}`);
  if (r.unlabeled) parts.push(`${tr("레이블이 없어 뺀 값:")} ${r.unlabeled}`);
  return parts.join(" · ");
}

export function ConsolidateDialog(props: { dest: string; onDone(o: ConsolidateOptions | null): void }) {
  const [fn, setFn] = useState<ConsolidateFunction>("sum");
  const [typed, setTyped] = useState("");
  const [list, setList] = useState<string[]>([]);
  const [picked, setPicked] = useState<string | null>(null);
  const [topRow, setTopRow] = useState(false);
  const [leftColumn, setLeftColumn] = useState(false);
  const add = () => {
    setList(withReference(list, typed));
    setTyped("");
  };
  // 확인 also takes a reference that was typed but not added.
  const sources = withReference(list, typed);
  return (
    <Modal title={tr("통합")} onClose={() => props.onDone(null)}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          if (sources.length) props.onDone({ sources, function: fn, top_row: topRow, left_column: leftColumn });
        }}
      >
        <label>
          {tr("함수:")}
          <select value={fn} onChange={(e) => setFn(e.target.value as ConsolidateFunction)}>
            {FUNCTIONS().map(([v, label]) => (
              <option key={v} value={v}>{label}</option>
            ))}
          </select>
        </label>
        <label>
          {tr("참조:")}
          <input
            autoFocus
            value={typed}
            placeholder="Sheet1!$A$1:$C$10"
            onChange={(e) => setTyped(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter" || !typed.trim() || e.nativeEvent.isComposing) return;
              e.preventDefault();
              add();
            }}
          />
        </label>
        <div className="cf-row">
          <button type="button" disabled={!typed.trim()} onClick={add}>{tr("추가")}</button>
          <button
            type="button"
            disabled={picked === null}
            onClick={() => {
              setList(list.filter((x) => x !== picked));
              setPicked(null);
            }}
          >
            {tr("삭제")}
          </button>
        </div>
        <div>{tr("모든 참조 영역:")}</div>
        <div className="list-box" role="listbox" style={{ height: 96 }}>
          {list.map((x) => (
            <div key={x} role="option" aria-selected={x === picked} className={`list-item ${x === picked ? "on" : ""}`} onMouseDown={() => setPicked(x)}>
              {x}
            </div>
          ))}
        </div>
        <fieldset className="radio-group">
          <legend>{tr("사용할 레이블")}</legend>
          <label className="check">
            <input type="checkbox" checked={topRow} onChange={(e) => setTopRow(e.target.checked)} /> {tr("첫 행")}
          </label>
          <label className="check">
            <input type="checkbox" checked={leftColumn} onChange={(e) => setLeftColumn(e.target.checked)} /> {tr("왼쪽 열")}
          </label>
        </fieldset>
        <div className="hint">
          {tr("결과를 넣을 위치:")} {props.dest}
          <br />
          {tr("결과는 값으로 넣으며, 결과 영역에 있던 내용은 바뀝니다.")}
        </div>
        <div className="actions">
          <button type="submit" className="primary" disabled={!sources.length}>{tr("확인")}</button>
          <button type="button" onClick={() => props.onDone(null)}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}
