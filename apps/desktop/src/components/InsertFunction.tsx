// 함수 삽입(Shift+F3): 이름·설명 검색, 분류, 최근 사용한 함수.
import { useState } from "react";
import { CATALOG, CATEGORIES, signatureParts, type FunctionSpec } from "../functions/catalog";
import { recentFunctions, useTexts, type Texts } from "../functions/store";
import { tr, type Locale } from "../i18n";
import { Modal } from "./Dialogs";

/** 이름이 맞는 것이 먼저, 그다음 설명에 낱말이 모두 있는 것. */
export function searchFunctions(all: FunctionSpec[], texts: Texts, query: string): FunctionSpec[] {
  const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return all;
  const whole = words.join("");
  const rank = (f: FunctionSpec) => {
    const name = f.name.toLowerCase();
    if (name === whole) return 0;
    if (name.startsWith(whole)) return 1;
    if (name.includes(whole)) return 2;
    const text = `${name} ${(texts.fn[f.name] ?? "").toLowerCase()}`;
    return words.every((w) => text.includes(w)) ? 3 : -1;
  };
  return all
    .map((f) => [rank(f), f] as const)
    .filter(([r]) => r >= 0)
    .sort((a, b) => a[0] - b[0] || a[1].name.localeCompare(b[1].name))
    .map(([, f]) => f);
}

export function InsertFunction(props: { locale: Locale; onDone(spec: FunctionSpec | null): void }) {
  const texts = useTexts(props.locale);
  const [recent] = useState(() => recentFunctions().filter((n) => CATALOG.has(n)));
  const [category, setCategory] = useState(recent.length ? "recent" : "all");
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState(0);
  const all = [...CATALOG.values()].sort((a, b) => a.name.localeCompare(b.name));
  // 검색은 분류와 상관없이 전체에서 한다.
  const list = query.trim()
    ? searchFunctions(all, texts, query)
    : category === "recent"
      ? recent.map((n) => CATALOG.get(n)!)
      : all.filter((f) => category === "all" || f.category === category);
  const spec = list[Math.min(picked, list.length - 1)];
  return (
    <Modal title={tr("함수 삽입")} onClose={() => props.onDone(null)}>
      <form
        className="modal-body fn-insert"
        onSubmit={(e) => {
          e.preventDefault();
          if (spec) props.onDone(spec);
        }}
      >
        <label>
          {tr("함수 검색")}
          <input
            autoFocus
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setPicked(0);
            }}
            onKeyDown={(e) => {
              const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
              if (!step) return;
              e.preventDefault();
              setPicked((p) => Math.max(0, Math.min(list.length - 1, p + step)));
            }}
          />
        </label>
        <label>
          {tr("범주 선택")}
          <select
            value={category}
            onChange={(e) => {
              setCategory(e.target.value);
              setQuery("");
              setPicked(0);
            }}
          >
            <option value="recent">{tr("최근에 사용한 함수")}</option>
            <option value="all">{tr("모두")}</option>
            {CATEGORIES.map(([key, label]) => (
              <option key={key} value={key}>{tr(label)}</option>
            ))}
          </select>
        </label>
        <ul className="fn-list" role="listbox">
          {list.map((f, i) => (
            <li
              key={f.name}
              role="option"
              aria-selected={f === spec}
              ref={f === spec ? (el) => el?.scrollIntoView?.({ block: "nearest" }) : undefined}
              onClick={() => setPicked(i)}
              onDoubleClick={() => props.onDone(f)}
            >
              {f.name}
            </li>
          ))}
        </ul>
        {spec && (
          <p className="fn-args-help">
            <b>{spec.name}({signatureParts(spec, 0).map((p) => p.text).join(", ")})</b>
            <br />
            {texts.fn[spec.name] ?? ""}
          </p>
        )}
        <div className="actions">
          <button type="submit" className="primary" disabled={!spec}>{tr("확인")}</button>
          <button type="button" onClick={() => props.onDone(null)}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}
