// 함수 인수 창. 시트를 눌러 범위를 고를 수 있도록 화면을 막지 않는 패널이다.
import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import type { FormulaPreview } from "../api";
import { insertRef, type PointRef } from "../formula";
import { expandArgs, type FunctionSpec } from "../functions/catalog";
import { buildCall } from "../functions/context";
import { argDescription, useTexts } from "../functions/store";
import type { Pos } from "../grid/model";
import { tr, type Locale } from "../i18n";

export interface ArgsTarget {
  spec: FunctionSpec;
  /** 수식에서 호출 앞뒤의 글. */
  before: string;
  after: string;
  values: string[];
}

export interface ArgsHandle {
  /** 시트에서 고른 범위(`extend`: 끌기). */
  pick(anchor: Pos, focus: Pos, sheet: string | null, extend: boolean): void;
  /** 데이터 시트의 열. */
  pickText(text: string): void;
}

interface Props {
  target: ArgsTarget;
  locale: Locale;
  preview(expression: string): Promise<FormulaPreview>;
  onDone(formula: string | null): void;
}

/** 입력이 멈춘 뒤 미리 계산하기까지의 시간(ms). */
export const PREVIEW_DELAY = 350;

export function previewText(p: FormulaPreview | undefined): string {
  if (!p) return "";
  if (p.kind === "value") return p.text;
  return p.kind === "skipped" ? tr("미리 계산하지 않음") : "";
}

/** 인수 칸에 고른 범위를 넣는다. `point`의 위치는 칸 글 앞에 `=`를 붙인 기준이다. */
export function pickInto(text: string, start: number, end: number, prev: PointRef | null, anchor: Pos, focus: Pos, sheet: string | null) {
  let base = `=${text}`;
  let caret = start + 1;
  // 고른 글은 바꾸고, 참조를 이어 쓸 수 없는 자리면 칸 전체를 바꾼다.
  if (!prev) {
    if (end > start) base = base.slice(0, caret) + base.slice(end + 1);
    else if (!/[=(,+\-*/^&<>:;]$/.test(base.slice(0, caret))) {
      base = "=";
      caret = 1;
    }
  }
  const r = insertRef(base, caret, prev, anchor, focus, sheet);
  return { value: r.text.slice(1), caret: r.caret - 1, point: r.point };
}

export const FunctionArgs = forwardRef<ArgsHandle, Props>(function FunctionArgs({ target, locale, preview, onDone }, ref) {
  const { spec } = target;
  const texts = useTexts(locale);
  const [values, setValues] = useState(target.values);
  const [focus, setFocus] = useState(0);
  const [results, setResults] = useState<Record<string, FormulaPreview>>({});
  const inputs = useRef<(HTMLInputElement | null)[]>([]);
  const point = useRef<{ field: number; ref: PointRef } | null>(null);
  const generation = useRef(0);

  // 되풀이 인수는 마지막 칸을 채우면 다음 묶음이 생긴다.
  let filled = values.length;
  while (filled > 0 && !values[filled - 1]?.trim()) filled--;
  const args = expandArgs(spec, Math.max(filled + (spec.repeat ? 1 : 0), values.length));
  const shown = args.map((_, i) => values[i] ?? "");
  const required = spec.args.filter((a) => !a.optional).length;
  const call = buildCall(spec.name, shown, required);
  const formula = `${target.before}${call}${target.after}`;

  const change = (i: number, value: string) =>
    setValues((v) => Array.from({ length: Math.max(v.length, i + 1) }, (_, k) => (k === i ? value : (v[k] ?? ""))));

  const put = (i: number, value: string, caret: number) => {
    change(i, value);
    requestAnimationFrame(() => {
      const el = inputs.current[i];
      el?.focus();
      el?.setSelectionRange(caret, caret);
    });
  };

  useImperativeHandle(ref, () => ({
    pick(anchor, at, sheet, extend) {
      const el = inputs.current[focus];
      const text = shown[focus] ?? "";
      const last = point.current?.field === focus ? point.current.ref : null;
      // 끌기이거나, 바로 앞에 고른 참조가 칸 끝에 있으면 그 참조를 바꾼다.
      const prev = last && (extend || last.end === text.length + 1) ? last : null;
      const r = pickInto(text, el?.selectionStart ?? text.length, el?.selectionEnd ?? text.length, prev, anchor, at, sheet);
      point.current = { field: focus, ref: r.point };
      put(focus, r.value, r.caret);
    },
    pickText(text) {
      point.current = null;
      put(focus, text, text.length);
    },
  }));

  // 값 미리 보기: 잠시 멈춘 뒤 하나씩 계산하고, 그새 글이 바뀌면 나머지를 그만둔다.
  const wanted = JSON.stringify([...shown, call, formula.slice(1)]);
  useEffect(() => {
    const mine = ++generation.current;
    const timer = setTimeout(async () => {
      for (const expression of JSON.parse(wanted) as string[]) {
        if (!expression.trim()) continue;
        const result = await preview(expression).catch((): FormulaPreview => ({ kind: "invalid" }));
        if (generation.current !== mine) return;
        setResults((r) => ({ ...r, [expression]: result }));
      }
    }, PREVIEW_DELAY);
    return () => {
      clearTimeout(timer);
      generation.current++;
    };
  }, [wanted]);

  useEffect(() => {
    inputs.current[0]?.focus();
  }, []);

  const current = args[focus];
  return (
    <div
      className="fn-args"
      role="dialog"
      aria-label={tr("함수 인수")}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing) return;
        if (e.key === "Escape") onDone(null);
        else if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) onDone(formula);
        else return;
        e.preventDefault();
        e.stopPropagation();
      }}
    >
      <div className="modal-title">
        <span>{tr("함수 인수")} - {spec.name}</span>
        <button className="x" onClick={() => onDone(null)} aria-label={tr("닫기")}>✕</button>
      </div>
      <div className="fn-args-body">
        <p>{texts.fn[spec.name] ?? ""}</p>
        <div className="fn-args-fields">
          {args.map((a, i) => (
            <label key={i} className={a.optional ? "" : "required"}>
              <span title={a.name}>{a.optional ? `[${a.name}]` : a.name}</span>
              <input
                ref={(el) => {
                  inputs.current[i] = el;
                }}
                value={shown[i]}
                spellCheck={false}
                autoComplete="off"
                onFocus={() => setFocus(i)}
                onChange={(e) => {
                  point.current = null;
                  change(i, e.target.value);
                }}
              />
              <output>= {previewText(results[shown[i]])}</output>
            </label>
          ))}
          {args.length === 0 && <p>{tr("이 함수는 인수가 없습니다")}</p>}
        </div>
        {current && (
          <p className="fn-args-help">
            <b>{current.name}</b> {argDescription(texts, spec.name, current.name)}
          </p>
        )}
        <p>{tr("함수 결과")} = {previewText(results[call])}</p>
        <p>{tr("수식 결과")} = {previewText(results[formula.slice(1)])}</p>
        <div className="actions">
          <button className="primary" onClick={() => onDone(formula)}>{tr("확인")}</button>
          <button onClick={() => onDone(null)}>{tr("취소")}</button>
        </div>
      </div>
    </div>
  );
});
