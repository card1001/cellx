// 시작, 입력, 열기·저장, 명령 검색, 빠른 분석, 종료.
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { assert, existsSync, withApp } from "./driver.mjs";

test("앱이 뜨고 값과 수식을 입력하면 계산된다", () =>
  withApp("typing", {}, async (app) => {
    await app.shot("start");
    await app.go("A1");
    await app.type("10");
    await app.key("Enter");
    await app.type("32");
    await app.key("Enter");
    await app.type("=SUM(A1:A2)*2");
    await app.shot("editing");
    await app.key("Enter");
    await app.shows("A3", "84");
    // 앞의 값을 바꾸면 다시 계산되고, 실행 취소로 돌아온다.
    await app.go("A1");
    await app.type("8");
    await app.key("Tab");
    await app.shows("A3", "80");
    await app.key("Ctrl+z");
    await app.shows("A3", "84");
    await app.go("A3");
    assert.equal(await app.js(() => document.querySelector(".fb-input-wrap textarea").value), "=SUM(A1:A2)*2");
    await app.shot("calculated");
  }));

test("서식이 많은 xlsx를 열어 저장하고 다시 열어도 셀이 같다", () =>
  withApp("formats", { fixture: "formats_openpyxl.xlsx" }, async (app) => {
    const look = () => app.invoke("viewport", { sheet: 0, row0: 1, col0: 1, row1: 60, col1: 30, formulas: false });
    await app.shot("opened");
    const before = await look();
    assert.ok(before.cells.length > 5, `셀 ${before.cells.length}개`);
    await app.go("H40");
    await app.type("saved");
    await app.key("Enter");
    await app.shows("H40", "saved");
    await app.key("Ctrl+s");
    await app.until("저장됨", async () => !(await app.invoke("book_info")).dirty);
    await app.shot("saved");
    await app.invoke("open_file", { path: app.file, password: null });
    await app.reload();
    await app.shows("H40", "saved");
    const old = new Map(before.cells.map((c) => [`${c.row},${c.col}`, JSON.stringify(c)]));
    const changed = (await look()).cells
      .filter((c) => old.has(`${c.row},${c.col}`) && old.get(`${c.row},${c.col}`) !== JSON.stringify(c))
      .map((c) => `${old.get(`${c.row},${c.col}`)} → ${JSON.stringify(c)}`);
    assert.deepEqual(changed.slice(0, 5), []);
  }));

test("명령 검색(Alt+Q)으로 명령을 실행한다", () =>
  withApp("command-search", {}, async (app) => {
    await app.go("B2");
    await app.type("5");
    await app.key("Enter", "Up", "Alt+q");
    await app.see(".cmdsearch-list");
    await app.shot("empty");
    await app.type("solver");
    await app.shot("typed");
    await app.key("Escape");
    await app.gone(".cmdsearch-list");
    // 검색 상자는 한글 이름으로 찾는다. 한글은 자판 입력 대신 값으로 넣는다.
    await app.key("Alt+q");
    await app.js(() => {
      const e = document.querySelector(".cmdsearch input");
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(e, "문서 검사");
      e.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await app.see(".cmdsearch-list button", "문서 검사");
    await app.shot("found");
    await app.key("Enter");
    await app.see(".modal-title", "문서 검사");
  }));

test("빠른 분석(Ctrl+Q)이 합계를 넣는다", () =>
  withApp("quick-analysis", {}, async (app) => {
    await app.seed([["Item", "Q1", "Q2"], ["Pen", 10, 20], ["Ink", 30, 40], ["Pad", 50, 60]]);
    await app.go("A1:C4");
    await app.see(".quick-button");
    await app.js(() => window.addEventListener("keydown", (e) => (window.__keys ??= []).push([e.key, e.code, e.ctrlKey, e.altKey, e.defaultPrevented, e.target.className]), true));
    await app.key("Ctrl+q");
    await app.see(".quick-panel").catch(async (e) => {
      throw new Error(`${e.message} ${JSON.stringify(await app.js(() => window.__keys))}`);
    });
    await app.shot("panel");
    await app.click(".quick-tabs button", "합계");
    await app.shot("totals");
    await app.click(".quick-items button", "합계");
    await app.shows("B5", "90");
    await app.shows("C5", "120");
    await app.shot("done");
  }));

test("창을 닫으면 저장할지 묻고, 닫힌 뒤 임시 폴더가 남지 않는다", () =>
  withApp("close", {}, async (app) => {
    await app.go("A1");
    await app.type("1");
    await app.key("Enter");
    await app.shows("A1", "1");
    app.closeWindow();
    await app.see(".modal", "저장 안 함");
    await app.shot("ask");
    assert.ok(app.running(), "묻는 동안 앱이 살아 있어야 한다");
    await app.keepErrors();
    await app.click(".modal button", "저장 안 함");
    await app.until("앱 종료", () => !app.running());
    const left = existsSync(join(app.temp, "cellx")) ? readdirSync(join(app.temp, "cellx")) : [];
    assert.deepEqual(left, [], "임시 폴더에 남은 것");
    assert.deepEqual(readdirSync(app.temp).filter((n) => n.startsWith("cellx")), [], "임시 폴더");
  }));
