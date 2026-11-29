import { useEffect, useState } from "react";
import { api, errorText, type AiAnswer, type TableInfo } from "../api";
import { tr } from "../i18n";

const SETTINGS = "cellx.ai";

function loadSettings(): { endpoint: string; model: string } {
  try {
    const saved = JSON.parse(localStorage.getItem(SETTINGS) ?? "{}");
    return { endpoint: saved.endpoint || "http://localhost:11434", model: saved.model || "" };
  } catch {
    return { endpoint: "http://localhost:11434", model: "" };
  }
}

/**
 * Questions about a data sheet for a model running on this machine. Which
 * server and model are used is remembered on this machine only.
 */
export function AiPanel(props: { tables: TableInfo[]; onCreate(sql: string, name: string): Promise<void> }) {
  const [settings, setSettings] = useState(loadSettings);
  const [models, setModels] = useState<string[]>([]);
  const [table, setTable] = useState("");
  const [question, setQuestion] = useState("");
  const [mode, setMode] = useState<"explain" | "sql">("explain");
  const [answer, setAnswer] = useState<AiAnswer | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [output, setOutput] = useState("ai_result");
  const source = table || props.tables[0]?.name || "";

  useEffect(() => {
    try {
      localStorage.setItem(SETTINGS, JSON.stringify(settings));
    } catch {
      /* not remembered */
    }
  }, [settings]);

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

  const loadModels = () => run(async () => {
    const list = await api.aiModels(settings.endpoint);
    setModels(list);
    if (!settings.model && list[0]) setSettings((s) => ({ ...s, model: list[0] }));
    if (list.length === 0) setError(tr("서버에 설치된 모델이 없습니다. 예: ollama pull qwen2.5"));
  });

  return (
    <details>
      <summary>{tr("로컬 AI 분석")}</summary>
      <p className="muted">{tr("이 PC에서 실행 중인 Ollama·LM Studio 같은 AI 서버에 질문합니다. 데이터 시트의 열 정보와 통계, 처음 20행만 보내며 PC 밖으로는 연결하지 않습니다.")}</p>
      <label>{tr("AI 서버 주소")}<input value={settings.endpoint} onChange={(e) => setSettings({ ...settings, endpoint: e.target.value })} /></label>
      <div style={{ display: "flex", gap: 6, alignItems: "end" }}>
        <label style={{ flex: 1 }}>{tr("모델")}
          <select value={settings.model} onChange={(e) => setSettings({ ...settings, model: e.target.value })}>
            {!models.includes(settings.model) && <option value={settings.model}>{settings.model || "—"}</option>}
            {models.map((m) => <option key={m} value={m}>{m}</option>)}
          </select>
        </label>
        <button disabled={busy} onClick={() => void loadModels()}>{tr("모델 불러오기")}</button>
      </div>
      <label>{tr("데이터 시트")}
        <select value={source} onChange={(e) => setTable(e.target.value)}>
          {props.tables.map((t) => <option key={t.name} value={t.name}>{t.name}</option>)}
        </select>
      </label>
      <div style={{ display: "flex", gap: 10 }}>
        <label className="check"><input type="radio" checked={mode === "explain"} onChange={() => setMode("explain")} /> {tr("질문하기")}</label>
        <label className="check"><input type="radio" checked={mode === "sql"} onChange={() => setMode("sql")} /> {tr("SQL 만들기")}</label>
      </div>
      <textarea rows={3} value={question} onChange={(e) => setQuestion(e.target.value)} placeholder={mode === "sql" ? tr("예: 지역별 월 매출 합계") : tr("예: 이 데이터에서 눈에 띄는 점은?")} />
      <button className="primary" disabled={busy || !source || !question.trim() || !settings.model} onClick={() => void run(async () => {
        setAnswer(await api.aiAsk(settings.endpoint, settings.model, source, question, mode));
      })}>{busy ? tr("답변을 기다리는 중…") : tr("보내기")}</button>
      {error && <p className="error">{error}</p>}
      {answer && <div>
        <pre className="ai-answer">{answer.answer}</pre>
        {answer.sql_error && <p className="error">{answer.sql_error}</p>}
        {answer.sql && !answer.sql_error && <>
          <p className="muted">{tr("미리보기 (최대 50행)")}</p>
          <div style={{ overflow: "auto", maxHeight: 220 }}>
            <table>
              <thead><tr>{answer.columns.map((c) => <th key={c}>{c}</th>)}</tr></thead>
              <tbody>{answer.rows.map((r, i) => <tr key={i}>{r.map((v, j) => <td key={j}>{v}</td>)}</tr>)}</tbody>
            </table>
          </div>
          <div style={{ display: "flex", gap: 6, alignItems: "end" }}>
            <label style={{ flex: 1 }}>{tr("결과 시트 이름")}<input value={output} onChange={(e) => setOutput(e.target.value)} /></label>
            <button disabled={busy || !output.trim()} onClick={() => void run(() => props.onCreate(answer.sql!, output.trim()))}>{tr("데이터 시트로 저장")}</button>
          </div>
        </>}
      </div>}
    </details>
  );
}
