import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { InspectCategory } from "../api";
import { CategorySection } from "./DocumentInspector";

const connections: InspectCategory = {
  id: "connections",
  count: 3,
  xlsx_count: 1,
  items: [{ kind: "database", place: "db", detail: "host=h", xlsx: false }],
  undoable: false,
  warnings: [{ code: "formulas_to_values", count: 2 }],
};

const shown = (asking: boolean) =>
  renderToStaticMarkup(<CategorySection category={connections} busy={false} asking={asking} onAsk={() => {}} onRemove={() => {}} />);

describe("CategorySection", () => {
  it("shows counts per format and what removing does, and asks before removing", () => {
    const html = shown(false);
    expect(html).toContain(".cellx: 3 · .xlsx: 1");
    expect(html).toContain("실행 취소할 수 없습니다");
    expect(html).toContain("수식 2개");
    expect(html).toContain("그 밖에 2개");
    expect(html).not.toContain('role="group"');
    expect(shown(true)).toContain('role="group"');
  });
});
