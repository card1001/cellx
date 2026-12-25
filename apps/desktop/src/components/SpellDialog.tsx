// 검토 → 맞춤법 검사 (F7). The check runs in Rust; this steps through it.
import { useEffect, useRef, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { errorText, type Range, type RecalcStats, spellApi, type SpellInfo, type SpellOptions, type SpellScript, type SpellStep } from "../api";
import { formatCount } from "../appUtils";
import { colName } from "../grid/model";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

const OPTIONS_KEY = "cellx.spellOptions";

function savedOptions(): SpellOptions {
  const options = { skip_uppercase: true, skip_with_digits: true };
  try {
    return { ...options, ...JSON.parse(localStorage.getItem(OPTIONS_KEY) ?? "{}") };
  } catch {
    return options;
  }
}

/** Reads steps until one needs the user; `null` once `cancelled`. */
export async function untilStop(next: () => Promise<SpellStep>, cancelled: () => boolean, progress: (s: SpellStep) => void): Promise<SpellStep | null> {
  for (;;) {
    const step = await next();
    if (cancelled()) return null;
    if (step.kind !== "working") return step;
    progress(step);
  }
}

const SCRIPT_NAMES: Record<SpellScript, string> = { latin: "영어·라틴 문자", hangul: "한글", cyrillic: "키릴 문자", greek: "그리스 문자" };

/** What the dialog says about the dictionaries in use. */
export function dictionaryNotes(info: SpellInfo): string[] {
  const notes: string[] = [];
  if (!info.dictionaries.some((d) => d.script === "hangul")) notes.push(tr("한국어 사전이 없어 한글 단어는 검사하지 않습니다."));
  if (info.dictionaries.some((d) => d.partial)) notes.push(tr("불러온 사전의 일부 합성어 규칙은 지원하지 않아 맞는 단어가 표시될 수 있습니다."));
  return notes;
}

export function SpellDialog(props: {
  sheet: number;
  row: number;
  col: number;
  /** The selection when more than one cell is selected. */
  ranges: Range[] | null;
  onGoTo(row: number, col: number): void;
  onChanged(stats: RecalcStats): Promise<void>;
  onClose(): void;
}) {
  // Where the check began: the selection moves to each word found.
  const [scope] = useState(() => ({ row: props.row, col: props.col, ranges: props.ranges }));
  const [options, setOptions] = useState(savedOptions);
  const [info, setInfo] = useState<SpellInfo | null>(null);
  const [step, setStep] = useState<SpellStep | null>(null);
  const [to, setTo] = useState("");
  const [busy, setBusy] = useState(true);
  const [cancelled, setCancelled] = useState(false);
  const [error, setError] = useState("");
  const [license, setLicense] = useState<string | null>(null);
  /** Changes when a run is abandoned, so its late answers are dropped. */
  const run = useRef(0);

  const work = async (first: () => Promise<unknown>) => {
    const id = ++run.current;
    const stale = () => run.current !== id;
    setBusy(true);
    setCancelled(false);
    setError("");
    try {
      await first();
      if (stale()) return;
      const next = await untilStop(spellApi.next, stale, setStep);
      if (!next) return;
      setStep(next);
      if (next.kind === "word") {
        setTo(next.suggestions[0] ?? next.word);
        props.onGoTo(next.row, next.col);
      }
      setBusy(false);
    } catch (e) {
      if (stale()) return;
      setError(tr(errorText(e)));
      setBusy(false);
    }
  };

  const start = (o: SpellOptions) =>
    work(async () => {
      setInfo(await spellApi.start(props.sheet, scope.row, scope.col, scope.ranges, o));
    });

  useEffect(() => {
    void start(options);
    return () => {
      run.current++;
    };
  }, []);

  const act = (a: "ignore" | "ignore_all" | "add" | "wrap") => void work(() => spellApi.act(a));
  const change = (all: boolean) =>
    void work(async () => {
      const [, stats] = await spellApi.change(to, all);
      await props.onChanged(stats);
    });

  const toggle = (key: keyof SpellOptions) => {
    const next = { ...options, [key]: !options[key] };
    setOptions(next);
    try {
      localStorage.setItem(OPTIONS_KEY, JSON.stringify(next));
    } catch {
      /* the choice then lasts for this dialog only */
    }
    void start(next);
  };

  const dictionary = async (change: () => Promise<SpellInfo | null>) => {
    try {
      const next = await change();
      if (!next) return;
      setInfo(next);
      void start(options);
    } catch (e) {
      setError(tr(errorText(e)));
    }
  };
  const load = () =>
    dictionary(async () => {
      const path = await openDialog({ filters: [{ name: "Hunspell (.dic, .aff)", extensions: ["dic", "aff"] }] });
      return typeof path === "string" ? spellApi.loadDictionary(path) : null;
    });

  const word = !busy && step?.kind === "word" ? step : null;
  return (
    <Modal title={tr("맞춤법 검사")} onClose={props.onClose}>
      <div className="modal-body">
        {busy && (
          <div role="status">
            {tr("검사하는 중")}
            {step?.kind === "working" && ` ${formatCount(step.done)} / ${formatCount(step.total)}`}
            {cancelled ? (
              <span> · {tr("취소했습니다.")}</span>
            ) : (
              <button
                type="button"
                style={{ marginLeft: 8 }}
                onClick={() => {
                  run.current++;
                  setCancelled(true);
                }}
              >
                {tr("취소")}
              </button>
            )}
          </div>
        )}
        {word && (
          <>
            <div className="muted">{`${colName(word.col)}${word.row}: ${word.text.length > 200 ? `${word.text.slice(0, 200)}…` : word.text}`}</div>
            <div>
              {tr("사전에 없는 단어")}: <strong>{word.word}</strong>
            </div>
            <label>
              {tr("바꿀 내용")}
              <input autoFocus value={to} onChange={(e) => setTo(e.target.value)} />
            </label>
            <label>
              {tr("추천 단어")}
              <select
                size={6}
                value={to}
                onChange={(e) => setTo(e.target.value)}
                onDoubleClick={() => change(false)}
              >
                {word.suggestions.map((s) => (
                  <option key={s} value={s}>{s}</option>
                ))}
              </select>
            </label>
            {word.suggestions.length === 0 && <div className="muted">{tr("추천 단어가 없습니다.")}</div>}
            <div className="cf-row" style={{ flexWrap: "wrap", gap: 6 }}>
              <button type="button" onClick={() => change(false)}>{tr("변경")}</button>
              <button type="button" onClick={() => change(true)}>{tr("모두 변경")}</button>
              <button type="button" onClick={() => act("ignore")}>{tr("한 번 건너뛰기")}</button>
              <button type="button" onClick={() => act("ignore_all")}>{tr("모두 건너뛰기")}</button>
              <button type="button" onClick={() => act("add")}>{tr("사전에 추가")}</button>
            </div>
          </>
        )}
        {!busy && step?.kind === "wrap" && (
          <>
            <div>{tr("시트 끝까지 검사했습니다. 처음부터 계속 검사할까요?")}</div>
            <div className="cf-row" style={{ gap: 6 }}>
              <button type="button" autoFocus onClick={() => act("wrap")}>{tr("계속")}</button>
              <button type="button" onClick={props.onClose}>{tr("닫기")}</button>
            </div>
          </>
        )}
        {!busy && step?.kind === "done" && (
          <div role="status">
            <div>{tr("맞춤법 검사가 끝났습니다.")}</div>
            {step.protected > 0 && <div>{`${tr("보호되어 건너뛴 셀")}: ${formatCount(step.protected)}`}</div>}
            {step.unchecked.length > 0 && <div>{`${tr("사전이 없어 검사하지 않은 문자")}: ${step.unchecked.map((s) => tr(SCRIPT_NAMES[s])).join(", ")}`}</div>}
          </div>
        )}
        {error && <div role="alert">{error}</div>}
        {info && dictionaryNotes(info).map((n) => <div key={n} className="muted">{n}</div>)}
        <label className="check">
          <input type="checkbox" checked={options.skip_uppercase} onChange={() => toggle("skip_uppercase")} /> {tr("대문자로만 된 단어 무시")}
        </label>
        <label className="check">
          <input type="checkbox" checked={options.skip_with_digits} onChange={() => toggle("skip_with_digits")} /> {tr("숫자가 들어 있는 단어 무시")}
        </label>
        <div className="cf-row" style={{ flexWrap: "wrap", gap: 6 }}>
          <button type="button" onClick={() => void load()}>{tr("사전 불러오기...")}</button>
          {info?.dictionaries
            .filter((d) => d.loaded)
            .map((d) => (
              <button type="button" key={d.script} onClick={() => void dictionary(() => spellApi.removeDictionary(d.script))}>
                {`${tr("불러온 사전 제거")}: ${tr(SCRIPT_NAMES[d.script])}`}
              </button>
            ))}
          <button
            type="button"
            className="link"
            onClick={() => (license === null ? void spellApi.license().then(setLicense, (e) => setError(errorText(e))) : setLicense(null))}
          >
            {tr("사전 라이선스")}
          </button>
        </div>
        {license !== null && <pre style={{ maxHeight: 160, overflow: "auto", whiteSpace: "pre-wrap" }}>{license}</pre>}
      </div>
    </Modal>
  );
}
