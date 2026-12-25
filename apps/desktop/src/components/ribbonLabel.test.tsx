import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { withLocale } from "../i18n";
import { ribbonView, RIBBON_TABS, type RibbonActions } from "./Ribbon";
import { bigLabel, emWidth, labelLines } from "./ribbonLabel";

describe("big ribbon button names", () => {
  it("break between words, as evenly as they can", () => {
    expect(labelLines("저장")).toEqual(["저장"]);
    expect(labelLines("다른 이름으로 저장")).toEqual(["다른 이름으로", "저장"]);
    expect(labelLines("페이지 나누기 미리 보기")).toEqual(["페이지 나누기", "미리 보기"]);
    expect(labelLines("머리글/바닥글")).toEqual(["머리글/", "바닥글"]);
    expect(labelLines("Power Query 가져오기")).toEqual(["Power Query", "가져오기"]);
    expect(labelLines("Quick Analysis button")).toEqual(["Quick Analysis", "button"]);
  });
  it("break Japanese between phrases and Chinese anywhere", () => {
    expect(labelLines("名前を付けて保存")).toEqual(["名前を", "付けて保存"]);
    expect(labelLines("条件付き書式")).toEqual(["条件付き", "書式"]);
    expect(labelLines("What-If 分析")).toEqual(["What-If", "分析"]);
    // One word of katakana is not broken.
    expect(labelLines("ウォーターフォール")).toEqual(["ウォーターフォール"]);
    expect(labelLines("数据有效性验证")).toHaveLength(2);
    expect(labelLines("数据有效性验证").join("")).toBe("数据有效性验证");
  });
  it("keep icons and other elements", () => {
    expect(renderToStaticMarkup(<>{bigLabel([<span key="i" className="ic">A</span>, "이름 관리자"])}</>)).toBe(
      '<span class="ic">A</span><span class="big-label">이름<br/>관리자</span>',
    );
  });
  it("never need more than two lines or a very wide button in any language", () => {
    const actions = new Proxy({}, { get: () => () => {} }) as RibbonActions;
    const props = { actions, functions: [], style: null, table: null, pageSetup: null } as unknown as Parameters<typeof ribbonView>[0];
    for (const locale of ["ko-KR", "en-US", "ja-JP", "zh-CN", "zh-TW"] as const) {
      const html = withLocale(locale, () => RIBBON_TABS.filter((t) => t !== "표 디자인").map((t) => renderToStaticMarkup(ribbonView(props, t))).join(""));
      const names = [...html.matchAll(/class="big-label">(.*?)<\/span>/g)].map((m) => m[1].split("<br/>"));
      expect(names.length).toBeGreaterThan(50);
      for (const lines of names) expect(Math.max(...lines.map(emWidth)), lines.join("|")).toBeLessThan(10);
    }
  });
});
