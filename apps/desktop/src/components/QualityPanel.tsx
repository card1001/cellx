import { useEffect, useState } from "react";
import { errorText, api, type ColumnInfo, type QualityReport, type QualityRule, type TableInfo } from "../api";
import { tr } from "../i18n";

type Kind = QualityRule["type"];

const KINDS: { kind: Kind; label: string }[] = [
  { kind: "not_empty", label: "비어 있지 않음" },
  { kind: "unique", label: "중복 없음" },
  { kind: "range", label: "값 범위" },
  { kind: "pattern", label: "형식 (정규식)" },
  { kind: "allowed_values", label: "허용 값 목록" },
  { kind: "outliers", label: "이상값 (IQR)" },
];

const storageKey = (table: string) => `cellx.quality.${table}`;

// Rules used to be kept per data sheet on this machine; they now live in the
// project. Old ones are moved into the project the first time they are seen.
function loadLegacyRules(table: string): QualityRule[] {
  try {
    const raw = localStorage.getItem(storageKey(table));
    return raw ? (JSON.parse(raw) as QualityRule[]) : [];
  } catch {
    return [];
  }
}

function forgetLegacyRules(table: string) {
  try {
    localStorage.removeItem(storageKey(table));
  } catch {
    /* storage unavailable */
  }
}

const list = (text: string) => text.split(",").map((v) => v.trim()).filter(Boolean);

export function QualityPanel(props: { table: string; columns: ColumnInfo[]; onSaved(table: TableInfo): Promise<void> | void }) {
  const [rules, setRules] = useState<QualityRule[]>([]);
  const [kind, setKind] = useState<Kind>("not_empty");
  const [column, setColumn] = useState("");
  const [first, setFirst] = useState("");
  const [second, setSecond] = useState("");
  const [report, setReport] = useState<QualityReport | null>(null);
  const [output, setOutput] = useState(`${props.table}_issues`);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    setReport(null);
    setOutput(`${props.table}_issues`);
    api.qualityRules(props.table).then(async (saved) => {
      if (!live) return;
      const legacy = saved.length ? [] : loadLegacyRules(props.table);
      if (legacy.length) {
        await api.setQualityRules(props.table, legacy);
        forgetLegacyRules(props.table);
      }
      if (live) setRules(saved.length ? saved : legacy);
    }).catch((e) => live && setError(errorText(e)));
    return () => {
      live = false;
    };
  }, [props.table]);

  // Rules are saved with the project, so a check can be run again after a refresh.
  const update = (next: QualityRule[]) => {
    setRules(next);
    setReport(null);
    api.setQualityRules(props.table, next).catch((e) => setError(errorText(e)));
  };

  const run = async (job: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await job();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const add = () => {
    const col = column || props.columns[0]?.name || "";
    let rule: QualityRule;
    switch (kind) {
      case "not_empty": rule = { type: "not_empty", column: col }; break;
      case "unique": rule = { type: "unique", columns: list(first).length ? list(first) : [col] }; break;
      case "range": rule = { type: "range", column: col, min: first.trim() || null, max: second.trim() || null }; break;
      case "pattern": rule = { type: "pattern", column: col, pattern: first }; break;
      case "allowed_values": rule = { type: "allowed_values", column: col, values: list(first) }; break;
      case "outliers": rule = { type: "outliers", column: col, factor: first.trim() ? Number(first) : null }; break;
    }
    update([...rules, rule]);
    setFirst("");
    setSecond("");
  };

  const describe = (rule: QualityRule) => {
    const name = tr(KINDS.find((k) => k.kind === rule.type)?.label ?? rule.type);
    switch (rule.type) {
      case "unique": return `${rule.columns.join(", ")} · ${name}`;
      case "range": return `${rule.column} · ${name} ${rule.min ?? ""} ~ ${rule.max ?? ""}`;
      case "pattern": return `${rule.column} · ${name} ${rule.pattern}`;
      case "allowed_values": return `${rule.column} · ${name} (${rule.values.length})`;
      case "outliers": return `${rule.column} · ${name}${rule.factor ? ` ×${rule.factor}` : ""}`;
      default: return `${rule.column} · ${name}`;
    }
  };

  const percent = (failed: number, checked: number) => (checked ? ((failed / checked) * 100).toFixed(failed && failed / checked < 0.001 ? 3 : 1) : "0") + "%";

  return (
    <details>
      <summary>{tr("데이터 품질 검사")}</summary>
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "end" }}>
        <label>{tr("규칙")}
          <select value={kind} onChange={(e) => setKind(e.target.value as Kind)}>
            {KINDS.map((k) => <option key={k.kind} value={k.kind}>{tr(k.label)}</option>)}
          </select>
        </label>
        {kind !== "unique" && <label>{tr("열")}
          <select value={column} onChange={(e) => setColumn(e.target.value)}>
            {props.columns.map((c) => <option key={c.name} value={c.name}>{c.name}</option>)}
          </select>
        </label>}
        {kind === "unique" && <label>{tr("기준 열 (쉼표 구분)")}<input value={first} onChange={(e) => setFirst(e.target.value)} placeholder={props.columns[0]?.name} /></label>}
        {kind === "range" && <>
          <label>{tr("최솟값")}<input value={first} onChange={(e) => setFirst(e.target.value)} placeholder="0" /></label>
          <label>{tr("최댓값")}<input value={second} onChange={(e) => setSecond(e.target.value)} placeholder="2026-12-31" /></label>
        </>}
        {kind === "pattern" && <label>{tr("정규식")}<input value={first} onChange={(e) => setFirst(e.target.value)} placeholder="[A-Z]-\d{3}" /></label>}
        {kind === "allowed_values" && <label>{tr("허용 값 (쉼표 구분)")}<input value={first} onChange={(e) => setFirst(e.target.value)} /></label>}
        {kind === "outliers" && <label>{tr("기준 배수")}<input value={first} onChange={(e) => setFirst(e.target.value)} placeholder="1.5" /></label>}
        <button disabled={busy || props.columns.length === 0} onClick={add}>{tr("규칙 추가")}</button>
      </div>
      {rules.length > 0 && <ul>
        {rules.map((rule, i) => (
          <li key={i}>{describe(rule)} <button disabled={busy} onClick={() => update(rules.filter((_, j) => j !== i))}>{tr("삭제")}</button></li>
        ))}
      </ul>}
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <button disabled={busy || rules.length === 0} onClick={() => void run(async () => setReport(await api.checkDataQuality(props.table, rules)))}>{tr("검사 실행")}</button>
      </div>
      {error && <p className="error">{error}</p>}
      {report && report.table === props.table && <div>
        <p className="muted">{tr("검사 결과")}: {report.rows.toLocaleString()} {tr("행")} · {tr("규칙 위반 행")} {report.failed_rows.toLocaleString()} ({percent(report.failed_rows, report.rows)})</p>
        <div style={{ overflow: "auto", maxHeight: 260 }}>
          <table>
            <thead><tr><th>{tr("규칙")}</th><th>{tr("위반 행")}</th><th>{tr("비율")}</th><th>{tr("예시 (행 번호: 값)")}</th></tr></thead>
            <tbody>{report.results.map((result, i) => (
              <tr key={i}>
                <td>{result.label}</td>
                <td>{result.failed.toLocaleString()}</td>
                <td>{percent(result.failed, result.checked)}</td>
                <td>{result.examples.slice(0, 5).map(([rid, value]) => `${rid}: ${value}`).join(" · ")}{result.examples.length > 5 ? " …" : ""}</td>
              </tr>
            ))}</tbody>
          </table>
        </div>
        {report.failed_rows > 0 && <div style={{ display: "flex", gap: 6, alignItems: "end", flexWrap: "wrap" }}>
          <label>{tr("위반 행을 저장할 데이터 시트")}<input value={output} onChange={(e) => setOutput(e.target.value)} /></label>
          <button disabled={busy || !output.trim()} onClick={() => void run(async () => {
            const table = await api.saveQualityFailures(props.table, rules, output.trim());
            await props.onSaved(table);
          })}>{tr("위반 행 저장")}</button>
        </div>}
      </div>}
    </details>
  );
}
