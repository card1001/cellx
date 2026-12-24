import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { buildCommands, collectCommands, searchCommands, type Command } from "./commandSearch";
import { Btn, Group, RIBBON_TABS, ribbonView, type RibbonActions } from "./components/Ribbon";
import { withLocale } from "./i18n";

const calls: [string, ...unknown[]][] = [];
const actions = new Proxy({} as Record<string, unknown>, {
  get: (_, key: string) => (...args: unknown[]) => void calls.push([key, ...args]),
}) as unknown as RibbonActions;

const props = (over: Partial<Parameters<typeof ribbonView>[0]> = {}): Parameters<typeof ribbonView>[0] => ({
  actions,
  style: null,
  canUndo: false,
  canRedo: true,
  showGrid: true,
  sqlOpen: false,
  onDataSheet: false,
  functions: [],
  showMemos: false,
  hasMemo: false,
  hasComment: false,
  showComments: false,
  filterOn: false,
  table: { name: "표1", style: "TableStyleMedium2", totals: false, stripes: true } as never,
  protectedSheet: false,
  pageSetup: null,
  showPageBreaks: false,
  showFormulas: false,
  protectedBook: false,
  hasArrows: false,
  date1904: false,
  painting: false,
  iterate: false,
  ...over,
});
const kinds = { Group, Btn };
const view = (p = props()) => (tab: string) => ribbonView(p, tab as never);
const build = (p = props()) => buildCommands(view(p), RIBBON_TABS, kinds);
const top = (query: string, commands = build()) => searchCommands(commands, query)[0];
const names = (query: string, commands: Command[]) => searchCommands(commands, query).map((c) => c.name);

describe("명령 검색 목록", () => {
  // 리본에 새 컨트롤을 더했는데 검색이 읽지 못하면 여기서 실패한다.
  it("covers every control the ribbon draws", () => {
    vi.stubGlobal("__APP_VERSION__", "0");
    const found = collectCommands(view(), RIBBON_TABS, kinds);
    expect(found.unknown).toEqual([]);
    for (const tab of RIBBON_TABS) {
      const html = renderToStaticMarkup(<>{view()(tab)}</>);
      const drawn = [...html.matchAll(/<button(?![^>]*class="rtab)|<select|type="checkbox"/g)].length;
      expect([tab, found.controls[tab]]).toEqual([tab, drawn]);
    }
    expect(found.commands.every((c) => c.name && c.path.length && (c.run || c.reveal))).toBe(true);
  });

  it("keeps one entry for a command shown on several tabs", () => {
    const commands = build();
    expect(commands.filter((c) => c.name === "저장")).toHaveLength(1);
    expect(commands.filter((c) => c.name === "인쇄" && c.shortcut === "Ctrl+P")).toHaveLength(1);
    expect(new Set(commands.map((c) => c.id)).size).toBe(commands.length);
  });

  it("shows the place, shortcut and disabled state of the ribbon", () => {
    const commands = build();
    expect(top("굵게", commands)).toMatchObject({ path: ["홈", "글꼴"], shortcut: "Ctrl+B", disabled: false });
    expect(top("실행 취소", commands).disabled).toBe(true);
    expect(top("다시 실행", commands).disabled).toBe(false);
    expect(top("내보내기", commands).disabled).toBe(true);
    expect(top("내보내기", build(props({ onDataSheet: true }))).disabled).toBe(false);
  });

  it("runs the ribbon's own handler", () => {
    calls.length = 0;
    top("모든 테두리").run?.();
    top("눈금선 인쇄").run?.();
    expect(calls).toEqual([["border", "All"], ["printGrid", true]]);
    expect(top("채우기 색").reveal).toMatchObject({ tab: "홈", kind: "menu" });
  });
});

describe("명령 검색 일치", () => {
  it("finds by Korean initial consonants, also merged by the input method", () => {
    const commands = build();
    expect(top("ㅍㅂ", commands).name).toBe("피벗 테이블");
    expect(names("ㅄ", commands)).toEqual(names("ㅂㅅ", commands));
    expect(top("피버", commands).name).toBe("피벗 테이블");
  });

  it("finds words in any order and puts the best match first", () => {
    const commands = build();
    expect(top("삽입 행", commands).name).toContain("행 삽입");
    expect(names("붙여넣기", commands)[0]).toBe("붙여넣기");
    expect(names("없는명령", commands)).toEqual([]);
  });

  it("matches the UI language, English and Korean", () => {
    const commands = withLocale("ja-JP", () => build());
    expect(top("太字", commands).id).toBe(top("bold", commands).id);
    expect(top("굵게", commands).id).toBe(top("bold", commands).id);
    expect(top("bold", commands).name).toBe("太字");
    expect(top("pivot", commands).names).toContain("피벗 테이블");
  });

  it("shows recently used commands while the box is empty", () => {
    const commands = build();
    const recent = [top("굵게", commands).id, "gone"];
    expect(searchCommands(commands, "", recent).map((c) => c.name)).toEqual(["굵게"]);
    expect(searchCommands(commands, "  ")).toEqual([]);
  });
});
