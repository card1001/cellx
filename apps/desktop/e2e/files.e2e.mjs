// 최근 파일, 암호, 문서 검사.
import { copyFileSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { assert, FIXTURES, newHome, withApp } from "./driver.mjs";

test("최근 파일은 다시 켜도 남고, 없어진 파일을 알려 준다", async () => {
  const home = newHome();
  const one = join(home, "one.xlsx");
  const two = join(home, "two.xlsx");
  copyFileSync(join(FIXTURES, "charts_xlsxwriter.xlsx"), one);
  copyFileSync(join(FIXTURES, "rich_openpyxl.xlsx"), two);
  try {
    await withApp("recent-1", { home, file: one }, async (app) => {
      await app.shot("one");
      await app.quit();
    });
    await withApp("recent-2", { home, file: two }, async (app) => {
      rmSync(two);
      await app.ribbon("파일", "최근 파일");
      await app.see(".recent-open", "one.xlsx");
      await app.until("없는 파일 표시", () => app.js(() => [...document.querySelectorAll(".recent-open")].some((e) => e.disabled && e.innerText.includes("two.xlsx"))));
      await app.shot("list");
      await app.click(".recent-open", "one.xlsx");
      await app.until("one.xlsx 열림", async () => (await app.invoke("book_info")).path?.endsWith("one.xlsx"));
      await app.shot("opened");
    });
  } finally {
    rmSync(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});

test("암호를 정해 저장하면 다시 열 때 암호를 묻는다", async () => {
  const home = newHome();
  const file = join(home, "secret.xlsx");
  copyFileSync(join(FIXTURES, "rich_openpyxl.xlsx"), file);
  try {
    await withApp("password-1", { home, file }, async (app) => {
      await app.go("A40");
      await app.type("hidden");
      await app.key("Enter");
      await app.ribbon("파일", "암호 설정");
      await app.shot("set");
      const boxes = '.modal input[type="password"]';
      await app.fill(boxes, "Test-1234");
      await app.key("Tab");
      await app.type("Test-123");
      await app.see(".modal .err-text", "확인 암호가 일치하지 않습니다.").catch(() => {});
      await app.shot("mismatch");
      await app.key("Ctrl+a");
      await app.type("Test-1234");
      await app.click(".modal button.primary", "확인");
      await app.gone(boxes);
      await app.key("Ctrl+s");
      await app.until("저장됨", async () => !(await app.invoke("book_info")).dirty);
      // 암호화된 파일은 zip이 아니라 OLE 문서다.
      assert.equal(readFileSync(file).subarray(0, 4).toString("hex"), "d0cf11e0");
    });
    await withApp("password-2", { home, file }, async (app) => {
      await app.see(".modal-title", "암호 입력");
      await app.shot("ask");
      await app.fill('.modal input[type="password"]', "wrong");
      await app.key("Enter");
      await app.see(".modal .err-text", "암호가 올바르지 않습니다. 다시 입력하세요.");
      await app.shot("wrong");
      await app.fill('.modal input[type="password"]', "Test-1234");
      await app.key("Enter");
      await app.gone(".modal-title", "암호 입력");
      await app.shows("A40", "hidden");
      await app.shot("opened");
    });
  } finally {
    rmSync(home, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
});

test("문서 검사가 댓글을 찾아 지운다", () =>
  withApp("inspector", {}, async (app) => {
    await app.go("B2");
    await app.key("Ctrl+Shift+F2");
    await app.fill(".comment-box input", "Kim");
    await app.click(".comment-box button", "확인");
    await app.fill(".comment-box .comment-writer textarea", "Remove me");
    await app.key("Ctrl+Enter");
    await app.see(".comment-box .comment-text", "Remove me");
    await app.ribbon("파일", "문서 검사");
    await app.see(".modal section h4", "메모와 댓글");
    await app.shot("found");
    await app.click('.modal section[aria-label="메모와 댓글"] h4 button', "모두 제거");
    await app.shot("confirm");
    await app.click('.modal section[aria-label="메모와 댓글"] .actions button', "제거");
    await app.gone('.modal section[aria-label="메모와 댓글"]');
    await app.shot("removed");
    assert.deepEqual(await app.invoke("comment_threads", { sheet: 0 }), []);
  }));

