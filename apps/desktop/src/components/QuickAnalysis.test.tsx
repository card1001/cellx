import { describe, expect, it, vi } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { QuickAnalysis, type QuickTab } from "./QuickAnalysis";

const geo = { cellRect: (r: number, c: number) => ({ x: c * 80, y: r * 20, w: 80, h: 20 }), width: 900, height: 600 };

const markup = (tabs: QuickTab[], button: boolean) =>
  renderToStaticMarkup(
    <QuickAnalysis range={{ r0: 1, c0: 1, r1: 3, c1: 2 }} geo={geo} tabs={tabs} button={button} selectionKey={1} inTable={false} shape={vi.fn()} onFormat={vi.fn()} onChart={vi.fn()} onTotal={vi.fn()} onTable={vi.fn()} onPivot={vi.fn()} onSpark={vi.fn()} onClose={vi.fn()} />,
  );

describe("QuickAnalysis", () => {
  it("shows the button past the selection's corner only when something applies", () => {
    expect(markup(["format"], true)).toContain('style="left:247px;top:87px"');
    expect(markup(["format"], false)).not.toContain("quick-button");
    expect(markup([], true)).toBe("");
  });
});
