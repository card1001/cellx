// 명령 검색(Alt+Q)의 명령 목록과 검색. 목록은 따로 적지 않고 리본이 그리는 요소 트리에서
// 뽑으므로, 리본에 단추나 메뉴 항목을 더하면 검색에도 그대로 나온다.
import { Fragment, isValidElement, type ComponentType, type ReactElement, type ReactNode } from "react";
import { CellStyleMenu } from "./components/CellStyles";
import { ColorPicker } from "./components/ColorPicker";
import { TableStyleSwatch } from "./components/DataDialogs";
import { Dropdown, type MenuItem } from "./components/Menu";
import { tr, withLocale } from "./i18n";

/** 리본이 쓰는 묶음·단추 컴포넌트(순환 import를 피하려고 넘겨받는다). */
export interface RibbonKinds {
  Group: ComponentType<never>;
  Btn: ComponentType<never>;
}

/** 바로 실행하지 않고 리본에서 열어 보여 주는 컨트롤(색 고르기, 글꼴 목록 등). */
export interface Reveal {
  tab: string;
  kind: "menu" | "select";
  /** 그 탭 리본 안에서 같은 종류 중 몇 번째인지. */
  index: number;
}

export interface Command {
  /** 언어를 바꿔도 같은 값(최근에 사용한 명령 저장용). */
  id: string;
  name: string;
  /** 탭 › 그룹 › 메뉴. */
  path: string[];
  icon?: ReactNode;
  shortcut?: string;
  title?: string;
  disabled: boolean;
  checked?: boolean;
  run?: () => void;
  reveal?: Reveal;
  /** 검색 대상: 현재 언어, 한국어, 영어의 이름. */
  names: string[];
  /** 설명과 위치(이름보다 낮게 친다). */
  extra: string[];
}

type Raw = Omit<Command, "id" | "names" | "extra">;

export interface Collected {
  commands: Raw[];
  /** 화면에 그려지는 단추·목록·확인란 수(테스트가 빠진 것을 찾는 데 쓴다). */
  controls: Record<string, number>;
  /** 검색이 모르는 리본 컴포넌트. 비어 있어야 한다. */
  unknown: string[];
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Props = Record<string, any>;

function textOf(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textOf).join("");
  if (!isValidElement<Props>(node) || node.props.className === "ic") return "";
  return textOf(node.props.children);
}

function iconOf(node: ReactNode): ReactNode {
  if (Array.isArray(node)) return node.map(iconOf).find(Boolean);
  if (!isValidElement<Props>(node)) return undefined;
  return node.props.className === "ic" ? node.props.children : iconOf(node.props.children);
}

const meaningful = (s: string) => /\p{L}{2}/u.test(s);
const SYMBOL_PREFIX = /^\s*(ƒx|[^\p{L}\p{N}\s.]+)\s+/u;
const SHORTCUT = /\s*[(（]((?:(?:Ctrl|Shift|Alt)\+|F\d)[^()（）]*)[)）]\s*$/;

/** 단추의 보이는 글자와 설명에서 이름·아이콘·단축키를 정한다. */
function describe(label: ReactNode, rawTitle: string | undefined) {
  const shortcut = rawTitle?.match(SHORTCUT)?.[1];
  const title = rawTitle && tr(rawTitle.replace(SHORTCUT, ""));
  const text = textOf(label).trim();
  const symbol = text.match(SYMBOL_PREFIX)?.[1];
  const visible = tr(text.replace(SYMBOL_PREFIX, ""));
  const named = meaningful(visible) || !title;
  return {
    name: named ? visible : title,
    title,
    shortcut,
    icon: iconOf(label) ?? symbol ?? (named || !text ? undefined : label),
  };
}

export function collectCommands(view: (tab: string) => ReactNode, tabs: readonly string[], kinds: RibbonKinds): Collected {
  const commands: Raw[] = [];
  const qat: Raw[] = [];
  const controls: Record<string, number> = {};
  const unknown: string[] = [];

  for (const tab of tabs) {
    let menus = 0;
    let selects = 0;
    controls[tab] = 0;
    const count = () => controls[tab]++;

    const items = (list: MenuItem[], path: string[]) => {
      let section: string | undefined;
      for (const it of list) {
        if (it.separator) section = undefined;
        if (!it.label) continue;
        const label = it.label.trim();
        let name = tr(label);
        if (label.endsWith("...")) name = tr(label.slice(0, -3)).replace(/\.\.\.$/, "");
        if (!it.onClick) {
          section = name;
          continue;
        }
        commands.push({
          name,
          path: section ? [...path, section] : path,
          icon: it.icon,
          shortcut: it.shortcut,
          checked: it.checked,
          disabled: !!it.disabled,
          run: it.onClick,
        });
      }
    };

    const walk = (node: ReactNode, path: string[], into: Raw[]) => {
      if (Array.isArray(node)) return node.forEach((n) => walk(n, path, into));
      if (!isValidElement(node)) return;
      const el = node as ReactElement<Props>;
      const p = el.props;
      const type = el.type as unknown;
      const click = (name: "onClick" = "onClick") => () =>
        p[name]?.({ detail: 1, preventDefault() {}, stopPropagation() {} });
      if (type === kinds.Group) {
        walk(p.children, [path[0], p.label], into);
      } else if (type === kinds.Btn) {
        count();
        into.push({ ...describe(p.children, p.title), path, checked: p.on || undefined, disabled: !!p.disabled, run: click() });
      } else if (type === Dropdown) {
        count();
        const d = describe(p.label, p.title);
        const reveal: Reveal = { tab, kind: "menu", index: menus++ };
        if (d.name) into.push({ ...d, path, disabled: false, reveal });
        const inner = d.name ? [...path, d.name] : path;
        if (p.items) items(p.items, inner);
        else if (p.panel) {
          // 닫힌 메뉴 안의 단추는 화면에 아직 없으므로 컨트롤 수에 넣지 않는다.
          const drawn = controls[tab];
          walk(p.panel(() => {}), inner, into);
          controls[tab] = drawn;
        }
      } else if (type === CellStyleMenu) {
        // 갤러리는 열 때 읽으므로 메뉴를 여는 명령만 둔다.
        count();
        into.push({ name: tr("셀 스타일"), path, icon: "▣", disabled: false, reveal: { tab, kind: "menu", index: menus++ } });
      } else if (type === ColorPicker || type === TableStyleSwatch) {
        // 색 고르기는 위의 메뉴 열기 명령으로 찾는다.
      } else if (typeof type === "function") {
        unknown.push(`${tab}: ${type.name}`);
      } else if (type === "button") {
        if (String(p.className ?? "").includes("rtab")) return;
        count();
        into.push({ ...describe(p.children, p.title), path, disabled: !!p.disabled, run: click() });
      } else if (type === "select") {
        count();
        into.push({ name: tr(p.title ?? ""), path, disabled: !!p.disabled, reveal: { tab, kind: "select", index: selects++ } });
      } else if (type === "label" && p.className === "rcheck") {
        const input = [p.children].flat().find((c) => isValidElement<Props>(c) && c.type === "input") as ReactElement<Props>;
        count();
        into.push({
          name: textOf(p.children).trim(),
          path,
          checked: !!input.props.checked,
          disabled: !!input.props.disabled,
          run: () => input.props.onChange({ target: { checked: !input.props.checked } }),
        });
      } else if (p.className === "qat") {
        // 다른 탭에도 있는 저장은 탭 쪽을 남기도록 빠른 실행 도구 모음은 마지막에 넣는다.
        if (tab === tabs[0]) walk(p.children, [tr("빠른 실행 도구 모음")], qat);
        else controls[tab] += [p.children].flat().length;
      } else if (type === Fragment || typeof type === "string") {
        walk(p.children, path, into);
      }
    };

    walk(view(tab), [tr(tab)], commands);
  }
  return { commands: [...commands, ...qat], controls, unknown };
}

const place = (c: Raw) => c.path[1] ?? c.path[0];

/**
 * 현재 언어의 명령 목록. 한국어·영어 이름은 같은 리본을 그 언어로 한 번 더 읽어 얻는다
 * (구조가 같으므로 순서가 같다). 여러 탭에 있는 같은 명령은 하나만 남긴다.
 */
export function buildCommands(view: (tab: string) => ReactNode, tabs: readonly string[], kinds: RibbonKinds): Command[] {
  const read = () => collectCommands(view, tabs, kinds).commands;
  const current = read();
  const ko = withLocale("ko-KR", read);
  const en = withLocale("en-US", read);
  const seen = new Set<string>();
  const out: Command[] = [];
  current.forEach((c, i) => {
    const k = ko[i];
    const keys = [`${place(k)}|${k.name}`, `${place(k)}|${k.title ?? k.name}`, ...(k.shortcut ? [`${k.name}|${k.shortcut}`] : [])];
    const duplicate = keys.some((key) => seen.has(key));
    keys.forEach((key) => seen.add(key));
    if (duplicate) return;
    out.push({
      ...c,
      id: [...k.path, k.name].join("|"),
      names: [c.name, k.name, en[i].name],
      extra: [c.title, k.title, en[i].title, ...c.path, ...k.path, ...en[i].path].filter((s): s is string => !!s),
    });
  });
  return out;
}

const CHOSEONG = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";
// 초성만 치면 입력기가 겹받침 하나로 합치기도 한다(ㅂㅅ → ㅄ).
const CLUSTERS: Record<string, string> = {
  ㄳ: "ㄱㅅ", ㄵ: "ㄴㅈ", ㄶ: "ㄴㅎ", ㄺ: "ㄹㄱ", ㄻ: "ㄹㅁ", ㄼ: "ㄹㅂ", ㄽ: "ㄹㅅ", ㄾ: "ㄹㅌ", ㄿ: "ㄹㅍ", ㅀ: "ㄹㅎ", ㅄ: "ㅂㅅ",
};

const syllable = (ch: string) => {
  const n = ch.charCodeAt(0) - 0xac00;
  return n >= 0 && n < 11172 ? n : -1;
};

/** `token`이 `text`에서 처음 나오는 위치. 초성과, 마지막 글자의 받침 전 입력도 맞춘다. */
function find(text: string, token: string): number {
  for (let at = 0; at + token.length <= text.length; at++) {
    let i = 0;
    for (; i < token.length; i++) {
      const q = token[i];
      const t = text[at + i];
      if (q === t) continue;
      const s = syllable(t);
      if (s < 0) break;
      if (CHOSEONG[Math.floor(s / 588)] === q) continue;
      const typed = syllable(q);
      if (i === token.length - 1 && typed >= 0 && typed % 28 === 0 && s - (s % 28) === typed) continue;
      break;
    }
    if (i === token.length) return at;
  }
  return -1;
}

const normalize = (s: string) => s.normalize("NFC").toLowerCase().trim();

function scoreName(name: string, token: string): number {
  const joined = name.replace(/\s+/g, "");
  if (joined === token) return 100;
  const at = find(joined, token);
  if (at === 0) return 80;
  if (name.split(/[\s/:·]+/).some((word) => find(word, token) === 0)) return 70;
  return at > 0 ? 50 : 0;
}

/** 수식 → 함수 목록의 워크시트 함수(`PIVOTBY`). */
const isFunction = (command: Command) => /^[A-Z][A-Z0-9.]+$/.test(command.name);

/** 가장 잘 맞는 것부터. 낱말은 순서와 관계없이 모두 있어야 한다. */
export function searchCommands(commands: Command[], query: string, recent: string[] = []): Command[] {
  const q = normalize(query).replace(/[ㄳㄵㄶㄺㄻㄼㄽㄾㄿㅀㅄ]/g, (c) => CLUSTERS[c]);
  if (!q) return recent.map((id) => commands.find((c) => c.id === id)).filter((c): c is Command => !!c);
  const tokens = q.split(/\s+/);
  const rank = (id: string) => {
    const i = recent.indexOf(id);
    return i < 0 ? recent.length : i;
  };
  return commands
    .map((command, order) => {
      const names = command.names.map(normalize);
      const extra = command.extra.map((s) => normalize(s).replace(/\s+/g, ""));
      let score = 0;
      for (const token of tokens) {
        const best = Math.max(...names.map((n) => scoreName(n, token)), extra.some((s) => find(s, token) >= 0) ? 10 : 0);
        if (!best) return null;
        score += best;
      }
      score /= tokens.length;
      // 띄어쓴 말 전체가 이름과 같거나 이름의 앞이면 위로.
      const whole = q.replace(/\s+/g, "");
      score += Math.max(...names.map((n) => scoreName(n, whole)));
      return { command, score, order };
    })
    .filter((x) => x !== null)
    .sort(
      (a, b) =>
        b.score - a.score ||
        rank(a.command.id) - rank(b.command.id) ||
        // "pivot"은 함수 PIVOTBY보다 피벗 테이블 명령이 먼저.
        Number(isFunction(a.command)) - Number(isFunction(b.command)) ||
        // 피벗 차트는 피벗 테이블이 있어야 만들 수 있으므로 피벗 테이블 다음.
        Number(a.command.names.includes("피벗 차트")) - Number(b.command.names.includes("피벗 차트")) ||
        a.command.name.length - b.command.name.length ||
        a.order - b.order,
    )
    .map((x) => x.command);
}
