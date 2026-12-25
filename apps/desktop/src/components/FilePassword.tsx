// 파일 → 암호 설정 (Excel's 통합 문서 보호 → 암호 설정) and the prompt for
// opening a protected file. The password lives only in these inputs and in the
// call that carries it to the backend.
import { useState } from "react";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

/** Excel's longest password. */
const MAX_LENGTH = 255;

/** `onDone`: the new password, null to remove it, undefined when cancelled. */
export function FilePasswordDialog(props: { encrypted: boolean; onDone(password: string | null | undefined): void }) {
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [mismatch, setMismatch] = useState(false);
  return (
    <Modal title={tr("암호 설정")} onClose={() => props.onDone(undefined)}>
      <form
        className="modal-body shape-fmt"
        onSubmit={(e) => {
          e.preventDefault();
          if (password !== again) return setMismatch(true);
          props.onDone(password || null);
        }}
      >
        <div className="hint">{tr("파일을 저장할 때 AES-256으로 암호화합니다. 잊어버린 암호는 복구할 수 없습니다.")}</div>
        <div className="hint">{tr("xlsx와 .cellx에 데이터 시트까지 적용됩니다. CSV·PDF·이미지와 데이터 시트 하나만 내보낸 파일은 암호화되지 않습니다.")}</div>
        {props.encrypted && <div className="hint">{tr("지금 암호가 설정되어 있습니다. 비워 두고 확인하면 암호를 제거합니다.")}</div>}
        <label className="shape-fmt-row">
          <span>{tr("암호:")}</span>
          <input type="password" autoFocus maxLength={MAX_LENGTH} autoComplete="new-password" value={password}
            onChange={(e) => { setPassword(e.target.value); setMismatch(false); }} />
        </label>
        <label className="shape-fmt-row">
          <span>{tr("암호 확인:")}</span>
          <input type="password" maxLength={MAX_LENGTH} autoComplete="new-password" value={again} disabled={!password}
            onChange={(e) => { setAgain(e.target.value); setMismatch(false); }} />
        </label>
        {mismatch && <div className="err-text" role="alert">{tr("확인 암호가 일치하지 않습니다.")}</div>}
        <div className="actions">
          <button type="submit" className="primary" disabled={!password && !props.encrypted}>{tr("확인")}</button>
          <button type="button" onClick={() => props.onDone(undefined)}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}

/** `onDone`: the typed password, or null when cancelled. */
export function OpenPasswordDialog(props: { name: string; wrong: boolean; onDone(password: string | null): void }) {
  const [password, setPassword] = useState("");
  return (
    <Modal title={tr("암호 입력")} onClose={() => props.onDone(null)}>
      <form
        className="modal-body shape-fmt"
        onSubmit={(e) => {
          e.preventDefault();
          if (password) props.onDone(password);
        }}
      >
        <div className="hint">{tr("암호로 보호된 파일입니다.")} {props.name}</div>
        {props.wrong && <div className="err-text" role="alert">{tr("암호가 올바르지 않습니다. 다시 입력하세요.")}</div>}
        <label className="shape-fmt-row">
          <span>{tr("암호:")}</span>
          <input type="password" autoFocus autoComplete="off" value={password} onChange={(e) => setPassword(e.target.value)} />
        </label>
        <div className="actions">
          <button type="submit" className="primary" disabled={!password}>{tr("확인")}</button>
          <button type="button" onClick={() => props.onDone(null)}>{tr("취소")}</button>
        </div>
      </form>
    </Modal>
  );
}
