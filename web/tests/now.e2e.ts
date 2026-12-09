// The first page, "现在": who waits on the person (answered from there),
// the places along the side, the keys that move between panes and answer.
import { expect } from "e2e";
import { pace, test } from "../e2e/fixtures.ts";
import fs from "node:fs";
import path from "node:path";
import { CLAUDE_DIR, DIR, bare, capture, closeIfThere, kp, page, paneIds, portOf, show, token } from "../e2e/keepane.ts";
import { phone } from "../e2e/phone.ts";
import { answersOf } from "../src/answers.ts";

const QUESTION = "Claude needs your permission to use Bash";

/**
 * A pane that reads as Claude Code (a script under a `claude-code` folder,
 * run by node, with a transcript where Claude Code keeps one for its
 * directory) and asks a yes-or-no question on its screen; what it is
 * answered, it prints as `got:<answer>`, and asks again. Its id.
 */
async function askingAgent(): Promise<string> {
  const code = path.join(DIR, "agent-bin", "claude-code");
  fs.mkdirSync(code, { recursive: true });
  const cli = path.join(code, "cli.cjs");
  fs.writeFileSync(
    cli,
    [
      'const rl = require("readline").createInterface({ input: process.stdin, output: process.stdout });',
      'const ask = () => rl.question("Allow it? [y/n] ", (a) => { console.log("got:" + a); ask(); });',
      "ask();",
      "setInterval(() => {}, 1 << 30);",
    ].join("\n"),
  );
  const work = path.join(DIR, "agent-work", token());
  fs.mkdirSync(work, { recursive: true });
  const before = new Set(paneIds());
  kp("split-window", "-d", "-t", "notes", "-c", work, process.execPath, cli);
  const pane = paneIds().find((p) => !before.has(p));
  if (!pane) throw new Error("no new pane");
  const folder = (process.platform === "win32" ? work : fs.realpathSync(work)).replace(/[^A-Za-z0-9]/g, "-");
  const project = path.join(CLAUDE_DIR, "projects", folder);
  fs.mkdirSync(project, { recursive: true });
  const usage = { input_tokens: 1000, output_tokens: 2000, cache_read_input_tokens: 10000 };
  const reply = { type: "assistant", message: { id: "m1", model: "claude-opus-5-5", content: [], usage } };
  fs.writeFileSync(path.join(project, "s.jsonl"), JSON.stringify(reply) + "\n");
  // Read as an agent (its transcript found), then asking.
  await expect.poll(() => show(pane, "#{agent_cost}"), { timeout: 20000, message: "read as Claude Code" }).toBe("$0.05");
  await expect.poll(() => capture(pane), { message: "its question on the screen" }).toContain("[y/n]");
  kp("pane-wait", "-t", pane, QUESTION);
  expect(show(pane, "#{pane_waiting}")).toBe(QUESTION);
  return pane;
}

/**
 * A pane that reads as Claude Code, in `ai`, quiet, with its transcript
 * (`lines`, JSON each, written now) where Claude Code keeps one. Its id and
 * a way to add lines to that transcript.
 */
async function quietAgent(lines: object[]): Promise<{ pane: string; add: (line: object) => void }> {
  const code = path.join(DIR, "agent-bin", "claude-code");
  fs.mkdirSync(code, { recursive: true });
  const cli = path.join(code, "idle.cjs");
  fs.writeFileSync(cli, "setInterval(() => {}, 1 << 30);\n");
  const work = path.join(DIR, "agent-work", token());
  fs.mkdirSync(work, { recursive: true });
  const before = new Set(paneIds());
  kp("split-window", "-d", "-t", "notes", "-c", work, process.execPath, cli);
  const pane = paneIds().find((p) => !before.has(p));
  if (!pane) throw new Error("no new pane");
  kp("set-work-mode", "-t", pane, "ai");
  const folder = (process.platform === "win32" ? work : fs.realpathSync(work)).replace(/[^A-Za-z0-9]/g, "-");
  const project = path.join(CLAUDE_DIR, "projects", folder);
  fs.mkdirSync(project, { recursive: true });
  const file = path.join(project, "s.jsonl");
  fs.writeFileSync(file, lines.map((l) => JSON.stringify(l) + "\n").join(""));
  return { pane, add: (line) => fs.appendFileSync(file, JSON.stringify(line) + "\n") };
}

test("work left in the background: its turn over, still working, until its task ends", async ({ app, browser }) => {
  const at = (s: number) => new Date(Date.now() - 60_000 + s * 1000).toISOString();
  const usage = { input_tokens: 1000, output_tokens: 2000, cache_read_input_tokens: 10000 };
  const reply = (s: number, id: string, content: object[], stop: string | null) => ({
    type: "assistant",
    timestamp: at(s),
    message: { id, model: "claude-opus-5-5", content, stop_reason: stop, usage },
  });
  const watch = "gh run watch 7 --exit-status";
  const { pane, add } = await quietAgent([
    { type: "user", timestamp: at(0), message: { role: "user", content: "release it, then wait for CI" } },
    reply(1, "m1", [{ type: "tool_use", id: "t1", name: "Bash", input: { command: watch, run_in_background: true } }], "tool_use"),
    {
      type: "user",
      timestamp: at(2),
      message: { role: "user", content: [{ type: "tool_result", tool_use_id: "t1", is_error: false, content: [{ type: "text", text: "Command running in background with ID: b1" }] }] },
    },
    reply(3, "m2", [{ type: "text", text: "CI runs; I will look when it ends." }], "end_turn"),
  ]);
  try {
    // Its turn over: free for a message; its background step still runs.
    await expect.poll(() => show(pane, "#{agent_background}"), { timeout: 20000, message: "read as running in the background" }).toBe("1");
    await expect.poll(() => show(pane, "#{pane_state}"), { message: "its turn over" }).toBe("idle");
    expect(show(pane, "#{agent_background_text}")).toBe(watch);
    await app.open(page(portOf(app.baseUrl)));
    await browser.reload();
    await browser.locator("#nav-now").click();
    // Under "在干活": what runs there, in place of its last line.
    const row = browser.locator(`[data-work="${pane}"]`);
    await expect(row).toHaveAttribute("data-background", "1");
    await expect(row).toContainText(`后台：${watch}`);
    // In the list of panes: drawn as working, free all the same.
    await browser.locator("#nav-panes").click();
    await expect(browser.locator(`[data-pane="${pane}"] .st`).first()).toHaveAttribute("class", /st-busy/);
    await expect(browser.locator(`[data-pane="${pane}"] .st`).first()).toHaveAttribute("aria-label", "空闲，后台还在跑");
    // Its task told over: nothing left; free, and done.
    add({
      type: "user",
      timestamp: at(50),
      turnOrigin: "task_notification",
      message: { role: "user", content: "<task-notification>\n<task-id>b1</task-id>\n<tool-use-id>t1</tool-use-id>\n<status>completed</status>\n<summary>Background command done</summary>\n</task-notification>" },
    });
    add(reply(51, "m3", [{ type: "text", text: "CI passed." }], "end_turn"));
    await expect.poll(() => show(pane, "#{agent_background}"), { timeout: 20000, message: "its task over" }).toBe("0");
    await expect(browser.locator(`[data-pane="${pane}"] .st`).first()).toHaveAttribute("class", /st-idle/);
    await browser.locator("#nav-now").click();
    await expect(browser.locator(`[data-work="${pane}"]`)).toHaveCount(0);
  } finally {
    closeIfThere(pane);
  }
});

test("what a screen offers as answers: its menu, else a y/n asked last", async () => {
  const keys = (lines: string[]) => answersOf(lines, "Yes", "No").map((a) => `${a.key}:${a.label}${a.enter ? "+Enter" : ""}`);
  // Claude Code's menu, coloured, a choice wrapped, a hint after two spaces.
  const menu = [
    "Bash command",
    "  cargo test -q --lib",
    "Do you want to proceed?",
    "\x1b[36m❯ 1. Yes\x1b[0m",
    "  2. Yes, and don't ask again for",
    "     cargo test",
    "  3. No, and tell Claude what to do differently  (esc)",
    "",
  ];
  expect(keys(menu)).toEqual(["1:Yes", "2:Yes, and don't ask again for", "3:No, and tell Claude what to do differently"]);
  // Codex's pointer, in a box.
  expect(keys(["│ › 1. Yes, proceed │", "│   2. No │"])).toEqual(["1:Yes, proceed", "2:No"]);
  // A list in the agent's text is not a menu: nothing pointed at.
  expect(keys(["Which one?", "1. Fix the parser", "2. Rewrite it", "", "> "])).toEqual([]);
  // A menu after such a list: the menu.
  expect(keys(["1. a", "2. b", "Pick:", "❯ 1. Yes", "  2. No"])).toEqual(["1:Yes", "2:No"]);
  // Out of order or alone: none.
  expect(keys(["❯ 1. Yes", "  3. No"])).toEqual([]);
  expect(keys(["❯ 1. Yes"])).toEqual([]);
  // A y/n on the last line written; one asked and answered before is not.
  expect(keys(["Overwrite it? (y/N) "])).toEqual(["y:Yes+Enter", "n:No+Enter"]);
  expect(keys(["Allow it? [y/n] y", "got:y", ""])).toEqual([]);
  expect(keys([])).toEqual([]);
  expect(keys(["", "  ", ""])).toEqual([]);
});

test("who waits: on the first page with its question, answered from there", async ({ app, browser }) => {
  const pane = await askingAgent();
  try {
    await app.open(page(portOf(app.baseUrl)));
    await browser.reload();
    await browser.locator("#nav-now").click();
    // The place's badge counts it; the page says it.
    await expect(browser.locator("#nav-now")).toContainText("1");
    const band = browser.locator(`[data-wait="${pane}"]`);
    await expect(band).toContainText(QUESTION);
    await expect(browser.locator("[data-now]")).toContainText("1 个在等你");
    // The answers its screen offers, as buttons; one tapped goes to the pane
    // (with Enter: the question reads a line).
    await expect(browser.locator(`[data-wait="${pane}"] [data-answer]`)).toHaveCount(2);
    // The answer held on its way: neither button pressable meanwhile, though
    // the screen is read again (twice) under them.
    let release = () => {};
    const held = new Promise<void>((r) => (release = r));
    await browser.route(/\/api\/send/, async (route) => {
      await held;
      await route.continue();
    });
    await browser.locator(`[data-wait="${pane}"] [data-answer="y"]`).click();
    await browser.waitForResponse(/\/api\/screen/);
    await browser.waitForResponse(/\/api\/screen/);
    await expect(browser.locator(`[data-wait="${pane}"] [data-answer="n"]`)).toBeDisabled();
    release();
    await expect.poll(() => capture(pane), { message: "the pane got the answer" }).toContain("got:y");
    await browser.unroute(/\/api\/send/);
    // Answered, the band goes; the pane still waits (nothing ended this
    // wait), so it comes back, as the count still says.
    const leaving = () => browser.evaluate((id) => !!document.querySelector(`[data-wait="${id}"].leaving`), pane);
    await expect.poll(leaving, { message: "the answered band goes" }).toBe(true);
    await expect.poll(leaving, { message: "a wait that goes on comes back", timeout: 15_000 }).toBe(false);
    await expect(band).toBeVisible();
    // In the list of panes: first, under "等你", saying what it waits for.
    await browser.locator("#nav-panes").click();
    await expect(browser.locator('[data-group="waiting"]')).toBeVisible();
    await expect(browser.locator("[data-pane]").first()).toHaveAttribute("data-pane", pane);
    await expect(browser.locator(`[data-pane="${pane}"] [data-waiting]`)).toContainText(QUESTION);
    const row = browser.locator(`[data-pane="${pane}"]`);
    // Open: the question and its answers over the box.
    await row.click();
    await expect(browser.locator("#waiting")).toContainText(QUESTION);
    await expect(browser.locator("#waiting [data-answer]")).toHaveCount(2);
  } finally {
    closeIfThere(pane);
  }
});

test("a wide screen answers from the keyboard, and J and K go from pane to pane", async ({ app, browser }) => {
  const pane = await askingAgent();
  try {
    await app.open(page(portOf(app.baseUrl), pane.replace("%", "")));
    await browser.reload();
    await expect(browser.locator("#waiting [data-answer]")).toHaveCount(2);
    // Not while typing in the box: there "n" is a letter.
    await browser.locator("#text").click();
    await browser.keyboard.press("n");
    await expect(browser.locator("#text")).toHaveValue("n");
    await browser.locator("#text").fill("");
    await browser.locator("#screen").click();
    await browser.keyboard.press("n");
    await expect.poll(() => capture(pane), { message: "the pane got the answer" }).toContain("got:n");
    // J: the next pane, as listed (who waits first, so the next is another).
    const before = await browser.evaluate(() => String(history.state?.pane ?? ""));
    expect(before).toBe(pane);
    await browser.keyboard.press("j");
    await expect.poll(() => browser.evaluate(() => String(history.state?.pane ?? ""))).not.toBe(pane);
    await pace();
    await browser.keyboard.press("k");
    await expect.poll(() => browser.evaluate(() => String(history.state?.pane ?? ""))).toBe(pane);
  } finally {
    closeIfThere(pane);
  }
});

test("the places: a rail on a wide screen, tabs along the bottom of a phone", async ({ app, browser }) => {
  // A first visit lands on what happens now.
  await app.open(bare(portOf(app.baseUrl)));
  await expect(browser.locator("#nav-now")).toHaveAttribute("aria-current", "page");
  await expect(browser.locator("[data-now]")).toBeVisible();
  for (const [place, shown] of [
    ["chat", null],
    ["shares", null],
    ["panes", "#new-session"],
    ["now", "[data-now]"],
  ] as const) {
    await browser.locator(`#rail #nav-${place}`).click();
    await expect(browser.locator(`#nav-${place}`)).toHaveAttribute("aria-current", "page");
    await expect(browser.locator(`[data-place="${place}"]`)).toBeVisible();
    if (shown) await expect(browser.locator(shown)).toBeVisible();
  }
  // The place is kept: the page opens on it again.
  await browser.locator("#nav-panes").click();
  await browser.reload();
  await expect(browser.locator("#nav-panes")).toHaveAttribute("aria-current", "page");
  // A phone: the same places along the bottom, gone inside a pane.
  const finger = await phone(browser);
  await expect(browser.locator("#tabs #nav-now")).toBeVisible();
  await finger.tap(browser.locator("[data-pane]").first());
  await expect(browser.locator("#text")).toBeVisible();
  await expect(browser.locator("#tabs")).toHaveCount(0);
  await finger.close();
});

test("the keys under the box: hidden until asked for, kept so", async ({ app, browser }) => {
  await app.open(page(portOf(app.baseUrl), show("work:0.0", "#{pane_id}").replace("%", "")));
  await browser.reload();
  await expect(browser.locator("#text")).toBeVisible();
  await expect(browser.locator("#keys")).toHaveCount(0);
  await browser.locator("#keys-toggle").click();
  await expect(browser.locator("#keys")).toBeVisible();
  await expect(browser.locator("#keys-toggle")).toHaveAttribute("aria-pressed", "true");
  await browser.reload();
  await expect(browser.locator("#keys")).toBeVisible();
  await browser.locator("#keys-toggle").click();
  await expect(browser.locator("#keys")).toHaveCount(0);
});
