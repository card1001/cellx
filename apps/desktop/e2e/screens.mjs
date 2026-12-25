// 리본 탭, 펼침 목록, 대화 상자를 모두 열어 배치와 번역을 검사한다. 어긋난 곳은 FINDING으로 남는다.
import { test } from "node:test";
import { withApp } from "./driver.mjs";

/** 대화 상자나 창을 여는 큰 단추. 파일 선택 창을 여는 것은 넣지 않는다. */
const COMMANDS = ["최근 파일", "문서 검사", "암호 설정", "사용자 지정 목록", "반복 계산", "피벗 테이블", "표", "이름 관리자", "이름 정의", "수식 계산", "수식 관계도", "Power Query 가져오기", "관계", "자동 보고서", "측정값", "정렬", "텍스트 나누기", "중복된 항목 제거", "데이터 유효성 검사", "통합", "해 찾기", "예측 시트", "데이터 분석", "시트 보호", "통합 문서 보호", "맞춤법 검사", "통합 문서 비교", "수식 감사", "사용자 지정 보기", "조사식 창"];
const DIALOGS = ["Ctrl+1", "Ctrl+h", "Ctrl+g", "Ctrl+p", "Ctrl+k"];

/** 명령의 자리 [이름, 탭, 단추 순서]. 자리는 언어가 달라도 같으므로 한국어 화면에서 찾는다. */
async function findCommands(app, tabs) {
  const places = [];
  for (let i = 0; i < tabs; i++) {
    await app.js((n) => document.querySelectorAll(".rtabs .rtab")[n].click(), i);
    const names = await app.js(() => [...document.querySelectorAll(".ribbon .rbody button.big")].map((e) => e.innerText.replace(/[^\p{L}\p{N} ]/gu, "").replace(/\s+/g, " ").trim()));
    names.forEach((name, k) => COMMANDS.includes(name) && !places.some((p) => p[0] === name) && places.push([name, i, k]));
  }
  for (const name of COMMANDS) if (!places.some((p) => p[0] === name)) app.findings.push(`리본에서 찾지 못함: ${name}`);
  return places;
}

export const sweep = (locale) =>
  test(`리본과 대화 상자 (${locale})`, () =>
    withApp(`screens-${locale}`, {}, async (app) => {
      await app.seed([["Item", "Amount"], ["Pen", 10], ["Ink", 20], ["Pad", 30]]);
      const tabs = await app.js(() => document.querySelectorAll(".rtabs .rtab").length);
      const places = await findCommands(app, tabs);
      await app.choose(".language-picker select", locale);
      for (let i = 0; i < tabs; i++) {
        await app.js((n) => document.querySelectorAll(".rtabs .rtab")[n].click(), i);
        await app.shot(`tab${i}`);
        // 펼침 목록을 하나씩.
        const lists = await app.js(() => document.querySelectorAll(".ribbon .rbody .dropdown > button.dd").length);
        for (let k = 0; k < lists; k++) {
          const opened = await app.js((n) => {
            const b = document.querySelectorAll(".ribbon .rbody .dropdown > button.dd")[n];
            if (b.disabled) return false;
            b.scrollIntoView({ inline: "nearest", block: "nearest" });
            b.click();
            return true;
          }, k);
          if (!opened) continue;
          await app.shot(`tab${i}-list${k}`);
          await app.js((n) => document.querySelectorAll(".ribbon .rbody .dropdown > button.dd")[n].click(), k);
        }
      }
      await app.go("A1:B4");
      for (const combo of DIALOGS) {
        await app.key(combo);
        await app.shot(`dialog-${combo.replace("+", "-")}`);
        await app.key("Escape");
        await app.gone(".modal").catch(() => app.js(() => document.querySelector(".modal .x")?.click()));
      }
      for (const [label, i, k] of places) {
        await app.js((n) => document.querySelectorAll(".rtabs .rtab")[n].click(), i);
        await app.js((n) => document.querySelectorAll(".ribbon .rbody button.big")[n]?.click(), k);
        await app.shot(`cmd-${label.replaceAll(" ", "_")}`);
        await app.js(() => document.querySelector(".modal .x, .float-panel .x, .float-panel button[aria-label]")?.click());
        await app.key("Escape");
      }
    }));
