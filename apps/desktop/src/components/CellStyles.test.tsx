import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import type { CellStyleGallery, CellStyleInfo } from "../api";
import { CellStyleList, type CellStyleActions } from "./CellStyles";

const info = (name: string, label: string | null, section: string, custom = false): CellStyleInfo => ({
  name,
  label,
  section,
  custom,
  preview: { fill: "#C6EFCE", color: "#006100", bold: false, italic: false, underline: false, size: 11, border_top: null, border_bottom: null, border_left: null },
});
const actions: CellStyleActions = { load: async () => undefined, apply() {}, create() {}, update() {}, rename() {}, remove() {} };

describe("셀 스타일", () => {
  const gallery: CellStyleGallery = {
    styles: [info("Good", "좋음", "좋음, 나쁨 및 보통"), info("내 스타일", null, "사용자 지정", true)],
    active: "Good",
  };
  const html = renderToStaticMarkup(<CellStyleList gallery={gallery} actions={actions} close={() => {}} />);

  it("lists user styles first and marks the active cell's style", () => {
    expect(html.indexOf("내 스타일")).toBeLessThan(html.indexOf("좋음"));
    expect(html.match(/aria-pressed="true"/g)).toHaveLength(1);
    expect(html).toContain("#C6EFCE");
  });

  it("offers change and delete only for user styles", () => {
    expect(html.match(/스타일 삭제/g)).toHaveLength(1);
    expect(html).toContain("선택한 셀로 새 셀 스타일...");
  });
});
