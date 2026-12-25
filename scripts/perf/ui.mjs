// 화면(빌드한 dist)의 크기·여는 시간·스크롤 중 한 프레임 비용을 헤드리스 Chrome으로 잰다.
//   node scripts/perf/ui.mjs <dist 폴더>
// Rust 코어 대신 고정된 답을 주는 가짜 invoke를 넣으므로 화면 코드의 시간만 나온다.
// "이름<TAB>값" 줄을 낸다: ms, 크기는 KB. Node 22와 Chrome만 있으면 된다.
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { gzipSync } from "node:zlib";

const dist = process.argv[2];
const put = (name, value) => console.log(`화면: ${name}\t${value.toFixed(3)}`);

for (const [label, ext] of [["JS", ".js"], ["CSS", ".css"]]) {
  const files = readdirSync(join(dist, "assets")).filter((f) => extname(f) === ext).map((f) => readFileSync(join(dist, "assets", f)));
  put(`${label} 전체 크기 KB`, files.reduce((n, f) => n + f.length, 0) / 1024);
  if (ext === ".js") put("JS 전체 크기 (gzip) KB", files.reduce((n, f) => n + gzipSync(f).length, 0) / 1024);
}

const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png" };
let sent = 0;
const server = createServer((req, res) => {
  const path = new URL(req.url, "http://x").pathname;
  try {
    const body = readFileSync(join(dist, path === "/" ? "index.html" : path));
    if (extname(path) === ".js") sent += body.length;
    res.writeHead(200, { "content-type": types[extname(path)] ?? types[path === "/" ? ".html" : ""] ?? "application/octet-stream", "cache-control": "no-store" });
    res.end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}/`;

/** Runs in the page: answers the app's calls as the core would for a sheet of
 * 100,000 rows, plain or formatted. */
function mock(formatted) {
  const rows = 100_000;
  const info = {
    needs_project: false, project_only: [], sheets: ["Sheet1"], tables: [], path: null, dirty: false, can_undo: false, can_redo: false,
    font: ["맑은 고딕", 11], protected: [false], tabs: [{ name: "Sheet1", color: null, hidden: false }], book_protected: false, book_password: false,
    date1904: false, iterate: false, iterate_count: 100, iterate_delta: 0.001, power_queries: 0,
  };
  const layout = {
    default_row_height: 20, default_col_width: 72, rows: [], hidden_rows: [], cols: [], hidden_cols: [], merges: [], frozen_rows: 0, frozen_cols: 0,
    show_grid_lines: true, last_row: rows, last_col: 40,
  };
  const colors = ["#fde68a", "#bbf7d0", "#bfdbfe", "#fecaca", "#e9d5ff"];
  const cell = (row, col) => {
    const kind = col % 4;
    const n = (row * 7919 + col * 104729) % 1_000_000;
    const text = kind === 0 ? `고객 ${n % 5000}` : kind === 1 ? n.toLocaleString("en") : kind === 2 ? String(n / 100) : "2026-01-15";
    const out = { row, col, text, numeric: kind !== 0, error: false, bridge: false, link: false };
    if (kind === 2) out.general = n / 100;
    if (formatted) {
      const side = { style: row % 3 ? "thin" : "medium", color: "#4b5563" };
      out.style = {
        bold: row % 2 === 0, italic: col % 5 === 0, underline: n % 7 === 0, strike: false, wrap: kind === 0 && row % 4 === 0,
        fill: colors[(row + col) % 5], color: n % 2 ? "#1d4ed8" : "#b91c1c", size: 9 + (col % 4), align: ["left", "center", "right"][(row + col) % 3],
        border_top: side, border_right: side, border_bottom: side, border_left: side,
      };
    }
    return out;
  };
  const style = { bold: false, italic: false, underline: false, strike: false, font: "맑은 고딕", size: 11, align: "general", valign: "bottom", wrap: false, num_fmt: "general", merged: false };
  const answers = {
    book_info: () => info,
    layout: () => layout,
    function_names: () => ["SUM", "IF", "SUMIFS"],
    cell_detail: () => ({ input: "", text: "", bridge_error: null, style, run_font: {} }),
    selection_stats: () => ({ sum: 0, average: null, count: 0, numbers: 0 }),
    selection_stats_of: () => ({ sum: 0, average: null, count: 0, numbers: 0 }),
    viewport: ({ row0, col0, row1, col1 }) => {
      const cells = [];
      for (let r = row0; r <= Math.min(row1, rows); r++) for (let c = col0; c <= Math.min(col1, 40); c++) cells.push(cell(r, c));
      return { cells };
    },
    outline: () => ({ rows: [], cols: [], row_max: 0, col_max: 0, row_groups: [], col_groups: [] }),
    protection: () => ({ sheet: 0, protected: false, options: {} }),
    page_setup: () => ({ sheet: 0, margins: {}, row_breaks: [], col_breaks: [], print_areas: [] }),
    auto_filter: () => null,
    take_locked_file: () => null,
    data_job_status: () => null,
  };
  window.__calls = {};
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => 1,
    unregisterCallback: () => {},
    convertFileSrc: (p) => p,
    metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
    invoke: async (cmd, args) => {
      window.__calls[cmd] = (window.__calls[cmd] ?? 0) + 1;
      const f = answers[cmd];
      // The core's answers arrive as JSON.
      return f ? JSON.parse(JSON.stringify(f(args ?? {}))) : cmd.startsWith("plugin:") ? null : [];
    },
  };
}

const profile = mkdtempSync(join(tmpdir(), "cellx-ui-"));
const chrome = spawn(process.env.CHROME ?? "google-chrome", [
  "--headless=new", "--no-sandbox", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--window-size=1920,1080", "--no-first-run",
  "--disable-extensions", "--disable-background-networking", "--disable-component-update", "--disable-frame-rate-limit", "--disable-gpu-vsync", "about:blank",
], { stdio: ["ignore", "ignore", "pipe"] });
const endpoint = await new Promise((done, failed) => {
  let log = "";
  chrome.stderr.on("data", (d) => {
    log += d;
    const m = /ws:\/\/\S+/.exec(log);
    if (m) done(m[0]);
  });
  chrome.on("exit", () => failed(new Error(`Chrome이 끝났습니다: ${log}`)));
});
const ws = new WebSocket(endpoint);
await new Promise((r) => ws.addEventListener("open", r));
let next = 0;
const waiting = new Map();
const problems = [];
ws.addEventListener("message", (e) => {
  const m = JSON.parse(e.data);
  if (m.method === "Runtime.exceptionThrown") problems.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
  const w = waiting.get(m.id);
  if (!w) return;
  waiting.delete(m.id);
  if (m.error) w.failed(new Error(m.error.message));
  else w.done(m.result);
});
const send = (method, params = {}, sessionId) =>
  new Promise((done, failed) => {
    waiting.set(++next, { done, failed });
    ws.send(JSON.stringify({ id: next, method, params, sessionId }));
  });

/** Opens the app in a new tab. */
async function open(formatted) {
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const call = (method, params) => send(method, params, sessionId);
  const evaluate = async (expression) => {
    const r = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
    return r.result.value;
  };
  await call("Runtime.enable");
  await call("Page.enable");
  await call("Performance.enable");
  await call("Page.addScriptToEvaluateOnNewDocument", { source: `localStorage.setItem("cellx.locale", "ko-KR"); (${mock})(${formatted});` });
  sent = 0;
  await call("Page.navigate", { url });
  // Shown: the grid has asked for its cells and drawn a frame after that.
  const shown = await evaluate(`new Promise((done, failed) => {
    const t = performance.now();
    const look = () => {
      if (document.querySelector("canvas") && window.__calls?.viewport) requestAnimationFrame(() => requestAnimationFrame(() => done(performance.now())));
      else if (performance.now() - t > 20000) failed(new Error("화면이 뜨지 않음: " + document.body.innerText.slice(0, 300)));
      else setTimeout(look, 1);
    };
    look();
  })`);
  const metrics = async () => Object.fromEntries((await call("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
  return { evaluate, metrics, shown, call, close: () => send("Target.closeTarget", { targetId }) };
}

const median = (v) => [...v].sort((a, b) => a - b)[Math.floor(v.length / 2)];
try {
  const shown = [];
  const script = [];
  const heap = [];
  for (let i = 0; i < 7; i++) {
    const page = await open(false);
    shown.push(page.shown);
    const m = await page.metrics();
    script.push(m.ScriptDuration * 1000);
    heap.push(m.JSHeapUsedSize / 1024 / 1024);
    if (i === 6) put("처음 받는 JS KB", sent / 1024);
    await page.close();
  }
  put("여는 시간 (첫 표시까지)", median(shown));
  put("여는 동안 스크립트", median(script));
  put("연 뒤 JS 힙 MB", median(heap));

  for (const [formatted, label] of [[false, "일반 셀"], [true, "서식 셀"]]) {
    const page = await open(formatted);
    await new Promise((r) => setTimeout(r, 300));
    const scroll = (frames, step) => page.evaluate(`(async () => {
      const el = [...document.querySelectorAll("div")].find((d) => d.querySelector(":scope > div") && d.scrollHeight > 100000 && getComputedStyle(d).overflowY !== "visible");
      if (!el) throw new Error("격자를 찾지 못함");
      const times = [];
      let last = performance.now();
      for (let i = 0; i < ${frames}; i++) {
        el.scrollTop += ${step};
        await new Promise((r) => requestAnimationFrame(r));
        const now = performance.now();
        times.push(now - last);
        last = now;
      }
      times.sort((a, b) => a - b);
      return { mid: times[times.length >> 1], p95: times[Math.floor(times.length * 0.95)], top: el.scrollTop, cells: Object.entries(window.__calls).length };
    })()`);
    await scroll(60, 60);
    const before = await page.metrics();
    const s = await scroll(300, 60);
    const after = await page.metrics();
    if (s.top < 15000) throw new Error(`스크롤되지 않음: ${s.top}`);
    put(`스크롤 한 프레임, ${label}`, s.mid);
    put(`스크롤 한 프레임 P95, ${label}`, s.p95);
    put(`스크롤 프레임당 스크립트, ${label}`, ((after.ScriptDuration - before.ScriptDuration) * 1000) / 300);
    if (process.env.SHOT) {
      const { writeFileSync } = await import("node:fs");
      const { data } = await page.call("Page.captureScreenshot", { format: "png" });
      writeFileSync(`${process.env.SHOT}-${formatted ? "formatted" : "plain"}.png`, Buffer.from(data, "base64"));
      console.error(await page.evaluate("JSON.stringify(window.__calls)"));
    }
    await page.close();
  }
  if (problems.length) console.error(`화면 오류 ${problems.length}건: ${problems[0]}`);
} finally {
  chrome.kill();
  server.close();
  ws.close();
  await new Promise((r) => setTimeout(r, 300));
  rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
}
