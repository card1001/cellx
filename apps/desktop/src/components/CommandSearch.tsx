// 리본 탭 옆의 명령 검색 상자(Alt+Q).
import { useEffect, useRef, useState } from "react";
import { searchCommands, type Command, type Reveal } from "../commandSearch";
import { loadLocale, tr } from "../i18n";

const RECENT_KEY = "cellx.recentCommands";
const RECENT_MAX = 8;
const SHOWN_MAX = 50;

function loadRecent(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

function saveRecent(ids: string[]) {
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(ids));
  } catch {
    // 저장소를 못 쓰면 이번 실행 동안만 기억하지 않는다.
  }
}

/** 리본 탭을 연 다음 색 고르기 같은 메뉴나 목록을 열어 준다. Esc로 닫고 격자로 돌아간다. */
function reveal(target: Reveal, done: () => void) {
  requestAnimationFrame(() => {
    const selector = target.kind === "menu" ? ".ribbon .rbody .dropdown > button.dd" : ".ribbon .rbody select";
    const el = document.querySelectorAll<HTMLElement>(selector)[target.index];
    if (!el) return;
    el.scrollIntoView({ block: "nearest", inline: "nearest" });
    if (target.kind === "menu") el.click();
    requestAnimationFrame(() => {
      const holder = target.kind === "menu" ? el.parentElement! : el;
      (target.kind === "menu" ? holder.querySelector<HTMLElement>(".dropdown-panel button:not(:disabled)") : el)?.focus();
      const onKey = (e: Event) => {
        if ((e as KeyboardEvent).key !== "Escape") return;
        e.preventDefault();
        e.stopPropagation();
        holder.removeEventListener("keydown", onKey);
        if (target.kind === "menu" && holder.querySelector(".dropdown-panel")) el.click();
        done();
      };
      holder.addEventListener("keydown", onKey);
    });
  });
}

export function CommandSearch(props: { build(): Command[]; openTab(tab: string): void; focusGrid(): void }) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const [at, setAt] = useState({ x: 0, y: 0 });
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  /** 검색 상자로 오기 전에 입력을 받던 곳(격자나 수식 입력줄). */
  const back = useRef<HTMLElement | null>(null);

  // 영어 이름으로도 찾으므로, 처음 열 때 영어 사전을 읽고 다시 그린다.
  const [, setEnglish] = useState(false);
  useEffect(() => {
    if (open) loadLocale("en-US").then(() => setEnglish(true), () => {});
  }, [open]);

  const recent = open ? loadRecent() : [];
  const results = open ? searchCommands(props.build(), query, recent).slice(0, SHOWN_MAX) : [];

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // AltGr(Ctrl+Alt) 조합과 대화 상자가 열려 있을 때는 건드리지 않는다.
      if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || e.code !== "KeyQ") return;
      if (document.querySelector(".modal-back")) return;
      e.preventDefault();
      e.stopPropagation();
      input.current?.focus();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  useEffect(() => {
    list.current?.querySelector(".on")?.scrollIntoView({ block: "nearest" });
  }, [active, query]);

  const leave = () => {
    const el = back.current;
    if (el?.isConnected && el.matches("textarea, input")) el.focus({ preventScroll: true });
    else props.focusGrid();
  };

  const run = (c: Command) => {
    if (c.disabled) return;
    saveRecent([c.id, ...loadRecent().filter((id) => id !== c.id)].slice(0, RECENT_MAX));
    // 명령이 대화 상자를 열면 그쪽이 입력을 가져가야 하므로 먼저 돌려놓는다.
    leave();
    if (c.reveal) {
      props.openTab(c.reveal.tab);
      reveal(c.reveal, props.focusGrid);
    } else c.run?.();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    // 한글 조합을 끝내는 Enter·방향키는 명령에 쓰지 않는다.
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const n = results.length;
      if (n) setActive((i) => (i + (e.key === "ArrowDown" ? 1 : n - 1)) % n);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (results[active]) run(results[active]);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      leave();
    }
  };

  const heading = query.trim()
    ? results.length === 0 && tr("일치하는 명령이 없습니다")
    : results.length ? tr("최근에 사용한 명령") : tr("명령 이름이나 초성을 입력하세요");

  return (
    <div className="cmdsearch">
      <input
        ref={input}
        value={query}
        placeholder={tr("명령 검색 (Alt+Q)")}
        aria-label={tr("명령 검색")}
        role="combobox"
        aria-expanded={open}
        aria-controls="cmdsearch-list"
        aria-activedescendant={results[active] ? `cmdsearch-${active}` : undefined}
        spellCheck={false}
        onFocus={(e) => {
          back.current = e.relatedTarget as HTMLElement | null;
          const r = e.currentTarget.getBoundingClientRect();
          setAt({ x: Math.max(4, Math.min(r.left, window.innerWidth - 424)), y: r.bottom + 4 });
          setActive(0);
          setOpen(true);
        }}
        onBlur={() => {
          setOpen(false);
          setQuery("");
        }}
        onChange={(e) => {
          setQuery(e.target.value);
          setActive(0);
        }}
        onKeyDown={onKeyDown}
      />
      {open && (
        <div
          ref={list}
          id="cmdsearch-list"
          role="listbox"
          className="menu cmdsearch-list"
          style={{ left: at.x, top: at.y, maxHeight: window.innerHeight - at.y - 8 }}
          onMouseDown={(e) => e.preventDefault()}
        >
          {heading && <div className="cmdsearch-head">{heading}</div>}
          {results.map((c, i) => (
            <button
              key={c.id}
              id={`cmdsearch-${i}`}
              role="option"
              aria-selected={i === active}
              aria-disabled={c.disabled}
              className={`menu-item ${i === active ? "on" : ""} ${c.disabled ? "off" : ""}`}
              tabIndex={-1}
              onMouseMove={() => setActive(i)}
              onClick={() => run(c)}
            >
              <span className="menu-icon">{c.checked ? "✓" : c.icon}</span>
              <span className="cmdsearch-text">
                <span>{c.name}</span>
                <span className="cmdsearch-path">{c.path.join(" › ")}</span>
              </span>
              {c.shortcut && <span className="menu-shortcut">{c.shortcut}</span>}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
