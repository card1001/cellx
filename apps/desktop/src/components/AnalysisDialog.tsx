// 데이터 → 데이터 분석: Excel's Analysis ToolPak as one dialog.
import { useState } from "react";
import { tr } from "../i18n";
import type { AnalysisOptions, AnalysisTool } from "../api";
import { colName } from "../grid/model";
import { Modal } from "./Dialogs";

export type AnalysisKind = AnalysisTool["kind"];
type Area = { r0: number; c0: number; r1: number; c1: number };

const TOOLS = (): [AnalysisKind, string][] => [
  ["descriptive", tr("기술 통계법")],
  ["regression", tr("회귀 분석")],
  ["anova_single", tr("분산 분석: 일원 배치법")],
  ["anova_two", tr("분산 분석: 반복 없는 이원 배치법")],
  ["anova_replicated", tr("분산 분석: 반복 있는 이원 배치법")],
  ["t_paired", tr("t-검정: 쌍체 비교")],
  ["t_equal", tr("t-검정: 등분산 가정 두 집단")],
  ["t_unequal", tr("t-검정: 이분산 가정 두 집단")],
  ["f_test", tr("F-검정: 분산에 대한 두 집단")],
  ["correlation", tr("상관 분석")],
  ["covariance", tr("공분산 분석")],
  ["moving_average", tr("이동 평균법")],
  ["exp_smoothing", tr("지수 평활법")],
  ["rank_percentile", tr("순위와 백분율")],
  ["z_test", tr("z-검정: 평균에 대한 두 집단")],
];

const TWO_SAMPLES: AnalysisKind[] = ["t_paired", "t_equal", "t_unequal", "f_test", "z_test"];
// Tools whose variables may be the columns or the rows of the input.
const BY_ROWS: AnalysisKind[] = ["descriptive", "anova_single", "correlation", "covariance", "rank_percentile"];

const text = (a: Area) => `${colName(a.c0)}${a.r0}:${colName(a.c1)}${a.r1}`;

/** The ranges a tool starts with: a two-column selection feeds both samples. */
export function defaultInputs(kind: AnalysisKind, a: Area): [string, string] {
  if (TWO_SAMPLES.includes(kind) && a.c1 === a.c0 + 1) return [text({ ...a, c1: a.c0 }), text({ ...a, c0: a.c1 })];
  return [text(a), ""];
}

export interface AnalysisForm {
  kind: AnalysisKind;
  input: string;
  input2: string;
  byRows: boolean;
  labels: boolean;
  newSheet: boolean;
  output: string;
  alpha: string;
  difference: string;
  variance1: string;
  variance2: string;
  rows: string;
  interval: string;
  damping: string;
  errors: boolean;
  summary: boolean;
  confidenceOn: boolean;
  confidence: string;
  largestOn: boolean;
  largest: string;
  smallestOn: boolean;
  smallest: string;
  constantZero: boolean;
  residuals: boolean;
  standardized: boolean;
}

/** The request for the core, or what is wrong with the form. */
export function analysisOptions(f: AnalysisForm): AnalysisOptions | string {
  let bad = false;
  const num = (s: string) => {
    const v = s.trim() === "" ? NaN : Number(s);
    if (!Number.isFinite(v)) bad = true;
    return v;
  };
  const count = (s: string) => {
    const v = num(s);
    if (!Number.isInteger(v) || v < 1 || v > 1_000_000) bad = true;
    return v;
  };
  const alpha = () => num(f.alpha);
  let tool: AnalysisTool;
  switch (f.kind) {
    case "descriptive":
      tool = {
        kind: f.kind,
        summary: f.summary,
        confidence: f.confidenceOn ? num(f.confidence) : null,
        largest: f.largestOn ? count(f.largest) : null,
        smallest: f.smallestOn ? count(f.smallest) : null,
      };
      break;
    case "regression":
      tool = { kind: f.kind, constant_zero: f.constantZero, confidence: num(f.confidence), residuals: f.residuals, standardized: f.standardized };
      break;
    case "anova_single":
    case "anova_two":
    case "f_test":
      tool = { kind: f.kind, alpha: alpha() };
      break;
    case "anova_replicated":
      tool = { kind: f.kind, alpha: alpha(), rows_per_sample: count(f.rows) };
      break;
    case "t_paired":
    case "t_equal":
    case "t_unequal":
      tool = { kind: f.kind, alpha: alpha(), difference: num(f.difference) };
      break;
    case "z_test":
      tool = { kind: f.kind, alpha: alpha(), difference: num(f.difference), variance1: num(f.variance1), variance2: num(f.variance2) };
      break;
    case "moving_average":
      tool = { kind: f.kind, interval: count(f.interval), standard_errors: f.errors };
      break;
    case "exp_smoothing":
      tool = { kind: f.kind, damping: num(f.damping), standard_errors: f.errors };
      break;
    default:
      tool = { kind: f.kind };
  }
  if (bad) return tr("숫자 입력란을 확인하세요.");
  const two = TWO_SAMPLES.includes(f.kind) || f.kind === "regression";
  if (!f.input.trim() || (two && !f.input2.trim())) return tr("입력 범위를 입력하세요.");
  if (!f.newSheet && !f.output.trim()) return tr("출력 범위를 입력하세요.");
  return {
    tool,
    input: f.input,
    input2: two ? f.input2 : "",
    by_rows: BY_ROWS.includes(f.kind) && f.byRows,
    labels: f.labels,
    output: f.newSheet ? null : f.output,
    overwrite: false,
  };
}

export function AnalysisDialog(props: {
  selection: Area;
  header: boolean;
  /** Runs the tool; the message to show, or null when the dialog is done. */
  onRun(o: AnalysisOptions): Promise<string | null>;
  onClose(): void;
}) {
  const [form, setForm] = useState<AnalysisForm>(() => ({
    kind: "descriptive",
    input: "",
    input2: "",
    byRows: false,
    labels: props.header,
    newSheet: true,
    output: "",
    alpha: "0.05",
    difference: "0",
    variance1: "",
    variance2: "",
    rows: "2",
    interval: "3",
    damping: "0.3",
    errors: false,
    summary: true,
    confidenceOn: false,
    confidence: "95",
    largestOn: false,
    largest: "1",
    smallestOn: false,
    smallest: "1",
    constantZero: false,
    residuals: false,
    standardized: false,
  }));
  // Ranges follow the tool until they are typed in.
  const [typed, setTyped] = useState<[string | null, string | null]>([null, null]);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const set = (patch: Partial<AnalysisForm>) => {
    setError(null);
    setForm((f) => ({ ...f, ...patch }));
  };
  const k = form.kind;
  const defaults = defaultInputs(k, props.selection);
  const input = typed[0] ?? defaults[0];
  const input2 = typed[1] ?? defaults[1];
  const two = TWO_SAMPLES.includes(k);

  const field = (label: string, key: "alpha" | "difference" | "variance1" | "variance2" | "rows" | "interval" | "damping" | "confidence") => (
    <label>
      {label}
      <input value={form[key]} inputMode="decimal" onChange={(e) => set({ [key]: e.target.value })} />
    </label>
  );
  const check = (label: string, key: "labels" | "errors" | "summary" | "constantZero" | "residuals" | "standardized") => (
    <label className="check">
      <input type="checkbox" checked={form[key]} onChange={(e) => set({ [key]: e.target.checked })} /> {label}
    </label>
  );
  const optional = (label: string, on: "confidenceOn" | "largestOn" | "smallestOn", key: "confidence" | "largest" | "smallest") => (
    <div className="cf-row">
      <label className="check">
        <input type="checkbox" checked={form[on]} onChange={(e) => set({ [on]: e.target.checked })} /> {label}
      </label>
      <input aria-label={label} value={form[key]} inputMode="decimal" disabled={!form[on]} style={{ width: 80 }} onChange={(e) => set({ [key]: e.target.value })} />
    </div>
  );
  const range = (label: string, i: 0 | 1, value: string) => (
    <label>
      {label}
      <input
        value={value}
        placeholder="Sheet1!$A$1:$A$10"
        onChange={(e) => {
          setError(null);
          setTyped(i === 0 ? [e.target.value, typed[1]] : [typed[0], e.target.value]);
        }}
      />
    </label>
  );

  return (
    <Modal title={tr("데이터 분석")} onClose={props.onClose}>
      <form
        className="modal-body"
        onSubmit={async (e) => {
          e.preventDefault();
          const o = analysisOptions({ ...form, input, input2 });
          if (typeof o === "string") return setError(o);
          setBusy(true);
          setError(await props.onRun(o));
          setBusy(false);
        }}
      >
        <label>
          {tr("분석 도구")}
          <select autoFocus value={k} onChange={(e) => set({ kind: e.target.value as AnalysisKind })}>
            {TOOLS().map(([v, label]) => (
              <option key={v} value={v}>{label}</option>
            ))}
          </select>
        </label>
        {range(k === "regression" ? tr("Y축 입력 범위") : two ? tr("변수 1 입력 범위") : tr("입력 범위"), 0, input)}
        {(two || k === "regression") && range(k === "regression" ? tr("X축 입력 범위") : tr("변수 2 입력 범위"), 1, input2)}
        {BY_ROWS.includes(k) && (
          <label>
            {tr("데이터 방향")}
            <select value={form.byRows ? "rows" : "columns"} onChange={(e) => set({ byRows: e.target.value === "rows" })}>
              <option value="columns">{tr("열")}</option>
              <option value="rows">{tr("행")}</option>
            </select>
          </label>
        )}
        {k !== "anova_replicated" && check(tr("이름표 사용"), "labels")}
        {k === "anova_replicated" && (
          <>
            {field(tr("표본당 행 수"), "rows")}
            <div className="hint">{tr("입력 범위에는 이름표 행과 이름표 열을 포함합니다.")}</div>
          </>
        )}
        {k === "descriptive" && (
          <>
            {check(tr("요약 통계량"), "summary")}
            {optional(tr("평균에 대한 신뢰 수준(%)"), "confidenceOn", "confidence")}
            {optional(tr("K번째 큰 값"), "largestOn", "largest")}
            {optional(tr("K번째 작은 값"), "smallestOn", "smallest")}
          </>
        )}
        {k === "regression" && (
          <>
            {check(tr("상수에 0을 사용"), "constantZero")}
            {field(tr("신뢰 수준(%)"), "confidence")}
            {check(tr("잔차"), "residuals")}
            {check(tr("표준 잔차"), "standardized")}
          </>
        )}
        {(two || k.startsWith("t_")) && k !== "f_test" && field(tr("가설 평균차"), "difference")}
        {k === "z_test" && (
          <>
            {field(tr("변수 1의 알려진 분산"), "variance1")}
            {field(tr("변수 2의 알려진 분산"), "variance2")}
          </>
        )}
        {(two || k.startsWith("anova")) && field(tr("유의 수준"), "alpha")}
        {k === "moving_average" && field(tr("평균 구간"), "interval")}
        {k === "exp_smoothing" && field(tr("감쇠 인수"), "damping")}
        {(k === "moving_average" || k === "exp_smoothing") && check(tr("표준 오차 출력"), "errors")}
        <fieldset className="radio-group">
          <legend>{tr("출력 옵션")}</legend>
          <label className="check">
            <input type="radio" name="analysis-output" checked={form.newSheet} onChange={() => set({ newSheet: true })} /> {tr("새 워크시트")}
          </label>
          <label className="check">
            <input type="radio" name="analysis-output" checked={!form.newSheet} onChange={() => set({ newSheet: false })} /> {tr("출력 범위")}
          </label>
          <input aria-label={tr("출력 범위")} value={form.output} placeholder="E1" onFocus={() => set({ newSheet: false })} onChange={(e) => set({ output: e.target.value, newSheet: false })} />
        </fieldset>
        {error && <div className="warn" role="alert">{error}</div>}
        <div className="actions">
          <button type="submit" className="primary" disabled={busy}>{tr("확인")}</button>
          <button type="button" onClick={props.onClose}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}
