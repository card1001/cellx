import { useEffect, useState } from "react";
import { api, isTauri } from "../api";
import { tr } from "../i18n";
import { clearRecent, forget, MAX_RECENT, type Recent, setLimit, splitPath, togglePin } from "../recentFiles";
import { Modal } from "./Dialogs";

export function RecentFilesDialog(props: {
  recent: Recent;
  onChange(next: Recent): void;
  onOpen(path: string): void;
  onClose(): void;
}) {
  const { recent } = props;
  const [missing, setMissing] = useState<Set<string>>(new Set());
  const paths = recent.files.map((f) => f.path);
  const listed = paths.join("\n");
  useEffect(() => {
    if (!isTauri() || !paths.length) return;
    let live = true;
    void api.filesExist(paths).then((found) => {
      if (live) setMissing(new Set(paths.filter((_, i) => !found[i])));
    }).catch(() => {});
    return () => {
      live = false;
    };
  }, [listed]);
  return (
    <Modal title={tr("최근 파일")} onClose={props.onClose} wide>
      <div className="modal-body">
        {!recent.files.length && <p>{tr(recent.limit ? "최근에 연 파일이 없습니다." : "최근 파일 목록을 껐습니다.")}</p>}
        <ul className="recent-files">
          {recent.files.map((f) => {
            const [name, folder] = splitPath(f.path);
            const gone = missing.has(f.path);
            return (
              <li key={f.path} title={f.path}>
                <button className="recent-open" disabled={gone} onClick={() => props.onOpen(f.path)}>
                  <b>{f.pinned ? "📌 " : ""}{name}</b>
                  <small>{gone ? `${tr("파일 없음")} · ` : ""}{folder}</small>
                </button>
                <button onClick={() => props.onChange(togglePin(recent, f.path))}>{tr(f.pinned ? "고정 해제" : "고정")}</button>
                <button onClick={() => props.onChange(forget(recent, f.path))}>{tr("목록에서 제거")}</button>
              </li>
            );
          })}
        </ul>
        <label>
          {tr("표시할 최근 파일 수 (0: 끄고 목록 지우기)")}{" "}
          {/* Applied on leaving the box: typing "15" must not pass through 1. */}
          <input
            type="number"
            min={0}
            max={MAX_RECENT}
            key={recent.limit}
            defaultValue={recent.limit}
            onBlur={(e) => e.target.value !== "" && props.onChange(setLimit(recent, Number(e.target.value)))}
            onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
          />
        </label>
        <div className="actions">
          <button disabled={!recent.files.length} onClick={() => props.onChange(clearRecent(recent))}>{tr("모두 지우기")}</button>
          <button className="primary" autoFocus onClick={props.onClose}>{tr("닫기")}</button>
        </div>
      </div>
    </Modal>
  );
}
