// 확인란, 셀 스타일, 댓글, 맞춤법, 해 찾기, 데이터 분석.
import { test } from "node:test";
import { assert, withApp } from "./driver.mjs";

test("확인란을 클릭과 스페이스로 바꾼다", () =>
  withApp("checkbox", {}, async (app) => {
    await app.seed([["Task", "Done"], ["Write", ""], ["Test", ""], ["Done", "=COUNTIF(B2:B3,TRUE)"]]);
    await app.go("B2:B3");
    await app.ribbon("삽입", "확인란");
    await app.until("확인란이 됨", async () => (await app.detail("B2")).input === "FALSE");
    await app.shot("inserted");
    const at = await app.cell("B2");
    await app.go("A1");
    await app.clickAt(at.x, at.y);
    await app.shows("B4", "1");
    await app.go("B3");
    await app.key("Space");
    await app.shows("B4", "2");
    await app.go("A1");
    await app.shot("checked");
    await app.go("B2:B3");
    await app.key("Space");
    await app.shows("B4", "0");
    await app.key("Ctrl+z");
    await app.shows("B4", "2");
  }));

test("셀 스타일을 고르면 서식이 바뀐다", () =>
  withApp("cell-styles", {}, async (app) => {
    await app.seed([["Title", "", ""], ["Good", 1234.5, ""], ["Bad", -5, ""], ["Total", "=SUM(B2:B3)", ""]]);
    for (const [cell, style, check] of [
      ["A1", "제목 1", (s) => s?.bold],
      ["A2", "좋음", (s) => /C6EFCE/i.test(s?.fill ?? "")],
      ["A3", "나쁨", (s) => /FFC7CE/i.test(s?.fill ?? "")],
      ["B4", "요약", (s) => s?.bold && s.border_top],
    ]) {
      await app.go(cell);
      await app.click(".rtabs .rtab", "홈");
      await app.click(".ribbon .rbody button", "셀 스타일");
      await app.see(".cell-styles .cell-style", style);
      if (cell === "A1") await app.shot("gallery");
      await app.click(".cell-styles .cell-style", style);
      let last;
      await app.until(`${cell} = ${style}`, async () => check((last = (await app.cells())[cell]?.style))).catch((e) => {
        throw new Error(`${e.message} ${JSON.stringify(last)}`);
      });
    }
    await app.go("D6");
    await app.shot("applied");
  }));

test("댓글을 달고 답글을 쓰고 해결한다", () =>
  withApp("comments", {}, async (app) => {
    await app.seed([["Price", 100]]);
    await app.go("B1");
    await app.key("Ctrl+Shift+F2");
    await app.see(".comment-box");
    await app.shot("name");
    if (await app.find(".comment-box input")) {
      await app.fill(".comment-box input", "Kim");
      await app.click(".comment-box button", "확인");
    }
    await app.fill(".comment-box .comment-writer textarea", "Is this right?");
    await app.shot("writing");
    await app.key("Ctrl+Enter");
    await app.see(".comment-box .comment-text", "Is this right?");
    await app.fill(".comment-box .comment-writer textarea", "Yes, checked.");
    await app.key("Ctrl+Enter");
    await app.see(".comment-box .comment-text", "Yes, checked.");
    await app.shot("thread");
    const [thread] = await app.invoke("comment_threads", { sheet: 0 });
    assert.deepEqual(thread.entries.map((e) => [e.author, e.text]), [["Kim", "Is this right?"], ["Kim", "Yes, checked."]]);
    await app.ribbon("검토", "댓글 패널");
    await app.see(".comments-panel");
    await app.shot("panel");
  }));

test("맞춤법 검사(F7)로 틀린 단어를 바꾼다", () =>
  withApp("spelling", {}, async (app) => {
    await app.seed([["The quick brown fox"], ["A recieve note"], ["All good"]]);
    await app.go("A1");
    await app.key("F7");
    await app.see(".modal strong", "recieve");
    await app.shot("found");
    assert.equal(await app.js(() => document.querySelector(".modal input").value), "receive", "첫 추천 단어");
    await app.click(".modal button", "변경");
    await app.shows("A2", "A receive note");
    await app.see(".modal", "맞춤법 검사가 끝났습니다.");
    await app.shot("finished");
  }));

test("해 찾기가 제한 조건 안에서 최대값을 찾는다", () =>
  withApp("solver", {}, async (app) => {
    // 3x + 2y 최대, x + y <= 4, x + 3y <= 6, x <= 3 → x=3, y=1, 11.
    await app.seed([["x", 0], ["y", 0], ["Profit", "=3*B1+2*B2"], ["c1", "=B1+B2"], ["c2", "=B1+3*B2"]]);
    await app.go("B3");
    await app.ribbon("데이터", "해 찾기");
    await app.see(".solver-dialog");
    await app.shot("empty");
    await app.fill('.solver-dialog input[placeholder="$D$2"]', "B3");
    await app.fill('.solver-dialog input[placeholder="$B$2:$B$5,$D$2"]', "B1:B2");
    for (const [i, [left, right]] of [["B4", "4"], ["B5", "6"], ["B1", "3"]].entries()) {
      await app.click(".solver-dialog button", "제한 조건 추가");
      const row = `.solver-constraint:nth-child(${i + 1})`;
      await app.fill(`${row} input[placeholder="$E$2:$E$4"]`, left);
      await app.fill(`${row} input[placeholder="$G$2:$G$4"]`, right);
    }
    await app.choose(".solver-dialog select:not(.solver-constraint select)", "lp").catch(async () => {
      await app.js(() => {
        const e = [...document.querySelectorAll(".solver-dialog select")].find((s) => [...s.options].some((o) => o.value === "lp"));
        Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(e, "lp");
        e.dispatchEvent(new Event("change", { bubbles: true }));
      });
    });
    await app.shot("model");
    await app.click(".solver-dialog button.primary");
    await app.see(".modal-title", "해 찾기 결과");
    await app.shot("result");
    await app.click(".modal button", "해 보존");
    await app.shows("B3", "11");
    await app.shows("B1", "3");
    await app.shows("B2", "1");
  }));

test("데이터 분석의 기술 통계가 새 시트에 나온다", () =>
  withApp("analysis", {}, async (app) => {
    await app.seed([["Score"], [70], [80], [90], [100]]);
    await app.go("A1:A5");
    await app.ribbon("데이터", "데이터 분석");
    await app.see(".modal-title", "데이터 분석");
    await app.shot("dialog");
    await app.choose(".modal select", "descriptive");
    await app.check(".modal", "요약 통계량");
    await app.shot("options");
    await app.click(".modal button.primary", "확인");
    await app.gone(".modal-title", "데이터 분석");
    const { sheets } = await app.invoke("book_info");
    assert.equal(sheets.length, 2);
    const out = await app.invoke("viewport", { sheet: 1, row0: 1, col0: 1, row1: 20, col1: 4, formulas: false });
    assert.ok(out.cells.some((c) => c.text === "85"), `평균 85가 없음: ${out.cells.map((c) => c.text)}`);
    await app.shot("result");
  }));
