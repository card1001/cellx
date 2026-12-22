// 해 찾기 (Solver): the model, then the result to keep or not. The sheet does
// not change until a solution is kept.
import { useEffect, useState } from "react";
import type { RecalcStats } from "../api";
import { colName } from "../grid/model";
import { tr } from "../i18n";
import { emptyModel, sameModel, solverApi, solverMessage, solverNumber, tidyModel, type SolverModel, type SolverOp, type SolverResult } from "../solver";
import { Modal } from "./Dialogs";

const OPS: [SolverOp, string][] = [
  ["le", "<="],
  ["eq", "="],
  ["ge", ">="],
  ["int", "int"],
  ["bin", "bin"],
];

export function SolverDialog(props: {
  sheet: number;
  /** The active cell, offered as the objective of a new model. */
  cell: string;
  /** Runs a long command with progress and Cancel; undefined when it failed. */
  runJob<T>(label: string, fn: () => Promise<T>): Promise<T | undefined>;
  onKept(stats: RecalcStats): void;
  onError(e: unknown): void;
  onClose(): void;
}) {
  const [saved, setSaved] = useState<SolverModel | null>(null);
  const [m, setM] = useState<SolverModel | null>(null);
  const [target, setTarget] = useState("0");
  const [solving, setSolving] = useState(false);
  const [result, setResult] = useState<SolverResult | null>(null);

  useEffect(() => {
    solverApi
      .model(props.sheet)
      .then((model) => {
        setSaved(model);
        setTarget(String(model.target));
        setM(sameModel(model, emptyModel(props.sheet)) ? { ...model, objective: props.cell } : model);
      })
      .catch(props.onError);
  }, [props.sheet]); // eslint-disable-line react-hooks/exhaustive-deps

  // The progress window takes the screen while solving.
  if (!m || solving) return null;
  const set = (change: Partial<SolverModel>) => setM({ ...m, ...change });
  const setRow = (i: number, change: Partial<SolverModel["constraints"][number]>) =>
    set({ constraints: m.constraints.map((c, k) => (k === i ? { ...c, ...change } : c)) });

  const save = async (model: SolverModel) => {
    if (saved && sameModel(saved, model)) return;
    await solverApi.setModel(model);
    setSaved(model);
  };
  const close = async () => {
    const value = Number(target);
    const model = tidyModel({ ...m, target: Number.isFinite(value) ? value : m.target });
    // The suggested objective alone is not a model worth keeping.
    const blank = !model.variables && !model.constraints.length && !!saved && sameModel(saved, emptyModel(props.sheet));
    try {
      if (!blank) await save(model);
    } catch (e) {
      props.onError(e);
    }
    props.onClose();
  };
  const solve = async () => {
    const value = Number(target);
    if (m.goal === "value" && (!target.trim() || !Number.isFinite(value))) return props.onError("지정값이 올바르지 않습니다");
    const model = tidyModel({ ...m, target: Number.isFinite(value) ? value : m.target });
    setM(model);
    setSolving(true);
    const r = await props.runJob("해 찾기", async () => {
      await save(model);
      return solverApi.solve(props.sheet);
    });
    setSolving(false);
    if (r) setResult(r);
  };
  const keep = async () => {
    if (!result) return;
    try {
      props.onKept(await solverApi.keep(props.sheet, result.values.map((v) => [v.row, v.col, v.value])));
    } catch (e) {
      props.onError(e);
    }
  };

  if (result) {
    const text = solverMessage(result);
    const some = result.values.length > 0;
    return (
      <Modal title={tr("해 찾기 결과")} onClose={props.onClose}>
        <div className="modal-body solver-dialog">
          <div role="status">
            <b>{text.title}</b>
            <div className="hint">{text.detail}</div>
          </div>
          {some && (
            <div className="solver-values">
              <table>
                <thead>
                  <tr>
                    <th>{tr("셀")}</th>
                    <th>{tr("원래 값")}</th>
                    <th>{tr("찾은 값")}</th>
                  </tr>
                </thead>
                <tbody>
                  {result.objective !== null && (
                    <tr>
                      <th>
                        {tr("목표 셀")} {m.objective}
                      </th>
                      <td>{solverNumber(result.objective_before)}</td>
                      <td>{solverNumber(result.objective)}</td>
                    </tr>
                  )}
                  {result.values.map((v) => (
                    <tr key={`${v.row}:${v.col}`}>
                      <th>{`$${colName(v.col)}$${v.row}`}</th>
                      <td>{solverNumber(v.before)}</td>
                      <td>{solverNumber(v.value)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <div className="hint">
            {tr("반복 횟수")} {result.iterations.toLocaleString()} · {(result.elapsed_ms / 1000).toFixed(1)} {tr("초")}
          </div>
          <div className="actions">
            <button onClick={() => setResult(null)}>{tr("모델로 돌아가기")}</button>
            <span className="spacer" />
            {some && (
              <button className="primary" autoFocus onClick={() => void keep()}>
                {tr("해 보존")}
              </button>
            )}
            <button autoFocus={!some} onClick={props.onClose}>
              {tr("원래 값 복원")}
            </button>
          </div>
        </div>
      </Modal>
    );
  }

  const goals: [SolverModel["goal"], string][] = [
    ["max", tr("최대값")],
    ["min", tr("최소")],
    ["value", tr("지정값")],
  ];
  return (
    <Modal title={tr("해 찾기 매개 변수")} onClose={() => void close()}>
      <form
        className="modal-body solver-dialog"
        onSubmit={(e) => {
          e.preventDefault();
          void solve();
        }}
      >
        <label className="solver-row">
          <span>{tr("목표 셀")}</span>
          <input autoFocus value={m.objective} placeholder="$D$2" onChange={(e) => set({ objective: e.target.value })} />
        </label>
        <div className="solver-row" role="radiogroup" aria-label={tr("목표 방향")}>
          <span>{tr("목표 방향")}</span>
          {goals.map(([goal, label]) => (
            <label key={goal} className="check">
              <input type="radio" name="solver-goal" checked={m.goal === goal} onChange={() => set({ goal })} /> {label}
            </label>
          ))}
          <input className="solver-target" aria-label={tr("지정값")} disabled={m.goal !== "value"} value={target} onChange={(e) => setTarget(e.target.value)} />
        </div>
        <label className="solver-row">
          <span>{tr("변수 셀")}</span>
          <input value={m.variables} placeholder="$B$2:$B$5,$D$2" onChange={(e) => set({ variables: e.target.value })} />
        </label>
        <fieldset>
          <legend>{tr("제한 조건")}</legend>
          <div className="solver-constraints">
            {m.constraints.map((c, i) => (
              <div key={i} className="solver-constraint">
                <input aria-label={tr("셀 참조")} value={c.left} placeholder="$E$2:$E$4" onChange={(e) => setRow(i, { left: e.target.value })} />
                <select aria-label={tr("조건")} value={c.op} onChange={(e) => setRow(i, { op: e.target.value as SolverOp })}>
                  {OPS.map(([op, label]) => (
                    <option key={op} value={op}>
                      {label}
                    </option>
                  ))}
                </select>
                {c.op === "int" || c.op === "bin" ? (
                  <span className="solver-kind">{c.op === "int" ? tr("정수") : tr("이진(0 또는 1)")}</span>
                ) : (
                  <input aria-label={tr("한계 값 또는 셀")} value={c.right} placeholder="$G$2:$G$4" onChange={(e) => setRow(i, { right: e.target.value })} />
                )}
                <button type="button" aria-label={tr("제한 조건 삭제")} onClick={() => set({ constraints: m.constraints.filter((_, k) => k !== i) })}>
                  ✕
                </button>
              </div>
            ))}
          </div>
          <button type="button" onClick={() => set({ constraints: [...m.constraints, { left: "", op: "le", right: "" }] })}>
            {tr("제한 조건 추가")}
          </button>
        </fieldset>
        <label className="check">
          <input type="checkbox" checked={m.non_negative} onChange={(e) => set({ non_negative: e.target.checked })} /> {tr("제한되지 않는 변수를 음이 아닌 수로 설정")}
        </label>
        <label className="solver-row">
          <span>{tr("해법 선택")}</span>
          <select value={m.method} onChange={(e) => set({ method: e.target.value as SolverModel["method"] })}>
            <option value="nonlinear">{tr("비선형 (지역 해)")}</option>
            <option value="lp">{tr("단순 LP (선형)")}</option>
          </select>
        </label>
        <div className="hint">
          {m.method === "lp"
            ? tr("수식이 변수 셀에 대해 선형인지 먼저 확인하고, 최적해를 찾습니다. 정수·이진 조건은 분기 한정법으로 풉니다.")
            : tr("시작 값 근처의 해를 찾습니다. 가장 좋은 해라는 보장은 없습니다.")}
        </div>
        {m.method === "nonlinear" && (
          <label className="check">
            <input type="checkbox" checked={m.multistart} onChange={(e) => set({ multistart: e.target.checked })} /> {tr("여러 시작점 사용")}
          </label>
        )}
        <div className="solver-row">
          <span>{tr("최대 시간(초)")}</span>
          <input type="number" min={1} max={3600} aria-label={tr("최대 시간(초)")} value={m.max_seconds} onChange={(e) => set({ max_seconds: Number(e.target.value) })} />
          <span>{tr("최대 반복 횟수")}</span>
          <input type="number" min={1} aria-label={tr("최대 반복 횟수")} value={m.max_iterations} onChange={(e) => set({ max_iterations: Number(e.target.value) })} />
        </div>
        <div className="hint">{tr("모델은 시트마다 .cellx 파일에 저장되고 xlsx에는 저장되지 않습니다.")}</div>
        <div className="actions">
          <button
            type="button"
            onClick={() => {
              setM(emptyModel(props.sheet));
              setTarget("0");
            }}
          >
            {tr("모두 재설정")}
          </button>
          <span className="spacer" />
          <button type="submit" className="primary" disabled={!m.variables.trim()}>
            {tr("해 찾기")}
          </button>
          <button type="button" onClick={() => void close()}>
            {tr("닫기")}
          </button>
        </div>
      </form>
    </Modal>
  );
}
