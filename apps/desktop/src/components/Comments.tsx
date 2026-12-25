// 댓글(스레드 메모): the box at a cell and the panel of every comment in the workbook.
import { useEffect, useState } from "react";
import { api, type CommentEntry, type CommentThread } from "../api";
import { getActiveLocale, tr } from "../i18n";
import { colName } from "../grid/model";

// 댓글에 쓰는 이름: 앱 설정이라 화면(localStorage)이 보관한다. 운영 체제의 사용자 이름은 쓰지 않는다.
const AUTHOR_KEY = "cellx.commentAuthor";

export function loadCommentAuthor(): string {
  try {
    return localStorage.getItem(AUTHOR_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveCommentAuthor(name: string): string {
  const trimmed = name.trim();
  try {
    localStorage.setItem(AUTHOR_KEY, trimmed);
  } catch {
    /* kept for this run only */
  }
  return trimmed;
}

/** A UTC date of a file in the reader's own time. */
export function commentTime(date: string): string {
  const d = new Date(date);
  return date && !Number.isNaN(d.getTime()) ? d.toLocaleString(getActiveLocale()) : "";
}

/** Text to type into, sent with the button or Ctrl+Enter. */
function Writer(props: { initial?: string; label: string; button: string; autoFocus?: boolean; onSend(text: string): Promise<boolean>; onCancel?(): void }) {
  const [text, setText] = useState(props.initial ?? "");
  const [busy, setBusy] = useState(false);
  const send = async () => {
    if (busy || !text.trim()) return;
    setBusy(true);
    if (await props.onSend(text)) setText("");
    setBusy(false);
  };
  return (
    <div className="comment-writer">
      <textarea
        aria-label={props.label}
        placeholder={props.label}
        autoFocus={props.autoFocus}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
            e.preventDefault();
            void send();
          }
        }}
      />
      <div className="comment-actions">
        <button type="button" disabled={busy || !text.trim()} onClick={() => void send()}>
          {props.button}
        </button>
        {props.onCancel && (
          <button type="button" onClick={props.onCancel}>
            {tr("취소")}
          </button>
        )}
      </div>
    </div>
  );
}

function NameForm(props: { initial: string; onSave(name: string): void; onCancel?(): void }) {
  const [name, setName] = useState(props.initial);
  return (
    <form
      className="comment-writer"
      onSubmit={(e) => {
        e.preventDefault();
        if (name.trim()) props.onSave(name);
      }}
    >
      <label>
        {tr("댓글에 표시할 이름")}
        <input autoFocus value={name} maxLength={100} onChange={(e) => setName(e.target.value)} />
      </label>
      <div className="muted">{tr("이 이름은 파일에 저장되어 다른 사람에게 보입니다.")}</div>
      <div className="comment-actions">
        <button type="submit" disabled={!name.trim()}>
          {tr("확인")}
        </button>
        {props.onCancel && (
          <button type="button" onClick={props.onCancel}>
            {tr("취소")}
          </button>
        )}
      </div>
    </form>
  );
}

export function CommentBox(props: {
  x: number;
  y: number;
  thread?: CommentThread;
  author: string;
  /** Shown while the pointer is over the cell: nothing to press. */
  preview?: boolean;
  onAuthor(name: string): void;
  onAdd(text: string): Promise<boolean>;
  onEdit(id: string, text: string): Promise<boolean>;
  onDelete(id: string): Promise<boolean>;
  onResolve(id: string, resolved: boolean): Promise<boolean>;
  onClose(): void;
}) {
  const [editing, setEditing] = useState<string | null>(null);
  const [renaming, setRenaming] = useState(false);
  const { thread, author, preview } = props;
  const root = thread?.entries[0];
  const own = (e: CommentEntry) => !!author && e.author === author;
  const remove = (e: CommentEntry) => {
    const others = e === root && thread!.entries.length > 1;
    if (!others || window.confirm(tr("답글까지 댓글 전체를 삭제할까요?"))) void props.onDelete(e.id);
  };
  return (
    <div
      className="comment-box"
      role="dialog"
      aria-label={tr("댓글")}
      style={{ left: props.x, top: props.y }}
      onMouseDown={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.stopPropagation()}
      onWheel={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          props.onClose();
        }
      }}
    >
      {!preview && (
        <div className="comment-head">
          {thread && root && (
            <button type="button" onClick={() => void props.onResolve(root.id, !thread.resolved)}>
              {tr(thread.resolved ? "다시 열기" : "해결")}
            </button>
          )}
          <button type="button" className="x" onClick={props.onClose} aria-label={tr("닫기")}>
            ✕
          </button>
        </div>
      )}
      {thread?.resolved && <div className="muted">{tr("해결됨")}</div>}
      {thread?.entries.map((e) => (
        <div key={e.id} className="comment-entry">
          <div>
            <b>{e.author}</b> <span className="muted">{commentTime(e.date)}</span>
          </div>
          {editing === e.id ? (
            <Writer
              initial={e.text}
              label={tr("댓글 편집")}
              button={tr("저장")}
              autoFocus
              onSend={async (text) => {
                const ok = await props.onEdit(e.id, text);
                if (ok) setEditing(null);
                return ok;
              }}
              onCancel={() => setEditing(null)}
            />
          ) : (
            <div className="comment-text">{e.text}</div>
          )}
          {!preview && own(e) && editing !== e.id && (
            <div className="comment-actions">
              <button type="button" className="link" onClick={() => setEditing(e.id)}>
                {tr("편집")}
              </button>
              <button type="button" className="link" onClick={() => remove(e)}>
                {tr("삭제")}
              </button>
            </div>
          )}
        </div>
      ))}
      {!preview &&
        (!author || renaming ? (
          <NameForm
            initial={author}
            onSave={(name) => {
              props.onAuthor(name);
              setRenaming(false);
            }}
            onCancel={renaming ? () => setRenaming(false) : undefined}
          />
        ) : (
          <>
            {!thread?.resolved && (
              <Writer label={tr(thread ? "답글" : "새 댓글")} button={tr(thread ? "답글 달기" : "댓글 달기")} autoFocus={!thread} onSend={props.onAdd} />
            )}
            <div className="muted">
              {tr("이름")}: {author}{" "}
              <button type="button" className="link" onClick={() => setRenaming(true)}>
                {tr("바꾸기")}
              </button>
            </div>
          </>
        ))}
    </div>
  );
}

export function CommentsPanel(props: {
  /** Changes when the workbook may have. */
  version: unknown;
  sheets: string[];
  onGoTo(thread: CommentThread): void;
  onClose(): void;
}) {
  const [threads, setThreads] = useState<CommentThread[] | null>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    let live = true;
    api
      .commentThreads(null)
      .then((t) => live && setThreads(t))
      .catch(() => live && setThreads([]));
    return () => {
      live = false;
    };
  }, [props.version, props.sheets]);
  const shown = (threads ?? []).filter((t) => !open || !t.resolved);
  return (
    <div className="float-panel comments-panel" role="dialog" aria-label={tr("댓글 패널")} onKeyDown={(e) => e.key === "Escape" && (e.stopPropagation(), props.onClose())}>
      <div className="modal-title">
        <span>{tr("댓글")}</span>
        <button className="x" onClick={props.onClose} aria-label={tr("닫기")}>
          ✕
        </button>
      </div>
      <div className="audit-body">
        <label className="rcheck">
          <input type="checkbox" checked={open} onChange={(e) => setOpen(e.target.checked)} />
          {tr("해결되지 않은 댓글만")}
        </label>
        {threads && shown.length === 0 && <p className="muted">{tr("댓글이 없습니다.")}</p>}
        <ul className="comments-list">
          {shown.map((t) => (
            <li key={t.entries[0].id}>
              <button type="button" onClick={() => props.onGoTo(t)}>
                <b>
                  {props.sheets[t.sheet] ?? ""}!{colName(t.col)}
                  {t.row}
                </b>{" "}
                <span className="muted">
                  {t.entries[0].author} {commentTime(t.entries[0].date)}
                  {t.entries.length > 1 && ` · ${tr("답글")} ${t.entries.length - 1}`}
                  {t.resolved && ` · ${tr("해결됨")}`}
                </span>
                <span className="comment-text">{t.entries[0].text}</span>
              </button>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
