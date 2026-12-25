// Dialogs: name/number prompts, Format Cells (Ctrl+1) and Find (Ctrl+F).
import { tr } from "../i18n";
import { useState, type ReactNode } from "react";
import type { CurrentStyle } from "../api";
import { FORMAT_CHOICES } from "../formats";
import { ColorPicker } from "./ColorPicker";
import { AlignmentTab, BorderTab, type ExtraFormat, FillTab, FontExtras } from "./FormatExtras";

export function Modal(props: { title: string; children: ReactNode; onClose(): void; wide?: boolean }) {
  return (
    <div className="modal-back" onMouseDown={props.onClose}>
      <div
        className={`modal ${props.wide ? "wide" : ""}`}
        onMouseDown={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          // Esc closes a dialog, as in Excel.
          if (e.key === "Escape" && !e.defaultPrevented) {
            e.stopPropagation();
            props.onClose();
          }
        }}
      >
        <div className="modal-title">
          <span>{props.title}</span>
          <button className="x" onClick={props.onClose} aria-label={tr("닫기")}>
            ✕
          </button>
        </div>
        {props.children}
      </div>
    </div>
  );
}

export function PromptDialog(props: { title: string; label: string; value: string; onDone(v: string | null): void }) {
  const [v, setV] = useState(props.value);
  return (
    <Modal title={props.title} onClose={() => props.onDone(null)}>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          props.onDone(v.trim() || null);
        }}
      >
        <label>
          {props.label}
          <input autoFocus value={v} onChange={(e) => setV(e.target.value)} onFocus={(e) => e.target.select()} />
        </label>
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

export interface FormatResult extends ExtraFormat {
  locked?: boolean;
  numFmt?: string;
  wrap?: boolean;
  font?: string;
  size?: number;
  bold?: boolean;
  italic?: boolean;
  strike?: boolean;
  color?: string | null;
}

export const FONTS = [
  "맑은 고딕",
  "굴림",
  "굴림체",
  "돋움",
  "돋움체",
  "바탕",
  "바탕체",
  "궁서",
  "궁서체",
  "나눔고딕",
  "Arial",
  "Calibri",
  "Cambria",
  "Consolas",
  "Courier New",
  "Georgia",
  "Segoe UI",
  "Tahoma",
  "Times New Roman",
  "Verdana",
];
export const SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];

export const FORMAT_TABS = ["표시 형식", "맞춤", "글꼴", "테두리", "채우기", "보호"] as const;

export function FormatCellsDialog(props: { style: CurrentStyle; locked?: boolean; onDone(r: FormatResult | null): void }) {
  const s = props.style;
  const [tab, setTab] = useState<(typeof FORMAT_TABS)[number]>("표시 형식");
  const [r, setR] = useState<FormatResult>({});
  const cur = <K extends keyof FormatResult>(k: K, fallback: FormatResult[K]) => (k in r ? r[k] : fallback);
  const numFmt = (cur("numFmt", s.num_fmt) as string) || "general";
  return (
    <Modal title={tr("셀 서식")} onClose={() => props.onDone(null)} wide>
      <div className="tabs-head">
        {FORMAT_TABS.map((t) => (
          <button key={t} className={t === tab ? "on" : ""} onClick={() => setTab(t)}>
            {tr(t)}
          </button>
        ))}
      </div>
      <div className="modal-body fmt-body">
        {tab === "표시 형식" && (
          <div className="fmt-grid">
            <div className="list">
              {FORMAT_CHOICES.map((f) => (
                <button key={f.code} className={numFmt === f.code ? "on" : ""} onClick={() => setR({ ...r, numFmt: f.code })}>
                  {tr(f.label)}
                  <span className="muted">{f.sample}</span>
                </button>
              ))}
            </div>
            <label>
              {tr("형식 코드 (사용자 지정)")}
              <input value={numFmt} onChange={(e) => setR({ ...r, numFmt: e.target.value })} />
            </label>
          </div>
        )}
        {tab === "맞춤" && (
          <AlignmentTab style={s} value={r} onChange={(c) => setR({ ...r, ...c })} />
        )}
        {tab === "글꼴" && (
          <div className="fmt-form">
            <label>
              {tr("글꼴")}
              <select value={cur("font", s.font) as string} onChange={(e) => setR({ ...r, font: e.target.value })}>
                {[...new Set([s.font, ...FONTS])].map((f) => (
                  <option key={f}>{f}</option>
                ))}
              </select>
            </label>
            <label>
              {tr("크기")}
              <select value={String(cur("size", s.size))} onChange={(e) => setR({ ...r, size: Number(e.target.value) })}>
                {[...new Set([s.size, ...SIZES])].sort((a, b) => a - b).map((n) => (
                  <option key={n}>{n}</option>
                ))}
              </select>
            </label>
            {(
              [
                ["bold", "굵게", s.bold],
                ["italic", "기울임꼴", s.italic],
                ["strike", "취소선", s.strike],
              ] as const
            ).map(([k, label, v]) => (
              <label className="check" key={k}>
                <input type="checkbox" checked={cur(k, v) as boolean} onChange={(e) => setR({ ...r, [k]: e.target.checked })} />
                {label}
              </label>
            ))}
            <FontExtras style={s} value={r} onChange={(c) => setR({ ...r, ...c })} />
            <div>
              {tr("글꼴 색")}
              <ColorPicker noneLabel={tr("자동")} onPick={(c) => setR({ ...r, color: c })} />
            </div>
          </div>
        )}
        {tab === "테두리" && <BorderTab style={s} value={r} onChange={(c) => setR({ ...r, ...c })} />}
        {tab === "보호" && (
          <div className="fmt-form">
            <label className="check">
              <input type="checkbox" checked={r.locked ?? props.locked ?? true} onChange={(e) => setR({ ...r, locked: e.target.checked })} /> {tr("잠금")}
            </label>
            <div className="muted">{tr("셀 잠금은 시트를 보호해야 적용됩니다(검토 탭 → 시트 보호).")}</div>
          </div>
        )}
        {tab === "채우기" && <FillTab style={s} value={r} onChange={(c) => setR({ ...r, ...c })} />}
        <div className="actions">
          <button className="primary" onClick={() => props.onDone(r)}>
            {tr("확인")}
          </button>
          <button onClick={() => props.onDone(null)}>{tr("취소")}</button>
        </div>
      </div>
    </Modal>
  );
}

export function FindDialog(props: { onFind(q: string, matchCase: boolean): void; onClose(): void; message: string | null }) {
  const [q, setQ] = useState("");
  const [mc, setMc] = useState(false);
  return (
    <div className="find-box" onMouseDown={(e) => e.stopPropagation()}>
      <div className="modal-title">
        <span>{tr("찾기")}</span>
        <button className="x" onClick={props.onClose} aria-label={tr("닫기")}>
          ✕
        </button>
      </div>
      <form
        className="modal-body"
        onSubmit={(e) => {
          e.preventDefault();
          props.onFind(q, mc);
        }}
      >
        <label>
          {tr("찾을 내용")}
          <input
            autoFocus
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && props.onClose()}
          />
        </label>
        <label className="check">
          <input type="checkbox" checked={mc} onChange={(e) => setMc(e.target.checked)} />
          {tr("대/소문자 구분")}
        </label>
        {props.message && <div className="muted">{props.message}</div>}
        <div className="actions">
          <button type="submit" className="primary">
            {tr("다음 찾기")}
          </button>
          <button type="button" onClick={props.onClose}>
            {tr("닫기")}
          </button>
        </div>
      </form>
    </div>
  );
}
