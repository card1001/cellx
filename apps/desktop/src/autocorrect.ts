/** The switches of 셀 내용 자동 완성 and 자동 고침, kept on this computer.
 * The corrections themselves are made in the core. */

export interface AutoCorrectOptions {
  replace: boolean;
  list: [string, string][];
  two_caps: boolean;
  links: boolean;
}

export interface TypingOptions extends AutoCorrectOptions {
  autocomplete: boolean;
}

export const DEFAULT_LIST: [string, string][] = [
  ["(c)", "©"],
  ["(r)", "®"],
  ["(tm)", "™"],
  ["(e)", "€"],
  ["...", "…"],
  ["-->", "→"],
  ["<--", "←"],
];

const KEY = "cellx.typing";

export function loadTyping(): TypingOptions {
  const options = { autocomplete: true, replace: true, list: DEFAULT_LIST, two_caps: true, links: true };
  try {
    const saved = { ...options, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
    return Array.isArray(saved.list) ? saved : { ...saved, list: DEFAULT_LIST };
  } catch {
    return options;
  }
}

export function saveTyping(options: TypingOptions) {
  try {
    localStorage.setItem(KEY, JSON.stringify(options));
  } catch {
    /* the choice then lasts until the app closes */
  }
}

/** The list with `from` set to `to`, or without it when `to` is empty. */
export function withEntry(list: [string, string][], from: string, to: string): [string, string][] {
  const rest = list.filter(([f]) => f.toLowerCase() !== from.toLowerCase());
  return from && to ? [...rest, [from, to]] : rest;
}

/** What the core is asked to do, or null when every switch is off. */
export function corrections({ replace, list, two_caps, links }: TypingOptions): AutoCorrectOptions | null {
  return replace || two_caps || links ? { replace, list, two_caps, links } : null;
}
