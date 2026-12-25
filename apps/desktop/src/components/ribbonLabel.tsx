// The names on big ribbon buttons: one or two lines, broken where the language breaks. The
// button is as wide as the longer line, so no name is cut and all buttons have one height.
import { Children, cloneElement, isValidElement, type ReactElement, type ReactNode } from "react";

const HAN = /\p{Script=Han}/u;
const HIRAGANA = /\p{Script=Hiragana}/u;
const KATAKANA = /[\p{Script=Katakana}ー]/u;
const KANA = /[\p{Script=Hiragana}\p{Script=Katakana}ー]/u;
const HANGUL = /\p{Script=Hangul}/u;

/** About how wide the text is, in font sizes. */
export function emWidth(text: string): number {
  let w = 0;
  for (const c of text) w += c === " " ? 0.3 : HAN.test(c) || KANA.test(c) || HANGUL.test(c) ? 1 : /[A-Z0-9]/.test(c) ? 0.65 : 0.52;
  return w;
}

/** Whether a line may end between two characters that have no space between them. */
function breaks(a: string, b: string, japanese: boolean): boolean {
  if (b === "(" || b === "(") return true;
  if (/[/·]/.test(a)) return true;
  if (/[)\]、。・/ー]/.test(b) || /[(\[]/.test(a)) return false;
  if (japanese) {
    // Between phrases: after hiragana (particles, endings), and where kanji meet katakana.
    if (HIRAGANA.test(a)) return !HIRAGANA.test(b);
    return (HAN.test(a) && KATAKANA.test(b)) || (KATAKANA.test(a) && HAN.test(b));
  }
  return HAN.test(a) || HAN.test(b);
}

/** Longest name that stays on one line. */
const ONE_LINE = 4.6;

/** The one or two lines of a button's name, as even as the language allows. */
export function labelLines(text: string): string[] {
  const label = text.trim();
  if (emWidth(label) <= ONE_LINE) return [label];
  const japanese = KANA.test(label);
  const chars = [...label];
  let best: string[] = [label];
  let width = emWidth(label);
  for (let i = 1; i < chars.length; i++) {
    const space = chars[i] === " ";
    if (!space && (chars[i - 1] === " " || !breaks(chars[i - 1], chars[i], japanese))) continue;
    const lines = [chars.slice(0, i).join(""), chars.slice(space ? i + 1 : i).join("")];
    const w = Math.max(...lines.map(emWidth));
    // Of two breaks as good, the later one: a full first line reads better.
    if (w < width || (w === width && best.length === 2)) {
      best = lines;
      width = w;
    }
  }
  return best;
}

/** A big button's content with its name in lines; icons and other elements stay. */
export function bigLabel(node: ReactNode): ReactNode {
  return Children.map(node, (child) => {
    if (typeof child === "string" && child.trim()) {
      const lines = labelLines(child);
      return <span className="big-label">{lines.length === 1 ? lines[0] : <>{lines[0]}<br />{lines[1]}</>}</span>;
    }
    if (isValidElement<{ className?: string; children?: ReactNode }>(child) && child.props.className === "dd-big")
      return cloneElement(child as ReactElement<{ children?: ReactNode }>, undefined, bigLabel(child.props.children));
    return child;
  });
}
