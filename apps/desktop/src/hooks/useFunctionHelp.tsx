// 함수 도움말: 입력 중 인수 도움말, 함수 인수 창, 함수 삽입 창.
import { useRef, useState, type MutableRefObject, type RefObject } from "react";
import { api } from "../api";
import { FunctionArgs, type ArgsHandle, type ArgsTarget } from "../components/FunctionArgs";
import { FunctionTip } from "../components/FunctionTip";
import { InsertFunction } from "../components/InsertFunction";
import { quoteSheet } from "../formula";
import { lookupFunction, type FunctionSpec } from "../functions/catalog";
import { callAt, nameBeforeCaret, parseCalls } from "../functions/context";
import { functionTipEnabled, rememberFunction, saveFunctionTip } from "../functions/store";
import type { Hit } from "../grid/Grid";
import { colName, type Pos } from "../grid/model";
import type { Locale } from "../i18n";
import type { Session, Tab } from "../appTypes";

interface Deps {
  locale: Locale;
  sessionRef: MutableRefObject<Session | null>;
  setSession(s: Session | null): void;
  newSession(text: string, mode: Session["mode"], origin: Session["origin"], original: string): Session | null;
  currentInput(): Promise<string>;
  tabRef: MutableRefObject<Tab>;
  switchTab(tab: Tab, restore?: boolean): void;
  sheetName(index: number): string;
  commit(): void;
  focusGrid(): void;
  say(message: string, error?: boolean): void;
  barInput: RefObject<HTMLTextAreaElement | null>;
  cellInput: RefObject<HTMLTextAreaElement | null>;
}

/** 창이 열린 동안 잠시 내려놓은 입력. */
interface Held {
  session: Session;
  /** 열기 전에 이미 입력 중이었는지(취소하면 입력으로 돌아간다). */
  editing: boolean;
}

type Open = (Held & { kind: "insert" }) | (Held & { kind: "args"; target: ArgsTarget; id: number });

export function useFunctionHelp(deps: Deps) {
  const [open, setOpenState] = useState<Open | null>(null);
  const openRef = useRef<Open | null>(null);
  const setOpen = (o: Open | null) => {
    openRef.current = o;
    setOpenState(o);
  };
  const [tipOn, setTipOn] = useState(functionTipEnabled);
  const args = useRef<ArgsHandle>(null);
  const counter = useRef(0);
  const dragFrom = useRef<Pos | null>(null);

  /** 지금 입력(없으면 셀의 내용으로 새 입력)을 잠시 내려놓는다. */
  const hold = async (): Promise<Held | null> => {
    const s = deps.sessionRef.current;
    const tab = s?.tab ?? deps.tabRef.current;
    if (tab.kind !== "sheet") {
      deps.say("함수 인수는 워크시트에서 사용합니다");
      return null;
    }
    if (s) return { session: s, editing: true };
    const input = await deps.currentInput();
    const fresh = deps.newSession(input, "edit", "cell", input);
    return fresh && { session: fresh, editing: false };
  };

  const showArgs = (held: Held, spec: FunctionSpec, before: string, after: string, values: string[]) => {
    deps.setSession(null);
    setOpen({ ...held, kind: "args", id: ++counter.current, target: { spec, before, after, values } });
  };

  /** fx 단추: 캐럿(입력 중이 아니면 첫) 함수의 인수 창, 함수가 없으면 함수 삽입. */
  const openArgs = async () => {
    if (openRef.current) return;
    const held = await hold();
    if (!held) return;
    const { text, caret } = held.session;
    let call = held.editing ? (callAt(text, caret)?.call ?? null) : null;
    call ??= parseCalls(text).find((c) => lookupFunction(c.name)) ?? null;
    const spec = call && lookupFunction(call.name);
    if (call && spec) {
      const values = call.args.map((a) => text.slice(a.start, a.end).trim());
      showArgs(held, spec, text.slice(0, call.nameStart), text.slice(call.closed ? call.close + 1 : call.close), values);
    } else openInsertWith(held);
  };

  const openInsertWith = (held: Held) => {
    deps.setSession(null);
    setOpen({ ...held, kind: "insert" });
  };

  const openInsert = async () => {
    if (openRef.current) return;
    const held = await hold();
    if (held) openInsertWith(held);
  };

  /** 함수 이름 바로 뒤의 Ctrl+A. 처리했으면 true. */
  const argsForTypedName = (text: string, caret: number): boolean => {
    const s = deps.sessionRef.current;
    const typed = nameBeforeCaret(text, caret);
    const spec = typed && lookupFunction(typed.name);
    if (!s || s.tab.kind !== "sheet" || !typed || !spec) return false;
    showArgs({ session: s, editing: true }, spec, text.slice(0, typed.start), text.slice(typed.end), []);
    return true;
  };

  const close = (formula: string | null) => {
    const o = openRef.current;
    if (!o) return;
    setOpen(null);
    const s = o.session;
    const t = deps.tabRef.current;
    if (s.tab.kind === "sheet" && (t.kind !== "sheet" || t.index !== s.tab.index)) deps.switchTab(s.tab, true);
    if (formula !== null) {
      if (o.kind === "args") rememberFunction(o.target.spec.name);
      deps.setSession({ ...s, text: formula, caret: formula.length, point: null });
      deps.commit();
    } else if (o.editing) {
      deps.setSession(s);
      requestAnimationFrame(() => (s.origin === "bar" ? deps.barInput : deps.cellInput).current?.focus());
    } else deps.focusGrid();
  };

  const inserted = (spec: FunctionSpec | null) => {
    const o = openRef.current;
    if (!o) return;
    if (!spec) return close(null);
    const { text, caret } = o.session;
    const formula = o.editing && text.startsWith("=");
    showArgs(o, spec, formula ? text.slice(0, caret) : "=", formula ? text.slice(caret) : "", []);
  };

  /** 다른 시트에서 고르면 시트 이름을 붙인다. */
  const otherSheet = (): string | null => {
    const t = deps.tabRef.current;
    const own = openRef.current?.session.tab;
    return t.kind === "sheet" && own?.kind === "sheet" && t.index !== own.index ? deps.sheetName(t.index) : null;
  };

  /** 인수 창이 열려 있으면 시트 클릭을 범위 선택으로 받는다. */
  const pickDown = (h: Hit, column?: { table: string; name: string }): boolean => {
    if (openRef.current?.kind !== "args") return false;
    dragFrom.current = null;
    const sheet = otherSheet();
    const prefix = sheet ? `${quoteSheet(sheet)}!` : "";
    if (column) args.current?.pickText(`${column.table}[${column.name}]`);
    else if (h.area === "colHeader") args.current?.pickText(`${prefix}${colName(h.c)}:${colName(h.c)}`);
    else if (h.area === "rowHeader") args.current?.pickText(`${prefix}${h.r}:${h.r}`);
    else if (h.area === "cell") {
      dragFrom.current = { r: h.r, c: h.c };
      args.current?.pick(dragFrom.current, dragFrom.current, sheet, false);
    }
    return true;
  };
  const pickDrag = (h: Hit) => {
    if (dragFrom.current && openRef.current) args.current?.pick(dragFrom.current, { r: h.r, c: h.c }, otherSheet(), true);
  };
  const pickUp = () => {
    dragFrom.current = null;
  };

  /** 입력 중인 수식의 인수 도움말. */
  const tip = (session: Session | null, hidden: boolean, editorShown: boolean) => {
    if (!tipOn || hidden || !session || session.tab.kind !== "sheet") return null;
    const at = callAt(session.text, session.caret);
    if (!at) return null;
    const editor = () => (session.origin === "cell" && editorShown ? deps.cellInput : deps.barInput).current;
    return (
      <FunctionTip
        call={at.call}
        arg={at.arg}
        anchor={editor}
        onPick={(start, end) => {
          const s = deps.sessionRef.current;
          if (!s) return;
          deps.setSession({ ...s, mode: "edit", caret: start, point: null });
          requestAnimationFrame(() => {
            const el = editor();
            el?.focus();
            el?.setSelectionRange(start, end);
          });
        }}
      />
    );
  };

  const dialogs =
    open?.kind === "insert" ? (
      <InsertFunction locale={deps.locale} onDone={inserted} />
    ) : open?.kind === "args" && open.session.tab.kind === "sheet" ? (
      <FunctionArgs
        key={open.id}
        ref={args}
        target={open.target}
        locale={deps.locale}
        preview={(expression) =>
          api.previewFormula((open.session.tab as { index: number }).index, open.session.pos.r, open.session.pos.c, expression)
        }
        onDone={close}
      />
    ) : null;

  const toggleTip = () => {
    saveFunctionTip(!tipOn);
    setTipOn(!tipOn);
  };

  return { openArgs, openInsert, argsForTypedName, pickDown, pickDrag, pickUp, picking: () => openRef.current !== null, tip, dialogs, tipOn, toggleTip };
}
