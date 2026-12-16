// The group chat on the page: the channels as a chat app lists them (the
// one last said in first, what is unread on it), one opened shows what was
// said and who is there, and what the person types goes into the channel,
// a `@` listing the members to name. Expected values come from the server
// (`chat` commands), never from the page.
import { execFileSync } from "node:child_process";
import { rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect } from "e2e";
import { afterEach, beforeEach } from "@e2e-dev/web";
import { contrasts, dialog, illegible, test } from "../e2e/fixtures.ts";
import { EXE, SOCKET, keyOn, kp, page, paneNumber, portOf, token } from "../e2e/keepane.ts";

type Line = { seq: number; kind: string; text: string; from?: { handle: string }; files?: { name: string; size: number; file: string }[]; re?: number };
type Channel = { name: string; unread: number };

let tok = "";
let older = "";
let newer = "";
let bot = "";
let window = "";
const said = ["the build is green", "notes are in"];

/** A keepane command run as pane `pane`: what a pane's own environment
 *  says (its server's name and its number). */
const asPane = (pane: string, ...args: string[]) =>
  execFileSync(EXE, ["-L", SOCKET, ...args], { encoding: "utf8", env: { ...process.env, KEEPANE: SOCKET, KEEPANE_PANE: pane } });
const channels = (): Channel[] => JSON.parse(kp("chat-list", "-J"));
const lines = (c: string): Line[] => JSON.parse(kp("chat-read", c, "--all", "-n", "50", "-J")).lines;

beforeEach(() => {
  tok = token();
  // By name the other way round from when each was said in: the order on
  // the page can only come from the last line.
  older = `a-older-${tok}`;
  newer = `z-newer-${tok}`;
  bot = `bot${tok}`;
  window = `chat-${tok}`;
  kp("chat-new", older, "--topic", "said in first");
  kp("chat-new", newer, "--topic", "said in last");
  kp("new-window", "-d", "-t", "work", "-n", window);
  const pane = paneNumber(`work:${window}`);
  asPane(pane, "chat-join", older, "--as", bot, "--role", "builder");
  asPane(pane, "chat-join", newer, "--as", bot, "--role", "builder");
  asPane(pane, "chat-say", older, "an older line");
  for (const s of said) asPane(pane, "chat-say", newer, s);
});

afterEach(() => {
  for (const c of [older, newer]) if (c) kp("chat-delete", c);
  if (window && new RegExp(`^\\d+: ${window}\\b`, "m").test(kp("list-windows", "-t", "work"))) kp("kill-window", "-t", `work:${window}`);
});

test("the channels are listed by their last line and one opened says what was said there", async ({ app, screen, browser }) => {
  // What is unread, as the server counts it before the page shows anything.
  expect(channels().find((c) => c.name === newer)!.unread).toBe(said.length);
  expect(channels().find((c) => c.name === older)!.unread).toBe(1);
  await app.open(page(portOf(app.baseUrl)));
  await browser.locator("#nav-chat").click();
  const list = screen.getByRole("complementary", "频道");
  await expect(list.getByRole("button", `#${newer}`)).toBeVisible();
  // The order: the one said in last above the other.
  const order = await browser.evaluate(() =>
    [...document.querySelectorAll('aside[aria-label="频道"] button[aria-label^="#"]')].map((b) => b.getAttribute("aria-label")),
  );
  expect(order.indexOf(`#${newer}`)).toBeLessThan(order.indexOf(`#${older}`));
  // On a wide screen the one said in last opens by itself (and is read by
  // being shown); the other keeps its unread count on it.
  await expect(list.getByRole("button", `#${older}`).getByLabel("1 条未读")).toBeVisible();

  // Opened: what was said, who is there; and it counts as read.
  await list.getByRole("button", `#${newer}`).click();
  const talk = screen.getByRole("region", `#${newer}`);
  for (const s of said) await expect(talk.getByText(s)).toBeVisible();
  await expect(talk.getByRole("button", "成员")).toHaveText("1");
  await expect.poll(() => channels().find((c) => c.name === newer)!.unread, { message: "read by being shown" }).toBe(0);

  // Typed: a `@` lists the members, Tab puts one in, Enter says it.
  const box = talk.getByRole("textbox", `在 #${newer} 里说点什么`);
  await box.click();
  await box.pressSequentially("thanks @bo");
  const named = screen.getByRole("listbox", "可以点名的成员");
  await expect(named.getByRole("option")).toHaveCount(1);
  await expect(named).toContainText(`@${bot}`);
  await box.press("Tab");
  await expect(box).toHaveValue(`thanks @${bot} `);
  await box.pressSequentially("all good");
  await box.press("Enter");
  await expect
    .poll(() => lines(newer).find((l) => l.kind === "say" && l.text === `thanks @${bot} all good`)?.from?.handle ?? "", {
      message: "said in the channel, as the person",
    })
    .toMatch(/^you@/);
  await expect(box).toHaveValue("");
  await expect(talk.getByText(`thanks @${bot} all good`)).toBeVisible();
  // Said from elsewhere while it is open: it comes (the page reads the
  // lines again when the channel's last line is another).
  const later = `from the terminal ${tok}`;
  asPane(paneNumber(`work:${window}`), "chat-say", newer, later);
  await expect(talk.getByText(later)).toBeVisible();

  // Back to the panes: the page as the other tests expect it.
  await browser.locator("#nav-panes").click();
  await expect(browser.locator("#nav-panes")).toHaveAttribute("aria-current", "page");
});

test("the channels fold to a strip of their marks, unread counts kept, and stay so after a reload", async ({ app, screen, browser }) => {
  const unread = channels().find((c) => c.name === older)!.unread;
  expect(unread).toBe(1);
  await app.open(page(portOf(app.baseUrl)));
  await browser.locator("#nav-chat").click();
  const list = screen.getByRole("complementary", "频道");
  await expect(list.getByRole("button", `#${newer}`)).toBeVisible();
  await browser.locator("#chat-fold").click();
  // The strip: each channel's mark, what is unread on it as the server counts.
  await expect(browser.locator(`[data-chat-rail] button[aria-label="#${older} · ${unread} 条未读"]`)).toBeVisible();
  expect((await browser.locator('aside[aria-label="频道"]').boundingBox())!.width).toBeLessThanOrEqual(80);
  // A mark opens its channel beside the strip.
  await browser.locator(`[data-chat-rail] button[aria-label^="#${older}"]`).click();
  await expect(screen.getByRole("region", `#${older}`).getByText("an older line")).toBeVisible();
  await expect.poll(() => channels().find((c) => c.name === older)!.unread, { message: "read by being shown" }).toBe(0);
  // Kept on this device.
  await browser.reload();
  await browser.locator("#nav-chat").click();
  await expect(browser.locator("[data-chat-rail]")).toBeVisible();
  await browser.locator("#chat-fold").click();
  await expect(list.getByRole("button", `#${newer}`)).toBeVisible();
  await expect(browser.locator("[data-chat-rail]")).toHaveCount(0);
  await browser.locator("#nav-panes").click();
});

test("a channel's mark says the start of its name, in the list, on the strip and over the channel", async ({ app, screen, browser }) => {
  // Names the server takes (letters of any script, digits, - and _); what
  // each mark must say is the rule's, written out here, not the page's.
  const wide = `发版${tok}`;
  const bare = "_-_"; // not "-…": that reads as an option
  try {
    kp("chat-delete", bare);
  } catch {
    // Not left from an earlier run: nothing to clear.
  }
  kp("chat-new", wide);
  kp("chat-new", bare);
  try {
    const names = channels().map((c) => c.name);
    for (const n of [older, newer, wide, bare]) expect(names).toContain(n);
    const want: [string, string][] = [
      [older, "AO"],
      [newer, "ZN"],
      [wide, "发"],
      [bare, "#"],
    ];
    const marks = (within: string) =>
      browser.evaluate(
        (sel) => Object.fromEntries([...document.querySelectorAll(sel as string)].map((b) => [b.getAttribute("aria-label")!.split(" · ")[0], b.querySelector("[data-mark]")?.textContent ?? null])),
        within,
      );
    await app.open(page(portOf(app.baseUrl)));
    await browser.locator("#nav-chat").click();
    const list = screen.getByRole("complementary", "频道");
    await expect(list.getByRole("button", `#${bare}`)).toBeVisible();
    const inList = await marks('aside[aria-label="频道"] button[aria-label^="#"]');
    for (const [n, m] of want) expect(inList[`#${n}`], n).toBe(m);
    // Over the channel opened: the same mark, smaller.
    await list.getByRole("button", `#${wide}`).click();
    await expect(screen.getByRole("region", `#${wide}`)).toBeVisible();
    await expect(browser.locator(`section[aria-label="#${wide}"] [data-mark]`)).toHaveText("发");
    // Folded to the strip: the mark is all there is, so it is the same.
    await browser.locator("#chat-fold").click();
    await expect(browser.locator("[data-chat-rail]")).toBeVisible();
    const onStrip = await marks("[data-chat-rail] button");
    for (const [n, m] of want) expect(onStrip[`#${n}`], n).toBe(m);
    // Marks read in light and dark: letters on a fill, 4.5:1 at least (WCAG
    // AA for text under 18.66 px bold). A mark's colour comes from its name
    // (the page's hash, mod its 6 colours): names are picked so that every
    // colour is drawn, and the page is checked to draw 6.
    const hash = (s: string) => [...s].reduce((h, c) => (h * 31 + c.charCodeAt(0)) >>> 0, 7);
    const extras: string[] = [];
    for (let i = 0, got = new Set(); got.size < 6; i++) {
      const n = `m${i}${tok}`;
      if (!got.has(hash(n) % 6)) (got.add(hash(n) % 6), extras.push(n));
    }
    for (const n of extras) kp("chat-new", n);
    try {
      for (const mode of ["dark", "light"]) {
        await browser.evaluate((m) => (localStorage.setItem("keepane-mode", m), null), mode);
        await browser.reload();
        await browser.locator("#nav-chat").click();
        for (const n of extras) await expect(browser.locator(`[data-chat-rail] button[aria-label="#${n}"]`)).toBeVisible();
        await expect.poll(() => browser.evaluate((m) => document.documentElement.classList.contains(m), mode)).toBe(true);
        const seen = await contrasts(browser, "[data-chat-rail] [data-mark]");
        const fills = await browser.evaluate(() => new Set([...document.querySelectorAll("[data-chat-rail] [data-mark]")].map((m) => getComputedStyle(m).backgroundColor)).size);
        expect(fills, `${mode}: every colour drawn`).toBe(6);
        expect(seen.filter((s) => s.ratio < 4.5), mode).toEqual([]);
      }
    } finally {
      for (const n of extras) kp("chat-delete", n);
    }
    await browser.evaluate(() => (localStorage.removeItem("keepane-mode"), localStorage.removeItem("keepane-chat-rail"), null));
    await browser.reload();
    await browser.locator("#nav-panes").click();
  } finally {
    kp("chat-delete", wide);
    kp("chat-delete", bare);
  }
});

test("a file sent in a channel shows by name and size and saves as it was sent", async ({ app, screen, browser }) => {
  // Sent by the bot, from a file of known bytes; what the line says of it
  // is the server's.
  const source = path.join(os.tmpdir(), `report-${tok}.txt`);
  const body = `report ${tok}\nsecond line, ünïcode\n`;
  writeFileSync(source, body);
  try {
    asPane(paneNumber(`work:${window}`), "chat-say", older, "--file", source, "the report");
  } finally {
    rmSync(source, { force: true });
  }
  const sent = lines(older).at(-1)!.files![0];
  expect(sent.name).toBe(`report-${tok}.txt`);
  expect(sent.size).toBe(Buffer.byteLength(body));

  await app.open(page(portOf(app.baseUrl)));
  await browser.locator("#nav-chat").click();
  await screen.getByRole("complementary", "频道").getByRole("button", `#${older}`).click();
  const talk = screen.getByRole("region", `#${older}`);
  await expect(talk.getByText("the report")).toBeVisible();
  const chip = talk.getByRole("button", `查看 ${sent.name}`);
  await expect(chip).toBeVisible();
  await expect(chip).toContainText(`${sent.size} B`);

  // Shown (its text), and saved from there: what the page hands the
  // browser is the file's name and bytes.
  await chip.click();
  const shown = dialog(screen, `${sent.name} 的预览`);
  await expect(shown.getByLabel("文件内容")).toHaveText(body.trimEnd());
  const save = shown.getByRole("button", "保存");
  await browser.evaluate(() => {
    const w = window as unknown as { saved?: { name: string; text: string } };
    HTMLAnchorElement.prototype.click = function (this: HTMLAnchorElement) {
      const name = this.download;
      void fetch(this.href).then((r) => r.text()).then((text) => (w.saved = { name, text }));
    };
    return null;
  });
  await save.click();
  await expect
    .poll(() => browser.evaluate(() => (window as unknown as { saved?: { name: string; text: string } }).saved ?? null), {
      message: "the page saved it",
    })
    .toEqual({ name: sent.name, text: body });

  // Asked for outside the channel's folder: refused, by the server.
  const base = app.baseUrl!.replace(/\/$/, "");
  const key = keyOn(portOf(app.baseUrl));
  const id = (JSON.parse(kp("chat-list", "-J")) as { name: string; id: string }[]).find((c) => c.name === older)!.id;
  const ask = (f: string) => fetch(`${base}/api/chat/file?c=${id}&f=${encodeURIComponent(f)}`, { headers: { "X-Keepane-Key": key } });
  expect((await ask(sent.file)).status).toBe(200);
  expect((await ask("../../channels.json")).status).toBe(400);
  expect((await ask(sent.file.replace(sent.name, "..\\..\\x"))).status).toBe(400);
});
test("a line is replied to from the page: the reply is in its thread and quotes it", async ({ app, screen, browser }) => {
  // The line replied to, and its number, from the server.
  const asked = lines(older).filter((l) => l.kind === "say").at(-1)!;
  expect(asked.text).toBe("an older line");
  await app.open(page(portOf(app.baseUrl)));
  await browser.locator("#nav-chat").click();
  await screen.getByRole("complementary", "频道").getByRole("button", `#${older}`).click();
  const talk = screen.getByRole("region", `#${older}`);
  await expect(talk.getByText("an older line")).toBeVisible();

  // Reply picked, then let go with Esc: nothing changes on the server.
  await talk.getByRole("button", `回复 #${asked.seq}`).click();
  await expect(talk.getByRole("status", `正在回复 #${asked.seq}`)).toBeVisible();
  const box = talk.getByRole("textbox", `在 #${older} 里说点什么`);
  await box.press("Escape");
  await expect(talk.getByRole("status", `正在回复 #${asked.seq}`)).toBeHidden();

  // Picked again and said: the server has it as a reply to that line.
  await talk.getByRole("button", `回复 #${asked.seq}`).click();
  await box.pressSequentially(`on it ${tok}`);
  await box.press("Enter");
  await expect.poll(() => lines(older).at(-1)!.text, { message: "said" }).toBe(`on it ${tok}`);
  expect(lines(older).at(-1)!.re).toBe(asked.seq);
  await expect(talk.getByRole("status", `正在回复 #${asked.seq}`)).toBeHidden();
  // And the page quotes the line it answers above it.
  await expect(talk.getByText(`↩ #${asked.seq} ${bot}: an older line`)).toBeVisible();

  // My bubble, the others' and Send read in every style, light and dark.
  for (const mode of ["dark", "light"]) {
    await browser.evaluate((m) => (localStorage.setItem("keepane-mode", m), null), mode);
    await browser.reload();
    await browser.locator("#nav-chat").click();
    await screen.getByRole("complementary", "频道").getByRole("button", `#${older}`).click();
    await expect(talk.getByText("an older line")).toBeVisible();
    await expect(browser.locator(".bubble-mine")).toHaveCount(1);
    await expect.poll(() => browser.evaluate((m) => document.documentElement.classList.contains(m), mode)).toBe(true);
    expect(await illegible(browser), mode).toEqual([]);
  }
  await browser.evaluate(() => (localStorage.removeItem("keepane-mode"), null));
});

test("in the tactile style a line's bubble swiped right is replied to; in any other, a swipe does nothing", async ({ app, screen, browser }) => {
  const asked = lines(older).filter((l) => l.kind === "say").at(-1)!;
  // A finger on the bubble, `dx` to the right of where it went down, as a
  // phone sends it: one touch event at a time.
  const touch = (type: string, dx: number) =>
    browser.evaluate(
      ([text, type, dx]) => {
        const el = [...document.querySelectorAll<HTMLElement>(".bubble")].find((b) => b.textContent!.includes(text as string))!;
        const r = el.getBoundingClientRect();
        const w = window as unknown as { x0?: number };
        if (type === "touchstart") w.x0 = r.left + 20;
        const at = [new Touch({ identifier: 1, target: el, clientX: w.x0! + (dx as number), clientY: r.top + r.height / 2 })];
        el.dispatchEvent(new TouchEvent(type as string, { bubbles: true, cancelable: true, touches: type === "touchend" ? [] : at, changedTouches: at }));
        return null;
      },
      ["an older line", type, dx],
    );
  const swipe = async (dx: number) => {
    await touch("touchstart", 0);
    for (let i = 1; i <= 6; i++) await touch("touchmove", (dx * i) / 6);
    await touch("touchend", dx);
  };
  const shifted = () => browser.evaluate(() => [...document.querySelectorAll<HTMLElement>(".bubble")].find((b) => b.textContent!.includes("an older line"))!.style.transform);
  await app.open(page(portOf(app.baseUrl)));
  await browser.evaluate(() => (localStorage.removeItem("keepane-style"), null));
  await browser.locator("#nav-chat").click();
  await screen.getByRole("complementary", "频道").getByRole("button", `#${older}`).click();
  const talk = screen.getByRole("region", `#${older}`);
  await expect(talk.getByText("an older line")).toBeVisible();
  const replying = talk.getByRole("status", `正在回复 #${asked.seq}`);

  // The default style: a swipe is only a swipe.
  await swipe(90);
  await expect(replying).toBeHidden();

  // Tactile: too short a swipe springs back; a long one replies.
  await browser.evaluate(() => (localStorage.setItem("keepane-style", "tactile"), null));
  await browser.reload();
  await expect(talk.getByText("an older line")).toBeVisible();
  await swipe(30);
  await expect(replying).toBeHidden();
  expect(await shifted(), "back in place").toBe("");
  await swipe(90);
  await expect(replying).toBeVisible();
  const box = talk.getByRole("textbox", `在 #${older} 里说点什么`);
  await box.press("Escape");
  await expect(replying).toBeHidden();
  // A line arriving mid-swipe draws the channel again: the swipe goes on.
  await touch("touchstart", 0);
  await touch("touchmove", 45);
  asPane(paneNumber(`work:${window}`), "chat-say", older, `meanwhile ${tok}`);
  await expect(talk.getByText(`meanwhile ${tok}`)).toBeVisible();
  await touch("touchmove", 90);
  await touch("touchend", 90);
  await expect(replying).toBeVisible();
  expect(await shifted(), "back in place").toBe("");
  await box.pressSequentially(`swiped ${tok}`);
  await box.press("Enter");
  await expect.poll(() => lines(older).at(-1)!.text, { message: "said" }).toBe(`swiped ${tok}`);
  expect(lines(older).at(-1)!.re).toBe(asked.seq);
  await browser.evaluate(() => (localStorage.removeItem("keepane-style"), null));
});

test("the channel picked last, on a board or a page, opens on a wide screen; gone, the first does", async ({ app, screen, browser }) => {
  // Picked elsewhere (a board in the terminal: `chat-pick`): not the one
  // said in last, so only the server's pick can open it.
  const idOf = (name: string) => (JSON.parse(kp("chat-list", "-J")) as { name: string; id: string }[]).find((c) => c.name === name)!.id;
  kp("chat-pick", older);
  await app.open(page(portOf(app.baseUrl)));
  await browser.locator("#nav-chat").click();
  const list = screen.getByRole("complementary", "频道");
  await expect(screen.getByRole("region", `#${older}`)).toBeVisible();
  await expect(screen.getByRole("region", `#${newer}`)).toBeHidden();

  // Picked on the page: the server has it, for every board and page.
  await list.getByRole("button", `#${newer}`).click();
  await expect(screen.getByRole("region", `#${newer}`)).toBeVisible();
  await expect.poll(() => kp("chat-pick").trim(), { message: "kept by the server" }).toBe(idOf(newer));

  // Picked elsewhere again, then the page again (it stays on the chat):
  // that one opens.
  kp("chat-pick", older);
  await browser.reload();
  await expect(screen.getByRole("region", `#${older}`)).toBeVisible();

  // That channel gone (on the server): the first opens, and is not kept.
  kp("chat-delete", older);
  older = "";
  await browser.reload();
  await expect(screen.getByRole("region", `#${newer}`)).toBeVisible();
  expect(kp("chat-pick").trim()).not.toBe(idOf(newer));
  await browser.locator("#nav-panes").click();
});