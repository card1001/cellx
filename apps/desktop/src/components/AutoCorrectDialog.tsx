// 검토 → 자동 고침 옵션: the switches of typing help and the replace list.
import { useState } from "react";
import { DEFAULT_LIST, type TypingOptions, withEntry } from "../autocorrect";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

export function AutoCorrectDialog(props: { options: TypingOptions; onChange(options: TypingOptions): void; onClose(): void }) {
  const { options } = props;
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const set = (change: Partial<TypingOptions>) => props.onChange({ ...options, ...change });
  const check = (key: "autocomplete" | "replace" | "two_caps" | "links", label: string) => (
    <label className="rcheck">
      <input type="checkbox" checked={options[key]} onChange={() => set({ [key]: !options[key] })} /> {label}
    </label>
  );
  const add = () => {
    if (!from.trim() || !to) return;
    set({ list: withEntry(options.list, from.trim(), to) });
    setFrom("");
    setTo("");
  };
  return (
    <Modal title={tr("자동 고침 옵션")} onClose={props.onClose}>
      <div className="modal-body">
        {check("autocomplete", tr("셀 내용 자동 완성"))}
        {check("two_caps", tr("단어 처음의 두 대문자 고치기"))}
        {check("links", tr("웹 주소와 메일 주소를 하이퍼링크로 만들기"))}
        {check("replace", tr("입력할 때 목록대로 바꾸기"))}
        <form
          className="cf-row"
          style={{ gap: 6 }}
          onSubmit={(e) => {
            e.preventDefault();
            add();
          }}
        >
          <input aria-label={tr("입력한 글")} placeholder={tr("입력한 글")} value={from} onChange={(e) => setFrom(e.target.value)} />
          <input aria-label={tr("바꿀 내용")} placeholder={tr("바꿀 내용")} value={to} onChange={(e) => setTo(e.target.value)} />
          <button type="submit">{tr("추가")}</button>
        </form>
        <div style={{ maxHeight: 180, overflow: "auto" }}>
          {options.list.map(([f, t]) => (
            <div key={f} className="cf-row" style={{ gap: 6 }}>
              <button type="button" className="link" onClick={() => (setFrom(f), setTo(t))}>{f}</button>
              <span style={{ flex: 1 }}>{t}</span>
              <button type="button" aria-label={`${tr("삭제")} ${f}`} onClick={() => set({ list: withEntry(options.list, f, "") })}>✕</button>
            </div>
          ))}
        </div>
        <div>
          <button type="button" onClick={() => set({ list: DEFAULT_LIST })}>{tr("기본 목록으로")}</button>
        </div>
      </div>
    </Modal>
  );
}
