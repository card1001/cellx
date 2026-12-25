// '작업 스케줄러에 등록…' in the automatic-report dialog: the text to register
// with the OS scheduler, to copy or save, and a dry run of the registered
// command. The app registers nothing itself (docs/design/auto-report.md).
import { useEffect, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { errorText, api } from "../api";
import type { OsTaskInfo } from "../api";
import { tr } from "../i18n";
import { runSummary } from "../reports";

export function OsTaskPanel(props: { reportId: string; disabled: boolean; unsaved: boolean }) {
  const [open, setOpen] = useState(false);
  const [info, setInfo] = useState<OsTaskInfo | null>(null);
  const [checking, setChecking] = useState(false);
  const [note, setNote] = useState("");
  const [error, setError] = useState("");
  const shown = open && !props.disabled;

  // Read again each time it is shown: the definition may have been applied since.
  useEffect(() => {
    setInfo(null);
    setNote("");
    setError("");
    if (!shown) return;
    let gone = false;
    api.reportOsTask(props.reportId).then(
      (i) => !gone && setInfo(i),
      (e) => !gone && setError(errorText(e)),
    );
    return () => {
      gone = true;
    };
  }, [shown, props.reportId]);

  const guard = async (work: () => Promise<void>) => {
    setError("");
    setNote("");
    try {
      await work();
    } catch (e) {
      setError(errorText(e));
    }
  };
  const copy = (text: string) =>
    guard(async () => {
      await navigator.clipboard.writeText(text);
      setNote(tr("복사했습니다."));
    });
  const save = () =>
    guard(async () => {
      const dir = await openDialog({ directory: true, multiple: false });
      if (typeof dir !== "string") return;
      const paths = await api.saveReportOsTask(props.reportId, dir);
      setNote(`${tr("저장했습니다. 저장한 폴더에서 아래 명령을 실행하세요")}: ${paths.join(", ")}`);
    });
  const check = () =>
    guard(async () => {
      setChecking(true);
      try {
        const r = await api.checkReportOsTask(props.reportId);
        setNote(`${tr(r.status === "failed" ? "실패했습니다" : "끝났습니다")}: ${runSummary(r)}${r.error ? ` — ${r.error}` : ""}`);
        const problems = r.problems.map((p) => `${p.field}: ${p.message}`).join(", ");
        if (problems) setError(problems);
      } finally {
        setChecking(false);
      }
    });
  const block = (label: string, text: string) => (
    <div key={label}>
      <div className="cf-row">
        <span>{label}</span>
        <button onClick={() => void copy(text)} aria-label={`${tr("복사")}: ${label}`}>{tr("복사")}</button>
      </div>
      <pre style={{ maxHeight: 160, overflow: "auto", userSelect: "text" }}>{text}</pre>
    </div>
  );

  return (
    <div>
      <button disabled={props.disabled} aria-expanded={shown} onClick={() => setOpen(!open)}>{tr("작업 스케줄러에 등록…")}</button>
      {shown && info && (
        <>
          <p className="muted">{tr("CellX가 직접 등록하지 않습니다. 파일을 저장한 폴더에서 명령을 실행해 등록하세요. 같은 보고서의 앱 안 예약은 꺼 두세요.")}</p>
          {props.unsaved && <p role="alert">{tr("예약 실행은 저장된 프로젝트 파일을 씁니다. 프로젝트를 저장하세요.")}</p>}
          {info.files.map((f) => block(f.name, f.content))}
          {block(tr("등록 명령"), info.commands.join("\n"))}
          {block(tr("점검 명령"), info.check_command)}
          <ul className="muted">
            {info.notes.map((n) => (
              <li key={n}>{tr(n)}</li>
            ))}
          </ul>
          <div className="cf-row">
            <button onClick={() => void save()}>{tr("파일 저장...")}</button>
            <button disabled={checking} onClick={() => void check()}>{checking ? tr("실행 중…") : tr("등록 점검")}</button>
          </div>
          <p className="muted">{tr("등록 점검은 저장된 파일로 점검 실행을 합니다. 작업 스케줄러의 계정·환경 변수와는 다를 수 있습니다.")}</p>
        </>
      )}
      {note && <p aria-live="polite">{note}</p>}
      {error && <p role="alert" style={{ color: "var(--danger, #b42318)" }}>{error}</p>}
    </div>
  );
}
