import { expect, it } from "vitest";
import { isValidElement, type ReactElement, type ReactNode } from "react";
import { ribbonView, type RibbonActions } from "./Ribbon";
import { withLocale } from "../i18n";

/** The first element of the tree with this class, components not rendered. */
function find(node: ReactNode, className: string): ReactElement<Record<string, never>> | null {
  if (Array.isArray(node)) {
    for (const n of node) {
      const hit = find(n, className);
      if (hit) return hit;
    }
    return null;
  }
  if (!isValidElement<Record<string, never>>(node)) return null;
  if ((node.props.className as string | undefined) === className) return node;
  return find(node.props.children, className);
}

it("the number format list works in every language", () => {
  const calls: unknown[][] = [];
  const actions = new Proxy({}, {
    get: (_, key: string) => (...args: unknown[]) => void calls.push([key, ...args]),
  }) as RibbonActions;
  for (const locale of ["ko-KR", "en-US", "ja-JP", "zh-CN", "zh-TW"] as const) {
    withLocale(locale, () => {
      const view = ribbonView({ actions, style: { num_fmt: "0.00%" } as never, functions: [] } as never, "홈");
      const select = find(view as ReactNode, "num-fmt")!;
      const options = (select.props.children as ReactNode[]).flat() as ReactElement<{ value: string; children: string }>[];
      const percent = options.find((o) => o.key === "0.00%")!;
      // The current format is one of the choices, and choosing one applies it.
      expect(select.props.value).toBe(percent.props.value);
      calls.length = 0;
      (select.props.onChange as unknown as (e: unknown) => void)({ target: { value: percent.props.value } });
      expect(calls).toEqual([["style", "num_fmt", "0.00%"]]);
    });
  }
});
