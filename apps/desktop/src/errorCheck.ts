// 오류 검사 settings and wording. The rules themselves run in the core.

import type { ErrorRule } from "./api";

/** The rules in the order the options list them, with their wording. */
export const ERROR_RULES: { rule: ErrorRule; label: string; message: string }[] = [
  { rule: "evalError", label: "오류 값을 내는 수식", message: "수식의 결과가 오류 값입니다." },
  { rule: "calculatedColumn", label: "표의 일관되지 않은 계산 열 수식", message: "표의 계산 열 수식과 다른 내용입니다." },
  { rule: "formula", label: "주변 수식과 다른 수식", message: "주변 셀의 수식과 다릅니다." },
  { rule: "formulaRange", label: "인접한 셀을 생략한 수식", message: "수식이 인접한 셀을 생략했습니다." },
  { rule: "numberStoredAsText", label: "텍스트로 저장된 숫자", message: "숫자가 텍스트로 저장되어 있습니다." },
  { rule: "twoDigitTextYear", label: "두 자리 연도로 표시된 텍스트 날짜", message: "텍스트 날짜의 연도가 두 자리입니다." },
  { rule: "unlockedFormula", label: "잠기지 않은 셀의 수식", message: "수식이 있는 셀이 잠겨 있지 않습니다." },
  { rule: "emptyCellReference", label: "빈 셀을 참조하는 수식", message: "수식이 빈 셀을 참조합니다." },
];

export interface ErrorPrefs {
  /** The green triangles. */
  background: boolean;
  rules: ErrorRule[];
}

export const DEFAULT_ERROR_PREFS: ErrorPrefs = {
  background: true,
  rules: ERROR_RULES.map((r) => r.rule).filter((r) => r !== "emptyCellReference"),
};

const KEY = "cellx-error-check";

export function parseErrorPrefs(text: string | null): ErrorPrefs {
  try {
    const saved = JSON.parse(text ?? "") as Partial<ErrorPrefs>;
    const rules = ERROR_RULES.map((r) => r.rule).filter((r) => saved.rules?.includes(r));
    return { background: saved.background !== false, rules: saved.rules ? rules : DEFAULT_ERROR_PREFS.rules };
  } catch {
    return DEFAULT_ERROR_PREFS;
  }
}

export const loadErrorPrefs = () => parseErrorPrefs(globalThis.localStorage?.getItem(KEY) ?? null);
export const saveErrorPrefs = (p: ErrorPrefs) => globalThis.localStorage?.setItem(KEY, JSON.stringify(p));

/** The fixes a rule offers: the label and, for two-digit years, the century. */
export function errorFixes(rule: ErrorRule): { label: string; century: number }[] {
  switch (rule) {
    case "numberStoredAsText":
      return [{ label: "숫자로 변환", century: 20 }];
    case "formula":
      return [{ label: "주변 셀의 수식 복사", century: 20 }];
    case "formulaRange":
      return [{ label: "수식을 업데이트하여 셀 포함", century: 20 }];
    case "calculatedColumn":
      return [{ label: "계산 열 수식으로 복원", century: 20 }];
    case "unlockedFormula":
      return [{ label: "셀 잠금", century: 20 }];
    case "twoDigitTextYear":
      return [
        { label: "19XX년으로 변환", century: 19 },
        { label: "20XX년으로 변환", century: 20 },
      ];
    default:
      return [];
  }
}
