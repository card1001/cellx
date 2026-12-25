/** 글자 서식: formats parts of a cell's text. The cell editor is a plain text
 * box that cannot show several fonts, so the parts are edited here: the text
 * box picks the letters and the preview shows them. */
import { useMemo, useRef, useState } from "react";
import type { CellStyle, RunFont, TextRun } from "../api";
import { tr } from "../i18n";
import { formatRuns, plainRuns, retype, runAt, runsText, runStyle, sliceRuns } from "../richRuns";
import { ColorPicker } from "./ColorPicker";
import { FONTS, Modal, SIZES } from "./Dialogs";
import { Dropdown } from "./Menu";

export type RichToggle = "b" | "i" | "u" | "strike";

/** The state of a letter format over a selection: on when every letter has it. */
function allHave(runs: TextRun[], from: number, to: number, base: RunFont, test: (f: RunFont) => boolean): boolean {
  const picked = from < to ? sliceRuns(runs, from, to) : [runAt(runs, from)].filter((r): r is TextRun => !!r);
  return picked.length > 0 && picked.every((r) => test(r.font ?? base));
}

export function toggleRuns(runs: TextRun[], from: number, to: number, key: RichToggle, base: RunFont): TextRun[] {
  const on = !allHave(runs, from, to, base, (f) => !!f[key]);
  return formatRuns(runs, from, to, key === "u" ? { u: on || undefined, u_kind: undefined } : { [key]: on || undefined }, base);
}

export function RichPreview(props: { runs: TextRun[]; style?: CellStyle; base: [string, number] }) {
  return (
    <>
      {props.runs.map((r, i) => {
        const st = runStyle(r, props.style);
        const lines = [st.underline ? "underline" : "", st.strike ? "line-through" : ""].filter(Boolean).join(" ");
        const double = st.underline_kind === "double" || st.underline_kind === "doubleAccounting";
        return (
          <span
            key={i}
            style={{
              fontWeight: st.bold ? "bold" : "normal",
              fontStyle: st.italic ? "italic" : "normal",
              textDecoration: lines ? `${lines}${double && !st.strike ? " double" : ""}` : "none",
              color: st.color,
              fontFamily: `"${st.font ?? props.base[0]}"`,
              fontSize: `${(st.size ?? props.base[1]) * (st.vert_align ? 0.65 : 1)}pt`,
              verticalAlign: st.vert_align === "superscript" ? "super" : st.vert_align === "subscript" ? "sub" : "baseline",
            }}
          >
            {r.text}
          </span>
        );
      })}
    </>
  );
}

export function RichTextDialog(props: {
  runs: TextRun[];
  /** The letters picked in the cell editor. */
  selection: [number, number];
  style?: CellStyle;
  base: [string, number];
  /** The cell's font, spelled out. */
  font: RunFont;
  onDone(runs: TextRun[] | null): void;
}) {
  const [runs, setRuns] = useState(props.runs);
  const [[from, to], setPicked] = useState(props.selection);
  const box = useRef<HTMLTextAreaElement>(null);
  const text = useMemo(() => runsText(runs), [runs]);
  const has = (test: (f: RunFont) => boolean) => allHave(runs, from, to, props.font, test);
  const at = (runAt(runs, from < to ? from + 1 : from)?.font ?? props.font) as RunFont;
  const none = from === to;
  /** The letters picked now: the box knows before the last event reached us. */
  const current = (): [number, number] => (box.current ? [box.current.selectionStart, box.current.selectionEnd] : [from, to]);
  const change = (c: Partial<RunFont>) => {
    const [a, b] = current();
    setPicked([a, b]);
    setRuns(formatRuns(runs, a, b, c, props.font));
    requestAnimationFrame(() => {
      box.current?.focus();
      box.current?.setSelectionRange(a, b);
    });
  };
  const toggle = (key: RichToggle) => {
    const [a, b] = current();
    if (a === b) return;
    setPicked([a, b]);
    setRuns(toggleRuns(runs, a, b, key, props.font));
  };
  const pick = () => {
    const el = box.current;
    if (el) setPicked([el.selectionStart, el.selectionEnd]);
  };
  const buttons: [RichToggle, string, string][] = [
    ["b", tr("굵게 (Ctrl+B)"), "B"],
    ["i", tr("기울임꼴 (Ctrl+I)"), "I"],
    ["u", tr("밑줄 (Ctrl+U)"), "U"],
    ["strike", tr("취소선 (Ctrl+5)"), "S"],
  ];
  const color = (c: string | null) => change({ color: c ?? undefined });
  return (
    <Modal title={tr("글자 서식")} onClose={() => props.onDone(null)} wide>
      <div className="modal-body rich-editor">
        <div className="muted">{tr("서식을 바꿀 글자를 아래 상자에서 선택하세요. 셀 안에서는 글자마다 다른 서식을 보여 줄 수 없어 여기에서 편집합니다.")}</div>
        <div className="row rich-tools" onMouseDown={(e) => (e.target as HTMLElement).tagName === "BUTTON" && e.preventDefault()}>
          {buttons.map(([k, title, label]) => (
            <button key={k} type="button" title={title} className={`btn ${has((f) => !!f[k]) ? "on" : ""}`} disabled={none} onClick={() => toggle(k)}>
              {label === "B" ? <b>{label}</b> : label === "I" ? <i>{label}</i> : label === "U" ? <u>{label}</u> : <s>{label}</s>}
            </button>
          ))}
          <button type="button" title={tr("위 첨자")} className={`btn ${has((f) => f.vert_align === "superscript") ? "on" : ""}`} disabled={none} onClick={() => change({ vert_align: has((f) => f.vert_align === "superscript") ? undefined : "superscript" })}>
            x<sup>2</sup>
          </button>
          <button type="button" title={tr("아래 첨자")} className={`btn ${has((f) => f.vert_align === "subscript") ? "on" : ""}`} disabled={none} onClick={() => change({ vert_align: has((f) => f.vert_align === "subscript") ? undefined : "subscript" })}>
            x<sub>2</sub>
          </button>
          <select aria-label={tr("글꼴")} disabled={none} value={at.name ?? props.font.name} onChange={(e) => change({ name: e.target.value })}>
            {[...new Set([at.name ?? props.font.name ?? FONTS[0], ...FONTS])].map((f) => (
              <option key={f}>{f}</option>
            ))}
          </select>
          <select aria-label={tr("크기")} disabled={none} value={String(at.sz ?? props.font.sz)} onChange={(e) => change({ sz: Number(e.target.value) })}>
            {[...new Set([at.sz ?? props.font.sz ?? 11, ...SIZES])]
              .sort((a, b) => a - b)
              .map((n) => (
                <option key={n}>{n}</option>
              ))}
          </select>
          <select aria-label={tr("밑줄")} disabled={none} value={at.u ? (at.u_kind ?? "single") : "none"} onChange={(e) => change(e.target.value === "none" ? { u: undefined, u_kind: undefined } : { u: true, u_kind: e.target.value as RunFont["u_kind"] })}>
            <option value="none">{tr("없음")}</option>
            <option value="single">{tr("실선")}</option>
            <option value="double">{tr("이중 실선")}</option>
            <option value="singleAccounting">{tr("실선(회계용)")}</option>
            <option value="doubleAccounting">{tr("이중 실선(회계용)")}</option>
          </select>
          <Dropdown
            label={<span className="color-ic">A</span>}
            title={tr("글꼴 색")}
            panel={(close) => (
              <ColorPicker
                noneLabel={tr("자동")}
                onPick={(c) => {
                  close();
                  if (!none) color(c);
                }}
              />
            )}
          />
        </div>
        <textarea
          ref={box}
          autoFocus
          rows={3}
          aria-label={tr("셀의 글자")}
          value={text}
          onChange={(e) => {
            setRuns(retype(runs, e.target.value));
            setPicked([e.target.selectionStart, e.target.selectionEnd]);
          }}
          onSelect={pick}
          onFocus={(e) => {
            // The letters picked in the cell stay picked.
            if (e.target.selectionStart === e.target.selectionEnd && from !== to) e.target.setSelectionRange(from, to);
          }}
          onKeyDown={(e) => {
            const key = (e.ctrlKey || e.metaKey) && !e.altKey ? { KeyB: "b", KeyI: "i", KeyU: "u", Digit5: "strike" }[e.code] : undefined;
            if (key) {
              e.preventDefault();
              toggle(key as RichToggle);
            }
          }}
        />
        <div className="rich-preview" aria-label={tr("미리 보기")}>
          <RichPreview runs={runs} style={props.style} base={props.base} />
        </div>
        <div className="actions">
          <button className="primary" onClick={() => props.onDone(plainRuns(runs))}>
            {tr("확인")}
          </button>
          <button onClick={() => props.onDone(null)}>{tr("취소")}</button>
        </div>
      </div>
    </Modal>
  );
}
