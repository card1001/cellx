// Layout faults that can be read from the page: run inside it by App.shot.
export function audit() {
  const out = [];
  const W = window.innerWidth;
  const H = window.innerHeight;
  const name = (e) => {
    const cls = typeof e.className === "string" && e.className ? `.${e.className.trim().split(/\s+/).join(".")}` : "";
    return `<${e.tagName.toLowerCase()}${cls}> "${(e.innerText || e.getAttribute("aria-label") || e.title || e.value || "").toString().replace(/\s+/g, " ").trim().slice(0, 40)}"`;
  };
  const shown = (e) => {
    const s = getComputedStyle(e);
    return s.visibility !== "hidden" && s.display !== "none" && Number(s.opacity) > 0;
  };
  const scrolls = (v) => v === "auto" || v === "scroll";

  // Panels and dialogs that leave the window.
  for (const e of document.querySelectorAll(".modal, .float-panel, .dropdown-panel, .quick-panel, .cmdsearch-list, .context-menu, .comment-box, .ac-list")) {
    if (!shown(e) || !e.getClientRects().length) continue;
    const r = e.getBoundingClientRect();
    if (r.left < -1 || r.top < -1 || r.right > W + 1 || r.bottom > H + 1)
      out.push(`창 밖으로 나감 ${name(e)} (${Math.round(r.left)},${Math.round(r.top)})-(${Math.round(r.right)},${Math.round(r.bottom)}) 창 ${W}x${H}`);
  }

  const controls = "button, input, select, textarea, label, legend, th, summary, .rgroup-label, .modal-title span, .hint, .muted";
  for (const e of document.querySelectorAll(controls)) {
    if (!shown(e) || !e.getClientRects().length || e.closest(".cell-editor-host, svg")) continue;
    const r = e.getBoundingClientRect();
    const style = getComputedStyle(e);
    if (/^(BUTTON|SELECT|TEXTAREA)$/.test(e.tagName) && (r.width < 4 || r.height < 4)) out.push(`크기가 없음 ${name(e)} ${Math.round(r.width)}x${Math.round(r.height)}`);
    if (!/^(INPUT|SELECT|TEXTAREA)$/.test(e.tagName) && (e.innerText ?? "").trim()) {
      // Text that its own box or a box around it cuts, with nothing to scroll it by.
      const wide = e.scrollWidth - e.clientWidth > 2 && e.clientWidth > 0 && !scrolls(style.overflowX) && style.overflowX !== "visible" && style.textOverflow !== "ellipsis";
      const high = e.scrollHeight - e.clientHeight > 3 && e.clientHeight > 0 && !scrolls(style.overflowY) && style.overflowY !== "visible";
      if (wide || high) out.push(`글자가 잘림 ${name(e)} 내용 ${e.scrollWidth}x${e.scrollHeight} 상자 ${e.clientWidth}x${e.clientHeight}`);
      if (e.tagName === "BUTTON" && style.overflowX === "visible" && e.scrollWidth - e.clientWidth > 3) out.push(`글자가 단추 밖으로 나감 ${name(e)} 내용 ${e.scrollWidth} 단추 ${e.clientWidth}`);
    }
    // Inside a dialog: beyond its edge.
    const box = e.closest(".modal, .float-panel, .quick-panel, .comment-box");
    if (box) {
      const b = box.getBoundingClientRect();
      if ((r.right > b.right + 2 || r.left < b.left - 2) && !(function clipped(p) {
        for (; p && p !== box; p = p.parentElement) if (scrolls(getComputedStyle(p).overflowX)) return true;
        return scrolls(getComputedStyle(box).overflowX);
      })(e.parentElement)) out.push(`대화 상자 옆으로 나감 ${name(e)}`);
    }
  }

  // Controls next to each other in one box that lie over each other.
  for (const parent of new Set([...document.querySelectorAll("button, input, select")].map((e) => e.parentElement))) {
    const kids = [...parent.children].filter((e) => /^(BUTTON|INPUT|SELECT|LABEL)$/.test(e.tagName) && shown(e) && e.getClientRects().length && getComputedStyle(e).position === "static");
    for (let i = 1; i < kids.length; i++) {
      const a = kids[i - 1].getBoundingClientRect();
      const b = kids[i].getBoundingClientRect();
      const x = Math.min(a.right, b.right) - Math.max(a.left, b.left);
      const y = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
      if (x > 3 && y > 3) out.push(`겹침 ${name(kids[i - 1])} / ${name(kids[i])}`);
    }
  }

  // Korean left on a screen in another language (the workbook's own text is on the canvas).
  if (document.documentElement.lang && document.documentElement.lang !== "ko-KR") {
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      const e = n.parentElement;
      // The built-in custom lists (일, 월, 화, …) are data.
      if (/^(★ )?[^,]+(, [^,]+){3,}/.test(n.data) && e?.tagName === "OPTION") continue;
      if (/[가-힣]/.test(n.data) && e && e.getClientRects().length && shown(e) && !e.closest(".language-picker, .grid-host, .tabs, .doc-title")) out.push(`번역 안 됨 ${name(e)}`);
    }
    for (const e of document.querySelectorAll("[title], [aria-label], [placeholder]"))
      for (const a of ["title", "aria-label", "placeholder"])
        if (/[가-힣]/.test(e.getAttribute(a) ?? "") && e.getClientRects().length && !e.closest(".grid-host, .tabs")) out.push(`번역 안 됨 ${a}="${e.getAttribute(a).slice(0, 60)}"`);
  }
  return [...new Set(out)].slice(0, 40);
}
