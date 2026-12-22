// 해 찾기 (Solver): the model as the dialog edits it, and what each result
// may claim. Only a proven optimum is called one.
import { tr } from "./i18n";
import type { RecalcStats } from "./api";
import { invoke } from "@tauri-apps/api/core";

export type SolverOp = "le" | "eq" | "ge" | "int" | "bin";

export interface SolverConstraint {
  left: string;
  op: SolverOp;
  right: string;
}

export interface SolverModel {
  sheet: number;
  objective: string;
  goal: "max" | "min" | "value";
  target: number;
  variables: string;
  constraints: SolverConstraint[];
  non_negative: boolean;
  method: "lp" | "nonlinear";
  multistart: boolean;
  max_seconds: number;
  max_iterations: number;
}

export type SolverStatus =
  | "optimal"
  | "satisfied"
  | "local"
  | "stalled"
  | "infeasible"
  | "notFound"
  | "unbounded"
  | "diverges"
  | "notLinear"
  | "cellError"
  | "timeLimit"
  | "iterationLimit"
  | "numerical"
  | "notRecalculated";

export interface SolverResult {
  status: SolverStatus;
  cell: string | null;
  values: { row: number; col: number; before: number | null; value: number }[];
  objective_before: number | null;
  objective: number | null;
  iterations: number;
  elapsed_ms: number;
}

export const solverApi = {
  model: (sheet: number) => invoke<SolverModel>("solver_model", { sheet }),
  setModel: (model: SolverModel) => invoke<void>("set_solver_model", { model }),
  solve: (sheet: number) => invoke<SolverResult>("solve_model", { sheet }),
  keep: (sheet: number, values: [number, number, number][]) => invoke<RecalcStats>("keep_solution", { sheet, values }),
};

export function emptyModel(sheet: number, objective = ""): SolverModel {
  return {
    sheet,
    objective,
    goal: "max",
    target: 0,
    variables: "",
    constraints: [],
    non_negative: true,
    method: "nonlinear",
    multistart: false,
    max_seconds: 60,
    max_iterations: 1_000_000,
  };
}

/** Rows left blank are not constraints; whole-number rows have no right side. */
export function tidyModel(m: SolverModel): SolverModel {
  const whole = (n: number, most: number) => Math.min(most, Math.max(1, Math.round(n) || 1));
  return {
    ...m,
    objective: m.objective.trim(),
    variables: m.variables.trim(),
    constraints: m.constraints
      .filter((c) => c.left.trim())
      .map((c) => ({ left: c.left.trim(), op: c.op, right: c.op === "int" || c.op === "bin" ? "" : c.right.trim() })),
    max_seconds: whole(m.max_seconds, 3600),
    max_iterations: whole(m.max_iterations, 4_000_000_000),
  };
}

export function sameModel(a: SolverModel, b: SolverModel): boolean {
  return JSON.stringify(tidyModel(a)) === JSON.stringify(tidyModel(b));
}

export function solverNumber(v: number | null): string {
  return v === null ? "" : String(Number(v.toPrecision(10)));
}

/** What to say about a result: a headline and what it does and does not mean. */
export function solverMessage(r: Pick<SolverResult, "status" | "cell" | "values">): { title: string; detail: string } {
  const some = r.values.length > 0;
  const partial = some
    ? tr("아래 값은 지금까지 찾은 것 중 가장 좋은 해이며, 최적해인지는 확인되지 않았습니다.")
    : tr("그때까지 제한 조건을 만족하는 해를 찾지 못했습니다. 해가 없다는 뜻은 아닙니다.");
  switch (r.status) {
    case "optimal":
      return { title: tr("최적해를 찾았습니다."), detail: tr("모든 제한 조건을 만족하며, 선형 모델에서 이보다 좋은 해는 없습니다.") };
    case "satisfied":
      return { title: tr("조건을 만족하는 해를 찾았습니다."), detail: tr("조건을 만족하는 다른 해가 더 있을 수 있습니다.") };
    case "local":
      return {
        title: tr("지역 해를 찾았습니다."),
        detail: tr("모든 제한 조건을 만족하고 가까운 곳에는 더 나은 해가 없습니다. 다른 곳에 더 좋은 해가 있을 수 있으니 시작 값을 바꾸거나 여러 시작점을 사용해 보세요."),
      };
    case "stalled":
      return { title: tr("더 나은 해로 나아가지 못했습니다."), detail: tr("아래 값은 지금까지 찾은 것 중 가장 좋은 해이며, 최적해인지는 확인되지 않았습니다.") };
    case "infeasible":
      return { title: tr("모든 제한 조건을 만족하는 해가 없습니다."), detail: tr("서로 어긋나는 제한 조건이 있는지 확인하세요.") };
    case "notFound":
      return {
        title: tr("제한 조건을 만족하는 해를 찾지 못했습니다."),
        detail: tr("해가 없다고 확인된 것은 아닙니다. 시작 값을 바꾸거나 여러 시작점을 사용해 보세요."),
      };
    case "unbounded":
      return { title: tr("목표 셀 값에 한계가 없습니다."), detail: tr("목표 셀이 끝없이 좋아질 수 있습니다. 빠진 제한 조건이 있는지 확인하세요.") };
    case "diverges":
      return { title: tr("목표 셀 값이 수렴하지 않습니다."), detail: tr("목표 셀이 끝없이 좋아지는 것으로 보입니다. 빠진 제한 조건이 있는지 확인하세요.") };
    case "notLinear":
      return {
        title: `${tr("이 모델은 선형이 아닙니다.")}${r.cell ? ` (${r.cell})` : ""}`,
        detail: tr("단순 LP는 셀이 변수 셀에 비례해 바뀌는 모델만 풉니다. 비선형 방법을 선택하세요."),
      };
    case "cellError":
      return {
        title: `${tr("목표 셀이나 제한 조건 셀이 숫자가 아닙니다.")}${r.cell ? ` (${r.cell})` : ""}`,
        detail: tr("변수 셀에 값을 넣어 계산하는 동안 오류나 텍스트가 나왔습니다. 시작 값과 제한 조건을 확인하세요."),
      };
    case "timeLimit":
      return { title: tr("최대 시간에 이르러 멈췄습니다."), detail: partial };
    case "iterationLimit":
      return { title: tr("최대 반복 횟수에 이르러 멈췄습니다."), detail: partial };
    case "numerical":
      return { title: tr("계산 오차가 커서 결과를 믿을 수 없습니다."), detail: tr("값의 크기 차이가 큰 셀은 단위를 바꿔 비슷한 크기로 맞춰 보세요.") };
    case "notRecalculated":
      return {
        title: tr("이 모델은 해 찾기로 풀 수 없습니다."),
        detail: tr("데이터 시트를 읽는 수식이나 데이터 표가 변수 셀에 따라 바뀝니다. 해를 찾는 동안에는 이런 셀이 다시 계산되지 않습니다."),
      };
  }
}
