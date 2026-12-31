// The running CellX app through WebDriver (tauri-driver), for the end-to-end tests.
// Plain fetch and node:test: no packages beyond Node.
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { audit as auditPage } from "./audit.mjs";

// The Windows parts have not worked in CI yet: msedgedriver does not reach the web view of the installed app.
const WINDOWS = process.platform === "win32";
const ROOT = resolve(import.meta.dirname, "../../..");
const BINARY = process.env.CELLX_E2E_APP ?? join(ROOT, "target/debug", WINDOWS ? "cellx-desktop.exe" : "cellx-desktop");
export const OUT = process.env.CELLX_E2E_OUT ?? join(ROOT, "target/e2e");
export const FIXTURES = join(ROOT, "crates/cellx-core/tests/fixtures");
const WAIT_MS = 15_000;

/** WebDriver's code points for keys that are not characters. */
const KEYS = {
  Backspace: "\uE003", Tab: "\uE004", Enter: "\uE007", Shift: "\uE008", Ctrl: "\uE009", Alt: "\uE00A", Escape: "\uE00C",
  Space: " ", PageDown: "\uE00F", End: "\uE010", Home: "\uE011", Left: "\uE012", Up: "\uE013", Right: "\uE014", Down: "\uE015",
  Delete: "\uE017", F2: "\uE032", F7: "\uE037", F9: "\uE039",
};
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

const freePort = () =>
  new Promise((done, fail) => {
    const s = createServer();
    s.on("error", fail);
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => done(port));
    });
  });

/** Settings and temporary folders for one or more runs of the app. */
export const newHome = () => mkdtempSync(join(realpathSync(tmpdir()), "cellx-e2e-"));

export class App {
  /**
   * Starts the app with settings and temporary folders of its own.
   * A copy of `fixture` or the file `file` opens at start; `home` (from `newHome`) keeps settings
   * between runs of the app.
   */
  static async start(name, { file, fixture, home } = {}) {
    const app = new App();
    app.name = name;
    app.shots = 0;
    app.findings = [];
    app.home = home ?? newHome();
    if (fixture) copyFileSync(join(FIXTURES, fixture), (file = join(app.home, fixture.split("/").pop())));
    app.file = file;
    app.temp = join(app.home, "tmp");
    mkdirSync(app.temp, { recursive: true });
    mkdirSync(join(OUT, "logs"), { recursive: true });
    const port = await freePort();
    const native = await freePort();
    const log = openSync(join(OUT, "logs", `${name}.log`), "a");
    const args = ["--port", String(port), "--native-port", String(native)];
    if (process.env.CELLX_E2E_NATIVE_DRIVER) args.push("--native-driver", process.env.CELLX_E2E_NATIVE_DRIVER);
    app.driver = spawn(process.env.CELLX_E2E_DRIVER ?? "tauri-driver", args, {
      stdio: ["ignore", log, log],
      detached: !WINDOWS,
      env: {
        ...process.env,
        ...(WINDOWS
          ? { TEMP: app.temp, TMP: app.temp, LOCALAPPDATA: join(app.home, "local"), APPDATA: join(app.home, "roaming") }
          : { TMPDIR: app.temp, HOME: app.home, XDG_DATA_HOME: join(app.home, "data"), XDG_CONFIG_HOME: join(app.home, "config"), XDG_CACHE_HOME: join(app.home, "cache"), LANG: "ko_KR.UTF-8" }),
      },
    });
    app.driver.on("error", (e) => (app.spawnError = e));
    app.base = `http://127.0.0.1:${port}`;
    try {
      await app.until("tauri-driver", async () => {
        if (app.spawnError) throw app.spawnError;
        return fetch(`${app.base}/status`).then(() => true, () => false);
      });
      // msedgedriver turns every argument into a `--switch`, so on Windows the file opens below.
      const options = { application: BINARY, args: file && !WINDOWS ? [file] : [], ...(WINDOWS && { webviewOptions: { userDataFolder: join(app.home, "webview") } }) };
      const { sessionId } = await app.request("POST", "/session", { capabilities: { alwaysMatch: { "tauri:options": options } } });
      app.base += `/session/${sessionId}`;
      await app.request("POST", "/timeouts", { script: 60_000, pageLoad: 60_000, implicit: 0 });
      await app.ready();
      if (file && WINDOWS) {
        const failed = await app.invoke("open_file", { path: file, password: null }).then(() => null, (e) => e);
        if (failed && !/PASSWORD_REQUIRED/.test(failed.message)) throw failed;
        await app.reload();
      }
      return app;
    } catch (e) {
      await app.stop();
      throw e;
    }
  }

  async request(method, path, body) {
    const r = await fetch(this.base + path, {
      method,
      headers: { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const { value } = await r.json();
    if (!r.ok) throw new Error(`${method} ${path}: ${value?.error}: ${String(value?.message).slice(0, 600)}`);
    return value;
  }

  /** Waits until `check` gives something truthy, and returns it. */
  async until(what, check, ms = WAIT_MS) {
    const end = Date.now() + ms;
    for (;;) {
      const v = await check();
      if (v) return v;
      if (Date.now() > end) throw new Error(`${ms / 1000}초 안에 되지 않음: ${what}`);
      await sleep(80);
    }
  }

  /** Runs `fn` in the page. It must not refer to anything outside itself; a promise is awaited. */
  async js(fn, ...args) {
    const script = `const done = arguments[arguments.length - 1];
      const args = Array.prototype.slice.call(arguments, 0, -1);
      Promise.resolve().then(() => (${fn})(...args)).then((v) => done({ v: v === undefined ? null : v }), (e) => done({ e: String((e && e.message) || (typeof e === "object" ? JSON.stringify(e) : e)) }));`;
    const r = await this.request("POST", "/execute/async", { script, args });
    if (r.e !== undefined) throw new Error(r.e);
    return r.v;
  }

  /** One of the app's own commands, for set-up and for reading results the canvas does not expose. */
  invoke(command, args = {}) {
    return this.js((c, a) => window.__TAURI_INTERNALS__.invoke(c, a), command, args);
  }

  async ready() {
    await this.until("화면이 뜸", () => this.js(() => !!document.querySelector(".grid-canvas") && !document.querySelector(".busy")).catch(() => false), 60_000);
    await this.js(() => {
      if (window.__e2eErrors) return;
      window.__e2eErrors = [];
      window.addEventListener("error", (e) => window.__e2eErrors.push(String(e.message)));
      window.addEventListener("unhandledrejection", (e) => window.__e2eErrors.push(`unhandled: ${String(e.reason?.message ?? e.reason)}`));
      const error = console.error;
      console.error = (...a) => (window.__e2eErrors.push(a.map(String).join(" ").slice(0, 500)), error(...a));
    });
  }

  /** Draws the page anew; the workbook stays, as it lives in the core. */
  async reload() {
    await this.keepErrors();
    await this.request("POST", "/refresh", {});
    await this.ready();
  }

  async keepErrors() {
    const seen = await this.js(() => (window.__e2eErrors ?? []).splice(0));
    for (const e of seen) this.findings.push(`콘솔 오류: ${e}`);
  }

  /** Puts values and formulas in the first sheet at once: rows of inputs from A1. */
  async seed(rows, sheet = 0) {
    const cells = rows.flatMap((r, i) => r.map((v, j) => [i + 1, j + 1, String(v)]));
    await this.invoke("set_cells", { sheet, cells });
    await this.reload();
  }

  // ---- keyboard and mouse

  async actions(...sources) {
    await this.request("POST", "/actions", { actions: sources });
    // Lifts what is still held down. A click that ends the app leaves nothing to lift.
    await this.request("DELETE", "/actions").catch((e) => {
      if (this.running()) throw e;
    });
  }

  /** `Ctrl+Shift+L`, `Enter`, `F7`; several in turn. */
  async key(...combos) {
    for (const combo of combos) {
      const keys = (combo === " " ? [" "] : combo.split("+")).map((k) => KEYS[k] ?? k);
      await this.actions({
        type: "key",
        id: "keyboard",
        actions: [...keys.map((value) => ({ type: "keyDown", value })), ...keys.toReversed().map((value) => ({ type: "keyUp", value }))],
      });
    }
  }

  /** Types ASCII text into whatever has the focus. */
  async type(text) {
    await this.actions({ type: "key", id: "keyboard", actions: [...text].flatMap((value) => [{ type: "keyDown", value }, { type: "keyUp", value }]) });
  }

  async clickAt(x, y, { button = 0, count = 1 } = {}) {
    const press = [{ type: "pointerDown", button }, { type: "pointerUp", button }];
    await this.actions({
      type: "pointer",
      id: "mouse",
      parameters: { pointerType: "mouse" },
      actions: [{ type: "pointerMove", duration: 0, x: Math.round(x), y: Math.round(y) }, ...Array.from({ length: count }, () => press).flat()],
    });
  }

  async drag(x0, y0, x1, y1) {
    await this.actions({
      type: "pointer",
      id: "mouse",
      parameters: { pointerType: "mouse" },
      actions: [
        { type: "pointerMove", duration: 0, x: Math.round(x0), y: Math.round(y0) },
        { type: "pointerDown", button: 0 },
        { type: "pointerMove", duration: 60, x: Math.round((x0 + x1) / 2), y: Math.round((y0 + y1) / 2) },
        { type: "pointerMove", duration: 60, x: Math.round(x1), y: Math.round(y1) },
        { type: "pointerUp", button: 0 },
      ],
    });
  }

  // ---- page elements

  /**
   * Where the element shown on top for `selector` (with exactly or partly the text `text`) is.
   * Null when there is none, it is disabled, or something covers it.
   */
  find(selector, text = null, { covered = false } = {}) {
    return this.js(
      (sel, txt, any) => {
        const clean = (s) => (s ?? "").replace(/\s+/g, " ").trim();
        const all = [...document.querySelectorAll(sel)].filter((e) => e.getClientRects().length && !e.disabled);
        const names = (e) => [clean(e.innerText), clean(e.getAttribute("aria-label")), clean(e.title), clean(e.value === undefined ? "" : String(e.value))];
        const hit =
          txt === null
            ? all[0]
            : all.find((e) => names(e).includes(txt)) ??
              all.find((e) => names(e).some((n) => n.replace(/^[^\p{L}\p{N}]+/u, "").replace(/[^\p{L}\p{N}.)…]+$/u, "") === txt)) ??
              all.find((e) => names(e).some((n) => n.includes(txt)));
        if (!hit) return null;
        // Only what will be pressed: a mere look must not move the page (printed pages clip their charts).
        if (!any) hit.scrollIntoView({ block: "nearest", inline: "nearest" });
        const r = hit.getBoundingClientRect();
        const x = r.x + r.width / 2;
        const y = r.y + r.height / 2;
        const top = document.elementFromPoint(x, y);
        if (!any && !(top && (hit.contains(top) || top.contains(hit)))) return null;
        return { x, y, left: r.x, top: r.y, w: r.width, h: r.height, text: clean(hit.innerText) };
      },
      selector,
      text,
      covered,
    );
  }

  see(selector, text = null) {
    return this.until(`보임: ${selector} ${text ?? ""}`, () => this.find(selector, text, { covered: true }));
  }

  gone(selector, text = null) {
    return this.until(`사라짐: ${selector} ${text ?? ""}`, async () => !(await this.find(selector, text, { covered: true })));
  }

  async click(selector, text = null, options) {
    const at = await this.until(`누를 수 있음: ${selector} ${text ?? ""}`, () => this.find(selector, text));
    await this.clickAt(at.x, at.y, options);
  }

  /** Replaces the text of an input as a person would: click, select all, type. */
  async fill(selector, value, text = null) {
    await this.click(selector, text);
    await this.key("Ctrl+a");
    if (value === "") await this.key("Delete");
    else await this.type(value);
  }

  /** Native select lists open outside the page, so the choice is made as an event, in the first list that has it. */
  async choose(selector, value) {
    await this.js(
      (sel, v) => {
        const all = [...document.querySelectorAll(sel)];
        const e = all.find((x) => [...x.options].some((o) => o.value === v));
        if (!e) throw new Error(`${sel}: ${v} 없음 (${all.map((x) => [...x.options].map((o) => o.value).join())})`);
        Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value").set.call(e, v);
        e.dispatchEvent(new Event("change", { bubbles: true }));
      },
      selector,
      value,
    );
    await sleep(50);
  }

  /** A ribbon command: the tab, the button, and the item when the button opens a list. */
  async ribbon(tab, button, item = null) {
    await this.click(".rtabs .rtab", tab);
    await this.click(".ribbon .rbody button", button);
    if (item !== null) await this.click(".dropdown-panel button", item);
  }

  /** What an open context menu's entry does. */
  menu(label) {
    return this.click(".context-menu .menu-item", label);
  }

  /** A right click on a cell. */
  async contextMenu(ref) {
    const at = await this.cell(ref);
    await this.clickAt(at.x, at.y, { button: 2 });
    await this.see(".context-menu");
  }

  /** Ticks or clears a check box given by its label, when it is not so already. */
  async check(scope, label, on = true) {
    const state = () =>
      this.js((s, l) => [...document.querySelectorAll(`${s} label`)].find((e) => e.innerText.replace(/\s+/g, " ").trim() === l)?.querySelector("input")?.checked ?? null, scope, label);
    if ((await this.until(`확인란 ${label}`, async () => ({ on: await state() }))).on === on) return;
    await this.click(`${scope} label`, label);
    await this.until(`${label} 선택=${on}`, async () => (await state()) === on);
  }

  // ---- the grid

  /** Goes to a cell or range through the name box. */
  async go(ref) {
    await this.fill(".name-box", ref);
    await this.key("Enter");
    await this.until(`${ref}(으)로 이동`, () => this.js(() => document.activeElement?.closest(".cell-editor-host") != null)).catch(async (e) => {
      const seen = await this.js(() => ({ focus: document.hasFocus(), active: document.activeElement?.outerHTML.slice(0, 200), name: document.querySelector(".name-box").value }));
      throw new Error(`${e.message} ${JSON.stringify(seen)}`);
    });
  }

  /** Middle of the selected cell, in the window. */
  async cell(ref) {
    await this.go(ref);
    await sleep(60);
    return this.js(() => {
      const r = document.querySelector(".cell-editor-host").getBoundingClientRect();
      return { x: r.x + r.width / 2, y: r.y + r.height / 2, left: r.x, top: r.y, w: r.width, h: r.height };
    });
  }

  /** What the core holds: `text` as shown, `input` as typed, `style`. */
  detail(ref, sheet = 0) {
    const [, letters, row] = /^([A-Z]+)(\d+)$/.exec(ref);
    const col = [...letters].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0);
    return this.invoke("cell_detail", { sheet, row: Number(row), col });
  }

  /** The filled cells of a sheet, by address: `{ A1: { text, style, … } }`. */
  async cells(sheet = 0, rows = 40, cols = 20) {
    const { cells } = await this.invoke("viewport", { sheet, row0: 1, col0: 1, row1: rows, col1: cols, formulas: false });
    return Object.fromEntries(cells.map((c) => [`${String.fromCharCode(64 + c.col)}${c.row}`, c]));
  }

  /** Waits for a cell to show `text`. */
  async shows(ref, text, sheet = 0) {
    let last;
    await this.until(`${ref} = ${text}`, async () => (last = (await this.detail(ref, sheet)).text) === text).catch((e) => {
      throw new Error(`${e.message} (지금 ${JSON.stringify(last)})`);
    });
  }

  // ---- evidence

  /** Saves a picture of the window and checks its layout; what looks wrong becomes a finding. */
  async shot(label, { layout = true } = {}) {
    await sleep(250);
    const png = await this.request("GET", "/screenshot");
    mkdirSync(join(OUT, "screens"), { recursive: true });
    const file = `${this.name}-${String(++this.shots).padStart(2, "0")}-${label}`;
    writeFileSync(join(OUT, "screens", `${file}.png`), Buffer.from(png, "base64"));
    // The same fault shows in every later picture: named once, with the first.
    if (layout)
      for (const f of await this.js(auditPage))
        if (!this.findings.some((x) => x.endsWith(`: ${f}`))) this.findings.push(`${file}: ${f}`);
  }

  // ---- the end

  /** The app's own processes: those that run the tested program. */
  running() {
    if (WINDOWS) return execFileSync("tasklist", ["/FI", `IMAGENAME eq ${basename(BINARY)}`, "/NH"], { encoding: "utf8" }).toLowerCase().includes(basename(BINARY).toLowerCase());
    return readdirSync("/proc").some((pid) => {
      if (!/^\d+$/.test(pid)) return false;
      try {
        return readFileSync(`/proc/${pid}/environ`, "utf8").includes(`HOME=${this.home}\0`) && readFileSync(`/proc/${pid}/cmdline`, "utf8").startsWith(BINARY);
      } catch {
        return false;
      }
    });
  }

  /** The window's close button, as the window manager presses it. */
  closeWindow() {
    if (WINDOWS)
      execFileSync("powershell", ["-NoProfile", "-Command", `Get-Process -Name "${basename(BINARY, ".exe")}" | ForEach-Object { $_.CloseMainWindow() }`]);
    else execFileSync("wmctrl", ["-c", "CellX"]);
  }

  /** Ends the app as a person does, so that the web view writes its settings; nothing may be unsaved. */
  async quit() {
    await this.keepErrors();
    this.closeWindow();
    await this.until("앱 종료", () => !this.running());
  }

  async stop() {
    if (this.stopped) return;
    this.stopped = true;
    if (this.base?.includes("/session/")) await this.request("DELETE", "").catch(() => {});
    if (this.driver?.pid && this.driver.exitCode === null) {
      try {
        if (WINDOWS) execFileSync("taskkill", ["/PID", String(this.driver.pid), "/T", "/F"], { stdio: "ignore" });
        else process.kill(-this.driver.pid, "SIGTERM");
      } catch {
        // Already gone.
      }
    }
  }
}

/** Runs one scenario in an app of its own; a failure leaves a picture and the open dialogs' text. */
export async function withApp(name, options, scenario) {
  const app = await App.start(name, options);
  try {
    await scenario(app);
    await app.keepErrors().catch(() => {});
  } catch (e) {
    await app.shot("FAILED").catch(() => {});
    const page = await app
      .js(() => [...document.querySelectorAll(".modal, .float-panel, .dropdown-panel, .statusbar")].map((x) => x.innerText).join("\n---\n").slice(0, 1500))
      .catch(() => "");
    e.message += `\n[화면] ${page}`;
    throw e;
  } finally {
    if (app.findings.length) {
      mkdirSync(OUT, { recursive: true });
      writeFileSync(join(OUT, `findings-${name}.txt`), [...new Set(app.findings)].join("\n") + "\n");
      for (const f of new Set(app.findings)) console.log(`FINDING ${name}: ${f}`);
    }
    await app.stop();
    if (!options.home) await sleep(200).then(() => rmSync(app.home, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })).catch(() => {});
  }
}

export { assert, existsSync, sleep, WINDOWS };
