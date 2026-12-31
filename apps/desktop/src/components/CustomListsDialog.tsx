import { errorText } from "../api";
import { useEffect, useState } from "react";
import type { Range } from "../api";
import { applyLists, customLists, listFromRange, listLabel, loadLists, parseEntries, saveLists } from "../customLists";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

/** 옵션 → 사용자 지정 목록. `source`: the selected cells, when a worksheet is shown. */
export function CustomListsDialog(props: { source: { sheet: number; range: Range; label: string } | null; onClose(): void }) {
  const [lists, setLists] = useState(customLists);
  /** The list shown: a user list's index, a built-in one as -(index + 2), or -1 for a new one. */
  const [at, setAt] = useState(-1);
  const [text, setText] = useState("");
  const [error, setError] = useState("");
  const builtIn = at < -1;

  useEffect(() => {
    loadLists().then(setLists, (e) => setError(errorText(e)));
  }, []);

  const show = (i: number, all = lists) => {
    setAt(i);
    setText((i >= 0 ? all.user[i] : i < -1 ? all.built_in[-i - 2] : [])?.join("\n") ?? "");
    setError("");
  };

  const store = async (user: string[][], select: number) => {
    try {
      const next = await saveLists(user);
      setLists(next);
      show(Math.min(select, next.user.length - 1), next);
    } catch (e) {
      setError(errorText(e));
      await applyLists(lists.user).catch(() => {});
    }
  };

  const save = () => {
    const entries = parseEntries(text);
    if (new Set(entries.map((e) => e.toLowerCase())).size < 2) {
      setError(tr("항목을 두 개 이상 입력하세요."));
      return;
    }
    const user = at >= 0 ? lists.user.map((l, i) => (i === at ? entries : l)) : [...lists.user, entries];
    void store(user, at >= 0 ? at : user.length - 1);
  };

  const importCells = async () => {
    if (!props.source) return;
    try {
      const entries = await listFromRange(props.source.sheet, props.source.range);
      if (entries.length < 2) setError(tr("선택한 범위에 텍스트 항목이 두 개 이상 있어야 합니다."));
      else void store([...lists.user, entries], lists.user.length);
    } catch (e) {
      setError(errorText(e));
    }
  };

  return (
    <Modal title={tr("사용자 지정 목록")} wide onClose={props.onClose}>
      <div className="modal-body">
        <div className="cf-row" style={{ alignItems: "stretch" }}>
          <select size={14} style={{ width: "45%" }} aria-label={tr("사용자 지정 목록")} value={at} onChange={(e) => show(Number(e.target.value))}>
            <option value={-1}>{tr("새 목록")}</option>
            {lists.built_in.map((l, i) => (
              <option key={`b${i}`} value={-i - 2}>{listLabel(l)}</option>
            ))}
            {lists.user.map((l, i) => (
              <option key={`u${i}`} value={i}>{`★ ${listLabel(l)}`}</option>
            ))}
          </select>
          <textarea
            style={{ flex: 1 }}
            aria-label={tr("목록 항목")}
            placeholder={tr("한 줄에 한 항목씩 입력하세요.")}
            readOnly={builtIn}
            value={text}
            onChange={(e) => setText(e.target.value)}
          />
        </div>
        {builtIn && <p className="muted">{tr("기본 목록은 바꾸거나 삭제할 수 없습니다.")}</p>}
        {error && <p role="alert">{error}</p>}
        <div className="cf-row">
          <button disabled={!props.source} onClick={() => void importCells()}>
            {tr("선택 영역에서 가져오기")}
            {props.source && ` (${props.source.label})`}
          </button>
        </div>
        <div className="actions">
          <button className="primary" disabled={builtIn} onClick={save}>{tr(at >= 0 ? "수정" : "추가")}</button>
          <button disabled={at < 0} onClick={() => void store(lists.user.filter((_, i) => i !== at), -1)}>{tr("삭제")}</button>
          <button onClick={props.onClose}>{tr("닫기")}</button>
        </div>
      </div>
    </Modal>
  );
}
