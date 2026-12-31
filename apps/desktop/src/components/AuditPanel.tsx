// 검토 → 수식 감사: formula problems of the open workbook, by kind, like
// Excel's Inquire 'Workbook Analysis' (docs/design/workbook-compare.md 6절).
// A floating window rather than a modal, so the grid stays usable while
// going through the list.
import { useEffect, useState } from "react";
import { errorText, api } from "../api";
import type { AuditFinding, AuditReport, FindingKind } from "../api";
import { FINDING_LABELS, groupFindings, sheetRef } from "../compare";
import { tr } from "../i18n";

export function AuditPanel(props: { onGoTo(ref: string): void; onClose(): void }) {
  const [blank, setBlank] = useState(false);
  const [report, setReport] = useState<AuditReport | null>(null);
  const [open, setOpen] = useState<Set<FindingKind>>(new Set());
  const [sel, setSel] = useState<AuditFinding | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const run = async (withBlank: boolean) => {
    setBusy(true);
    setError("");
    try {
      const r = await api.auditFormulas(withBlank);
      setReport(r);
      const groups = groupFindings(r.findings);
      setOpen(new Set(groups.slice(0, 1).map((g) => g.kind)));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {
    void run(blank);
  }, [blank]);

  const toggle = (k: FindingKind) =>
    setOpen((s) => {
      const n = new Set(s);
      if (n.has(k)) n.delete(k);
      else n.add(k);
      return n;
    });
  const go = (f: AuditFinding) => {
    setSel(f);
    props.onGoTo(sheetRef(f.sheet_name, f.cell));
  };
  const groups = report ? groupFindings(report.findings) : [];

  return (
    <div
      className="float-panel audit-panel"
      role="dialog"
      aria-label={tr("수식 감사")}
      onKeyDown={(e) => e.key === "Escape" && (e.stopPropagation(), props.onClose())}
    >
      <div className="modal-title">
        <span>{tr("수식 감사")}</span>
        <button className="x" onClick={props.onClose} aria-label={tr("닫기")}>✕</button>
      </div>
      <div className="audit-body">
        <div className="cf-row">
          <label className="rcheck">
            <input type="checkbox" checked={blank} onChange={(e) => setBlank(e.target.checked)} /> {tr("빈 셀 참조 포함")}
          </label>
          <button disabled={busy} onClick={() => void run(blank)}>{tr("다시 검사")}</button>
        </div>
        {error && <p className="error">{error}</p>}
        {busy && !report && <p className="muted">{tr("확인 중…")}</p>}
        {report && (
          <p className="muted">
            {tr("수식")} {report.formula_cells.toLocaleString()} · {tr("서로 다른 수식")} {report.distinct_formulas.toLocaleString()}
            {report.truncated && ` · ${tr("목록은 상한까지만 표시합니다")}`}
          </p>
        )}
        {report && groups.length === 0 && <p>{tr("찾은 문제가 없습니다.")}</p>}
        {groups.map((g) => (
          <div key={g.kind} className="audit-group">
            <button className="audit-head" aria-expanded={open.has(g.kind)} onClick={() => toggle(g.kind)}>
              {open.has(g.kind) ? "▾" : "▸"} {tr(FINDING_LABELS[g.kind])} <span className="muted">({report!.counts[g.kind] ?? g.items.length})</span>
            </button>
            {open.has(g.kind) && (
              <ul>
                {g.items.map((f, i) => (
                  <li key={i} className={sel === f ? "on" : ""} tabIndex={0} onClick={() => go(f)} onKeyDown={(e) => e.key === "Enter" && go(f)} title={f.input}>
                    <b>{f.sheet_name}!{f.cell}</b> <code>{f.input}</code>
                    {f.detail && <span className="muted"> — {f.detail}</span>}
                  </li>
                ))}
              </ul>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}
