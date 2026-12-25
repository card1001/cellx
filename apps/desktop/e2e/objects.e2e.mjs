// 피벗 테이블, 슬라이서, 시간 표시 막대, 차트, 인쇄 미리 보기.
import { test } from "node:test";
import { assert, sleep, withApp } from "./driver.mjs";

const SALES = [
  ["Region", "Item", "Date", "Amount"],
  ["East", "Pen", "2026-01-15", 10],
  ["East", "Ink", "2026-02-10", 20],
  ["West", "Pen", "2026-02-20", 30],
  ["West", "Ink", "2026-04-05", 40],
  ["West", "Pad", "2026-05-06", 50],
];

const texts = async (app, sheet, rows = 30, cols = 8) => {
  const { cells } = await app.invoke("viewport", { sheet, row0: 1, col0: 1, row1: rows, col1: cols, formulas: false });
  const grid = [];
  for (const c of cells) (grid[c.row] ??= [])[c.col] = c.text;
  return Object.values(grid).map((r) => Object.values(r).join("|"));
};

/** 새 시트에 Region › Item 행, Amount 합계 피벗을 대화 상자로 만든다. */
async function pivot(app) {
  await app.seed(SALES);
  await app.go("A1:D6");
  await app.ribbon("삽입", "피벗 테이블");
  await app.see(".pivot-fields .pivot-field", "Region");
  const put = (field, area) =>
    app.js(
      (f, a) => {
        const row = [...document.querySelectorAll(".pivot-field")].find((e) => e.querySelector("label").innerText.trim() === f);
        const e = row.querySelector("select");
        Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(e, a);
        e.dispatchEvent(new Event("change", { bubbles: true }));
      },
      field,
      area,
    );
  await put("Region", "rows");
  await put("Item", "rows");
  await put("Amount", "values");
}

test("피벗: 소계, 접기, 원본 행 보기", () =>
  withApp("pivot", {}, async (app) => {
    await pivot(app);
    await app.choose('.pivot-areas select[aria-label="Region 소계"]', "bottom").catch(async (e) => {
      app.findings.push(`소계 선택: ${e.message}`);
      throw e;
    });
    await app.shot("dialog");
    await app.click(".modal .actions button", "확인");
    await app.gone(".pivot-body");
    await app.until("피벗 결과", async () => (await texts(app, 1)).some((r) => r.includes("150")));
    await app.shot("made");
    const all = await texts(app, 1);
    assert.ok(all.some((r) => /East/.test(r) && /30/.test(r)), `East 소계 30: ${all}`);
    assert.ok(all.some((r) => /West/.test(r) && /120/.test(r)), `West 소계 120: ${all}`);
    await app.click(".pivot-toggle", "East: 축소");
    await app.see(".pivot-toggle", "East: 확장");
    await app.shot("collapsed");
    const folded = await texts(app, 1);
    assert.ok(folded.length < all.length, `접은 뒤 ${folded}`);
    await app.click(".pivot-toggle", "East: 확장");
    await app.see(".pivot-toggle", "East: 축소");
    // 총합계 셀에서 원본 5행 모두.
    const { cells } = await app.invoke("viewport", { sheet: 1, row0: 1, col0: 1, row1: 30, col1: 8, formulas: false });
    const total = cells.find((c) => c.text === "150");
    await app.contextMenu(`${String.fromCharCode(64 + total.col)}${total.row}`);
    await app.shot("menu");
    await app.menu("원본 행 보기");
    await app.until("원본 행 시트", async () => (await app.invoke("book_info")).sheets.length === 3);
    const at = (await app.invoke("book_info")).sheets.length;
    const drilled = (await Promise.all(Array.from({ length: at }, (_, i) => texts(app, i)))).filter((t) => t.length === 6);
    assert.equal(drilled.length, 2, "원본 시트와 원본 행 시트");
    await app.shot("drilled");
  }));

test("슬라이서와 시간 표시 막대가 피벗을 거른다", () =>
  withApp("slicer", {}, async (app) => {
    await pivot(app);
    await app.click(".modal .actions button", "확인");
    await app.gone(".pivot-body");
    await app.until("피벗 결과", async () => (await texts(app, 1)).some((r) => r.includes("150")));
    const { cells } = await app.invoke("viewport", { sheet: 1, row0: 1, col0: 1, row1: 30, col1: 8, formulas: false });
    const label = cells.find((c) => c.text === "Pen");
    const home = `${String.fromCharCode(64 + label.col)}${label.row}`;
    await app.go(home);
    await app.ribbon("삽입", "슬라이서");
    await app.check(".slicer-pick", "Region");
    await app.shot("choose");
    await app.click(".modal button.primary", "확인");
    await app.click(".slicer-item", "West");
    await app.until("West만", async () => (await texts(app, 1)).some((r) => r.includes("120")) && !(await texts(app, 1)).some((r) => r.includes("150")));
    await app.shot("slicer");
    await app.go(home);
    await app.ribbon("삽입", "시간 표시 막대");
    await app.check(".slicer-pick", "Date");
    await app.click(".modal button.primary", "확인");
    await app.see(".timeline-tile");
    await app.shot("timeline");
    await app.js(() => ["mousedown", "mouseup", "click"].forEach((k) => window.addEventListener(k, (e) => (window.__mouse ??= []).push([k, e.clientX, e.clientY, e.target.outerHTML?.slice(0, 120)]), true)));
    await app.see(".timeline-tile", "4월");
    await sleep(300);
    const tile = await app.until("4월 칸", () => app.find(".timeline-tile", "4월"));
    await app.clickAt(tile.x, tile.y);
    await app.until("4월만", async () => (await texts(app, 1)).some((r) => r.includes("40")) && !(await texts(app, 1)).some((r) => r.includes("120"))).catch(async (e) => {
      throw new Error(`${e.message} ${JSON.stringify([await texts(app, 1), tile, await app.js(() => window.__mouse), await app.js(() => [...document.querySelectorAll(".timeline-tile")].map((t) => `${t.title} ${t.className}`))])}`);
    });
    await app.shot("april");
  }));

test("차트를 만들고 서식 창에서 색과 제목을 바꾸고 인쇄 미리 보기에 나온다", () =>
  withApp("chart", {}, async (app) => {
    await app.seed([["Month", "Sales", "Cost"], ["Jan", 120, 80], ["Feb", 150, 90], ["Mar", 90, 70], ["Apr", 200, 110]]);
    await app.go("A1:C5");
    await app.ribbon("삽입", "세로 막대형");
    await app.see(".chart-box svg");
    await app.shot("made");
    const box = await app.find(".chart-box");
    await app.clickAt(box.x, box.y, { button: 2 });
    await app.shot("menu");
    await app.menu("차트 서식...");
    await app.see(".cfmt-panel select");
    await app.shot("format");
    await app.choose('.cfmt-panel select[aria-label="서식을 바꿀 부분"]', "series:0");
    await app.click('.cfmt-panel .cfmt-swatch[aria-label="채우기 색"]');
    await app.shot("palette");
    await app.click('.cfmt-panel .cp-swatch[title="#FF0000"]');
    await app.until("계열이 빨강", () => app.js(() => [...document.querySelectorAll(".chart-box svg [fill]")].some((e) => /^#ff0000$/i.test(e.getAttribute("fill")))));
    for (const part of ["axis:value", "axis:category", "legend", "labels", "chart", "plot"]) {
      await app.choose('.cfmt-panel select[aria-label="서식을 바꿀 부분"]', part).catch((e) => app.findings.push(e.message));
      await app.shot(part.replace(":", "-"));
    }
    await app.click(".cfmt-panel button", "닫기");
    await app.key("Ctrl+p");
    await app.see(".print-preview .print-page");
    await app.see(".print-page svg");
    await app.shot("print");
    await app.key("Escape");
  }));
