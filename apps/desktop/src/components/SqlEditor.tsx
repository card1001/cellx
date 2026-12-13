// SQL editor (docs/design/sql-editor.md 6.4): DuckDB SELECT over the data
// sheets with completion, a 200-row preview, saving the result as a data
// sheet, elapsed time and cancel while it runs, and the error's line.
// The same editor writes a data cleaning SQL step (`step`): there the
// previous steps' result is `input`, the preview runs the pipeline, and the
// statement goes into the step list instead of making a data sheet.

import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { api, errorText, type SqlPlan, type SqlPreview, type TableInfo } from "../api";
import { formatCount } from "../appUtils";
import { formatScalar } from "../grid/sources";
import { tr } from "../i18n";
import { complete, errorLine, lineRange, pushHistory, type Completion, type CompletionTable } from "../sqlComplete";
import { highlightLines } from "../sqlHighlight";

const HISTORY_KEY = "cellx.sqlHistory";
const TICK_MS = 100;

function loadHistory(): string[] {
  try {
    const saved = JSON.parse(localStorage.getItem(HISTORY_KEY) ?? "[]");
    return Array.isArray(saved) ? saved.filter((s): s is string => typeof s === "string") : [];
  } catch {
    return [];
  }
}

function saveHistory(history: string[]) {
  try {
    localStorage.setItem(HISTORY_KEY, JSON.stringify(history));
  } catch {
    /* recent statements are a convenience only */
  }
}

/** `0:03.2` for a running query. */
export function formatElapsed(ms: number): string {
  const tenths = Math.floor(ms / 100);
  const minutes = Math.floor(tenths / 600);
  const seconds = ((tenths % 600) / 10).toFixed(1).padStart(4, "0");
  return `${minutes}:${seconds}`;
}

/** `0.18초` / `2.4초` after a query. */
export function formatSeconds(ms: number): string {
  const s = ms / 1000;
  return `${s < 1 ? s.toFixed(2) : s.toFixed(1)}${tr("초")}`;
}

function defaultSql(tables: TableInfo[]): string {
  const first = tables[0];
  if (!first) return "SELECT 1 AS x";
  const group = first.columns.find((c) => c.kind === "Text") ?? first.columns[0];
  const name = (n: string) => (/^[A-Za-z_가-힣][A-Za-z0-9_가-힣]*$/.test(n) ? n : `"${n.replace(/"/g, '""')}"`);
  return `SELECT ${group ? name(group.name) : "*"}, COUNT(*) AS cnt\nFROM ${name(first.name)}\nGROUP BY 1\nORDER BY 2 DESC`;
}

const HighlightLine = memo(function HighlightLine({ html }: { html: string }) {
  return <div dangerouslySetInnerHTML={{ __html: html || "<br>" }} />;
});

type Status =
  | { kind: "idle" }
  | { kind: "running"; started: number; label: string; cancellable: boolean }
  | { kind: "previewed"; rows: number; truncated: boolean; ms: number }
  | { kind: "saved"; table: string; rows: number; ms: number }
  | { kind: "recipe" }
  | { kind: "explained"; ms: number }
  | { kind: "cancelled" };

/** A data cleaning SQL step being written (design 6.4). */
export interface SqlStepMode {
  /** The previous steps' result columns, completed as `input`; null while unknown. */
  input: CompletionTable | null;
  /** The pipeline's preview with this statement as the step. */
  preview(sql: string): Promise<SqlPreview>;
  /** The same pipeline's query plan. */
  explain(sql: string, analyze: boolean): Promise<SqlPlan>;
  submitLabel: string;
  onSubmit(sql: string): void;
  initialSql?: string;
}

export function SqlEditor(props: {
  tables: TableInfo[];
  onSaved?(table: TableInfo): Promise<void>;
  /** "Save as recipe": a one-step SQL pipeline for data cleaning. */
  onRecipe?(sql: string): Promise<void>;
  step?: SqlStepMode;
}) {
  const step = props.step;
  const [sql, setSql] = useState(() => step ? step.initialSql ?? "SELECT *\nFROM input" : defaultSql(props.tables));
  const [name, setName] = useState("result");
  const [preview, setPreview] = useState<SqlPreview | null>(null);
  const [plan, setPlan] = useState<string | null>(null);
  const [analyze, setAnalyze] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<Status>({ kind: "idle" });
  const [now, setNow] = useState(() => Date.now());
  const [history, setHistory] = useState<string[]>(loadHistory);
  const [functions, setFunctions] = useState<string[]>([]);
  const [completion, setCompletion] = useState<Completion | null>(null);
  const [selected, setSelected] = useState(0);
  const input = useRef<HTMLTextAreaElement>(null);
  const paint = useRef<HTMLPreElement>(null);
  const running = status.kind === "running";
  const highlighted = useMemo(() => highlightLines(sql), [sql]);

  // The coloured text follows the textarea, which has the real scroll position.
  const syncScroll = () => {
    if (input.current && paint.current) paint.current.scrollTop = input.current.scrollTop;
  };
  useLayoutEffect(syncScroll, [sql]);

  useEffect(() => {
    let live = true;
    api
      .sqlFunctions()
      .then((list) => live && setFunctions(list))
      .catch(() => {
        /* completion still offers tables, columns and keywords */
      });
    return () => {
      live = false;
    };
  }, []);

  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setNow(Date.now()), TICK_MS);
    return () => window.clearInterval(timer);
  }, [running]);

  const tables: CompletionTable[] = useMemo(() => props.tables.map((t) => ({ name: t.name, columns: t.columns })), [props.tables]);
  const badLine = error ? errorLine(error) : null;
  const badLineText = badLine ? sql.split("\n")[badLine - 1] : undefined;

  const remember = (text: string) => {
    const next = pushHistory(history, text);
    setHistory(next);
    saveHistory(next);
  };

  // A step's preview is not a monitored job, so it has nothing to cancel.
  const execute = async <T,>(label: string, job: () => Promise<T>, cancellable = !step): Promise<T | null> => {
    setCompletion(null);
    setError(null);
    setStatus({ kind: "running", started: Date.now(), label, cancellable });
    setNow(Date.now());
    remember(sql);
    try {
      return await job();
    } catch (e) {
      const message = errorText(e);
      if (/취소|cancel/i.test(message)) setStatus({ kind: "cancelled" });
      else {
        setError(message);
        setStatus({ kind: "idle" });
      }
      return null;
    }
  };

  const runPreview = async () => {
    if (running || !sql.trim()) return;
    const result = await execute(tr("미리 보기"), () => (step ? step.preview(sql) : api.sqlPreview(sql)));
    if (!result) return;
    setPlan(null);
    setPreview(result);
    setStatus({ kind: "previewed", rows: result.rows.length, truncated: result.truncated, ms: result.elapsed_ms });
  };

  const runExplain = async () => {
    if (running || !sql.trim()) return;
    const result = await execute(tr("실행 계획"), () => (step ? step.explain(sql, analyze) : api.sqlExplain(sql, analyze)), true);
    if (!result) return;
    setPreview(null);
    setPlan(result.text);
    setStatus({ kind: "explained", ms: result.elapsed_ms });
  };

  const runSave = async () => {
    const target = name.trim();
    if (running || !sql.trim() || !target) return;
    const existing = props.tables.find((t) => t.name.toLowerCase() === target.toLowerCase());
    if (existing && !window.confirm(`${tr("같은 이름의 데이터 시트를 결과로 바꿉니다. 계속할까요?")}\n${existing.name}`)) return;
    const result = await execute(target, () => api.sqlToTable(sql, target, !!existing));
    if (!result) return;
    setStatus({ kind: "saved", table: result.table.name, rows: result.rows, ms: result.elapsed_ms });
    await props.onSaved?.(result.table);
  };

  const runRecipe = async () => {
    if (running || !sql.trim() || !props.onRecipe) return;
    setError(null);
    remember(sql);
    try {
      await props.onRecipe(sql);
      setStatus({ kind: "recipe" });
    } catch (e) {
      setError(errorText(e));
    }
  };

  const refreshCompletion = (text: string, cursor: number, force: boolean) => {
    const next = complete(text, cursor, { tables, functions, leading: step?.input ? [step.input] : undefined });
    const typed = text[cursor - 1];
    const show = next && (force || next.prefix.length > 0 || (next.context !== "general" && (typed === "." || typed === " ")));
    setCompletion(show ? next : null);
    setSelected(0);
  };

  const accept = (index: number) => {
    const area = input.current;
    if (!completion || !area) return;
    const item = completion.items[index];
    if (!item) return;
    const text = sql.slice(0, completion.from) + item.insert + sql.slice(completion.to);
    const cursor = completion.from + item.insert.length;
    setSql(text);
    setCompletion(null);
    requestAnimationFrame(() => {
      area.focus();
      area.setSelectionRange(cursor, cursor);
    });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      void runPreview();
      return;
    }
    if (e.ctrlKey && e.key === " ") {
      e.preventDefault();
      refreshCompletion(sql, e.currentTarget.selectionStart, true);
      return;
    }
    if (!completion || e.nativeEvent.isComposing) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const n = completion.items.length;
      setSelected((i) => (i + (e.key === "ArrowDown" ? 1 : n - 1)) % n);
    } else if (e.key === "Enter" || e.key === "Tab") {
      e.preventDefault();
      accept(selected);
    } else if (e.key === "Escape") {
      e.preventDefault();
      setCompletion(null);
    }
  };

  const showErrorLine = () => {
    const area = input.current;
    const range = badLine ? lineRange(sql, badLine) : null;
    if (!area || !range) return;
    area.focus();
    area.setSelectionRange(range[0], range[1]);
  };

  return (
    <div className="sql-editor">
      <div className="sql-input">
        <div className="sql-code">
          <pre ref={paint} aria-hidden="true">
            {highlighted.map((html, i) => (
              <HighlightLine key={i} html={html} />
            ))}
          </pre>
          <textarea
            ref={input}
            value={sql}
            spellCheck={false}
            aria-label={tr("SQL 문")}
            onChange={(e) => {
              setSql(e.target.value);
              refreshCompletion(e.target.value, e.target.selectionStart, false);
            }}
            onKeyDown={onKeyDown}
            onBlur={() => setCompletion(null)}
            onScroll={syncScroll}
          />
        </div>
        {completion && (
          <ul className="sql-complete" role="listbox">
            {completion.items.map((item, i) => (
              <li
                key={`${item.kind}:${item.label}`}
                role="option"
                aria-selected={i === selected}
                className={i === selected ? "selected" : undefined}
                onMouseDown={(e) => {
                  e.preventDefault();
                  accept(i);
                }}
              >
                <span className={`sql-kind ${item.kind}`}>{KIND_MARK[item.kind]}</span>
                {item.label}
                {item.detail && <span className="muted"> {item.detail}</span>}
              </li>
            ))}
          </ul>
        )}
      </div>
      <div className="sql-actions">
        <button className="primary" disabled={running} onClick={() => void runPreview()} title="Ctrl+Enter">
          {tr("미리 보기")}
        </button>
        <button disabled={running || !sql.trim()} onClick={() => void runExplain()} title={tr("DuckDB가 이 쿼리를 어떻게 실행하는지 보여 줍니다")}>
          {tr("실행 계획")}
        </button>
        <label title={tr("쿼리를 끝까지 실행해 단계별 행 수와 시간을 잽니다")}>
          <input type="checkbox" checked={analyze} onChange={(e) => setAnalyze(e.target.checked)} />
          {tr("실행하며 시간 재기")}
        </label>
        {history.length > 0 && (
          <select
            aria-label={tr("최근 실행")}
            value=""
            onChange={(e) => {
              if (e.target.value) setSql(e.target.value);
            }}
          >
            <option value="">{tr("최근 실행")}</option>
            {history.map((h) => (
              <option key={h} value={h}>
                {h.replace(/\s+/g, " ").slice(0, 60)}
              </option>
            ))}
          </select>
        )}
      </div>
      {step ? (
        <>
          {props.tables.some((t) => t.name.toLowerCase() === "input") && (
            <p className="muted">{tr("SQL 단계 안에서 input은 앞 단계 결과입니다. 같은 이름의 데이터 시트는 읽을 수 없습니다.")}</p>
          )}
          <button disabled={running || !sql.trim()} onClick={() => step.onSubmit(sql)}>
            {step.submitLabel}
          </button>
        </>
      ) : (
        <>
          <label>
            {tr("결과 시트 이름")}
            <input value={name} onChange={(e) => setName(e.target.value)} />
          </label>
          <div className="sql-actions">
            <button disabled={running || !name.trim()} onClick={() => void runSave()}>
              {tr("데이터 시트로 저장")}
            </button>
            {props.onRecipe && (
              <button disabled={running || !sql.trim()} onClick={() => void runRecipe()} title={tr("데이터 정리에서 다시 실행할 수 있는 SQL 단계 레시피로 저장합니다")}>
                {tr("레시피로 저장")}
              </button>
            )}
          </div>
        </>
      )}
      <div className="sql-status" aria-live="polite">
        {status.kind === "running" && (
          <>
            <span>
              {status.label} {formatElapsed(now - status.started)}
            </span>
            {status.cancellable && <button onClick={() => void api.cancelDataJob()}>{tr("취소")}</button>}
          </>
        )}
        {status.kind === "previewed" && (
          <span>
            {formatCount(status.rows)}
            {status.truncated ? "+" : ""} {tr("행 미리 보기")} · {formatSeconds(status.ms)}
          </span>
        )}
        {status.kind === "saved" && (
          <span>
            {status.table} {formatCount(status.rows)} {tr("행")} · {formatSeconds(status.ms)}
          </span>
        )}
        {status.kind === "recipe" && <span>{tr("레시피로 저장했습니다. 데이터 정리의 저장된 파이프라인에서 실행하세요.")}</span>}
        {status.kind === "explained" && <span>{tr("실행 계획")} · {formatSeconds(status.ms)}</span>}
        {status.kind === "cancelled" && <span className="muted">{tr("취소했습니다")}</span>}
      </div>
      {error && (
        <div className="sql-error" role="alert">
          <pre>{error}</pre>
          {badLine && badLineText !== undefined && (
            <button className="link" onClick={showErrorLine}>
              {tr("줄")} {badLine}: <code>{badLineText}</code>
            </button>
          )}
        </div>
      )}
      {plan !== null && (
        <pre className="sql-plan" aria-label={tr("실행 계획")}>
          {plan}
        </pre>
      )}
      {preview && (
        <div className="sql-preview">
          <table>
            <thead>
              <tr>
                {preview.columns.map((c) => (
                  <th key={c.name} title={c.sql_type}>
                    {c.name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {preview.rows.map((row, r) => (
                <tr key={r}>
                  {row.map((v, c) => {
                    const cell = formatScalar(v, preview.columns[c]?.kind ?? "Text");
                    return (
                      <td key={c} className={cell.numeric ? "num" : cell.error ? "err" : undefined}>
                        {cell.text}
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

const KIND_MARK: Record<Completion["items"][number]["kind"], string> = {
  table: "T",
  column: "C",
  function: "ƒ",
  keyword: "K",
};
