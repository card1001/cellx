import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { api } from "../api";
import type { Session } from "../appTypes";
import { complete, isTyping } from "../autocomplete";

interface Cache {
  key: string;
  entries?: string[];
  /** Of the last change of the editor. */
  typing: boolean;
  composing: boolean;
}

/** Suggests the column's text while a cell is typed into. */
export function useEntryCompletion(props: {
  enabled: boolean;
  session: Session | null;
  sessionRef: RefObject<Session | null>;
  setSession(s: Session): void;
  cellInput: RefObject<HTMLTextAreaElement | null>;
  barInput: RefObject<HTMLTextAreaElement | null>;
}) {
  const cache = useRef<Cache | null>(null);
  const { session } = props;

  // The next edit reads the column again.
  useEffect(() => {
    if (!session) cache.current = null;
  }, [session]);

  // Selects what was added, so that typing on replaces it.
  useLayoutEffect(() => {
    const c = session?.complete;
    if (!session || !c || c.shown === c.typed || session.text !== c.shown) return;
    const el = (session.origin === "bar" ? props.barInput : props.cellInput).current;
    if (el && el.value === c.shown) el.setSelectionRange(c.typed.length, c.shown.length);
  }, [session?.complete]);

  /** The session after the editor changed from `before` to `next.text`. */
  return (next: Session, before: Session | null, composing: boolean, inputType?: string): Session => {
    const plain: Session = { ...next, complete: undefined };
    if (!props.enabled || next.tab.kind !== "sheet") return plain;
    const was = before?.complete && before.text === before.complete.shown ? before.complete.typed : (before?.text ?? "");
    const typing = isTyping(was, next.text, next.caret, inputType);
    const key = `${next.tab.index}:${next.pos.r}:${next.pos.c}`;
    if (cache.current?.key !== key) {
      const created: Cache = { key, typing, composing };
      cache.current = created;
      if (next.text.startsWith("=")) cache.current = null;
      else
        void api.columnEntries(next.tab.index, next.pos.r, next.pos.c).then(
          (entries) => {
            created.entries = entries;
            const now = props.sessionRef.current;
            if (cache.current !== created || !created.typing || !now || now.complete || now.caret !== now.text.length) return;
            const found = complete(entries, now.text, created.composing);
            if (found.complete) props.setSession({ ...now, ...found });
          },
          () => {},
        );
    }
    if (!cache.current) return plain;
    cache.current.typing = typing;
    cache.current.composing = composing;
    if (!typing || !cache.current.entries) return plain;
    return { ...plain, ...complete(cache.current.entries, next.text, composing) };
  };
}
