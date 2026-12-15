// The page on a desktop, each step checked against keepane itself (its CLI);
// a read-only page; a phone's list and Back.
import { expect } from "e2e";
import { dialog, box, entry, illegible, pace, pageText, test } from "../e2e/fixtures.ts";
import { capture, kp, page, paneNumber, portOf, token, withOption } from "../e2e/keepane.ts";
import { phone } from "../e2e/phone.ts";
import type { Browser } from "@e2e-dev/web";

const B = () => `%${paneNumber("work:0.1")}`;
const lines = () => capture(B()).split("\n").map((l) => l.trim());
const header = (browser: Browser, where: string) =>
  expect.poll(() => browser.evaluate((w) => [...document.querySelectorAll("button")].some((b) => b.textContent!.includes(w) && !b.closest("[data-pane]")), where));

test("desktop: send, menus, themes, rename, switch, fold, history, inbox, done", async ({ app, browser, screen }) => {
  await browser.addInitScript(() => {
    if (localStorage.getItem("keepane-mode") === null) localStorage.setItem("keepane-mode", "light");
    // These steps are about the box that types on Enter.
    if (localStorage.getItem("keepane-input") === null) localStorage.setItem("keepane-input", JSON.stringify("type"));
  });
  await browser.setViewport({ width: 1440, height: 900 });
  await app.open(page(portOf(app.baseUrl), paneNumber("work:0.1")));
  await expect(browser.locator("pre.term")).toContainText("PS ");

  // Enter sends the text; Enter again, the box empty, is the Enter.
  const mark = `hello-web-${Date.now() % 100000}`;
  await box(browser).pressSequentially(`echo ${mark}`);
  await browser.keyboard.press("Enter");
  await expect.poll(() => capture(B())).toContain(`echo ${mark}`);
  expect(lines()).not.toContain(mark);
  await browser.keyboard.press("Enter");
  await expect.poll(lines, { message: "Enter again runs it" }).toContain(mark);
  await expect.poll(() => browser.evaluate((m) => document.querySelector("pre.term")!.textContent!.split("\n").some((l) => l.trim() === m), mark)).toBe(true);
  const prompts = () => capture(B()).split("\n").filter((l) => l.startsWith("PS ")).length;
  const before = prompts();
  await browser.locator("#send").tap();
  await expect.poll(prompts, { message: "Send with the box empty is Enter" }).toBeGreaterThan(before);

  // ⋯: the inbox.
  await screen.getByRole("button", "更多").tap();
  await entry(screen, "收件箱").tap();
  await expect(dialog(screen, /收件箱/)).toBeVisible();
  await browser.keyboard.press("Escape");
  await expect(dialog(screen, /收件箱/)).toHaveCount(0);

  // Appearance: dark; the terminal's theme, on the computer too, and back.
  await screen.getByRole("button", "外观").tap();
  await entry(screen, "夜间").tap();
  await expect.poll(() => browser.evaluate(() => document.documentElement.classList.contains("dark") && localStorage.getItem("keepane-mode") === "dark")).toBe(true);
  // The page's background, and the terminal's.
  const pageBg = () => browser.evaluate(() => getComputedStyle(document.getElementById("root")!.firstElementChild!).backgroundColor);
  const termBg = () => browser.evaluate(() => getComputedStyle(document.querySelector("pre.term")!.parentElement!).backgroundColor);
  // The terminal's theme: the page wears its colours, light or dark as it is.
  await screen.getByRole("button", "外观").tap();
  await entry(screen, "跟随终端主题").tap();
  await expect.poll(() => browser.evaluate(() => localStorage.getItem("keepane-mode"))).toBe(null);
  await withOption("theme", undefined, async () => {
    // The terminal's themes: a sheet of their own (1.14.0), open while
    // one after another is picked.
    await screen.getByRole("button", "外观").tap();
    await screen.getByRole("menuitem", { name: /^终端主题：/ }).tap();
    const sheet = dialog(screen, /^终端主题/);
    const pick = (name: string) => sheet.getByRole("button", { name: new RegExp(`^${name}$`) }).tap();
    await pick("Tokyo Day");
    await expect.poll(() => kp("show", "-gv", "theme").trim()).toBe("tokyo-day");
    await expect.poll(() => browser.evaluate(() => getComputedStyle(document.querySelector("pre.term")!.parentElement!).backgroundColor)).toBe("rgb(225, 226, 231)");
    await pick("Tokyo Night");
    await expect.poll(() => kp("show", "-gv", "theme").trim()).toBe("tokyo-night");
    await pick("Paper");
    await expect.poll(() => kp("show", "-gv", "theme").trim()).toBe("paper");
    await expect.poll(termBg).toBe("rgb(240, 231, 210)");
    // Following the terminal: the page's background is the terminal's, light.
    await expect.poll(pageBg).toBe("rgb(240, 231, 210)");
    await expect.poll(() => browser.evaluate(() => document.documentElement.classList.contains("light"))).toBe(true);
    await pick("Paper Dark");
    await expect.poll(() => kp("show", "-gv", "theme").trim()).toBe("paper-dark");
    await expect.poll(termBg).toBe("rgb(23, 23, 22)");
    await expect.poll(pageBg).toBe("rgb(23, 23, 22)");
    await expect.poll(() => browser.evaluate(() => document.documentElement.classList.contains("dark"))).toBe(true);
    await browser.keyboard.press("Escape");
    await expect(sheet).toHaveCount(0);
  });
  // Dark of its own again: no longer the terminal's background.
  await screen.getByRole("button", "外观").tap();
  await entry(screen, "夜间").tap();
  await expect.poll(() => browser.evaluate(() => localStorage.getItem("keepane-mode"))).toBe("dark");
  await expect.poll(pageBg).not.toBe("rgb(23, 23, 22)");

  // The page's style: apart from its colours, which stay as they are in
  // every style; kept on this device; the default sets nothing.
  const colours = () =>
    browser.evaluate(() => {
      const s = getComputedStyle(document.documentElement);
      return ["--background", "--foreground", "--accent", "--surface"].map((v) => s.getPropertyValue(v).trim()).join(" ");
    });
  const style = () => browser.evaluate(() => [document.documentElement.dataset.style ?? null, localStorage.getItem("keepane-style")]);
  // A pane's screen is the terminal's whatever the style.
  const termFont = () => browser.evaluate(() => getComputedStyle(document.querySelector("pre.term")!).fontFamily);
  const plain = await colours();
  const plainTerm = await termFont();
  for (const [label, name] of [
    ["液态玻璃", "glass"],
    ["手绘", "sketch"],
    ["终端", "tui"],
    ["柔光浮雕", "soft"],
  ]) {
    await screen.getByRole("button", "外观").tap();
    await screen.getByRole("menuitem", { name: new RegExp(`^${label}$`) }).tap();
    await expect.poll(style).toEqual([name, name]);
    expect(await colours(), `${name} keeps the colours`).toBe(plain);
    expect(await termFont(), `${name} keeps the terminal's font`).toBe(plainTerm);
  }
  await browser.reload();
  await expect.poll(style, { message: "kept across a reload" }).toEqual(["soft", "soft"]);
  await screen.getByRole("button", "外观").tap();
  await screen.getByRole("menuitem", { name: /^默认$/ }).tap();
  await expect.poll(style).toEqual([null, null]);
  // Every style, dark and light: what has a fill of its own (Send, the
  // pane's buttons) reads on it.
  expect(await illegible(browser), "dark").toEqual([]);
  await screen.getByRole("button", "外观").tap();
  await entry(screen, "日间").tap();
  await expect.poll(() => browser.evaluate(() => document.documentElement.classList.contains("light"))).toBe(true);
  expect(await illegible(browser), "light").toEqual([]);
  await screen.getByRole("button", "外观").tap();
  await entry(screen, "夜间").tap();
  await expect.poll(() => browser.evaluate(() => document.documentElement.classList.contains("dark"))).toBe(true);

  // Rename the window logs (the menu of a pane in it).
  await browser.locator(`[data-pane="%${paneNumber("work:1")}"]`).secondaryTap();
  await entry(screen, "重命名所在窗口").tap();
  const name = dialog(screen, "重命名窗口").getByRole("textbox");
  await name.fill("logs2");
  await name.press("Enter");
  try {
    await expect.poll(() => kp("list-windows", "-t", "work")).toContain("logs2");
  } finally {
    kp("rename-window", "-t", "work:1", "logs");
  }

  // Rename this pane (⋯): a name keepane does not take says why and
  // changes nothing; empty takes the name away.
  const named = () => kp("display", "-p", "-t", B(), "#{pane_name}").trim();
  try {
    await screen.getByRole("button", "更多").tap();
    await entry(screen, "重命名这个 pane").tap();
    let box2 = dialog(screen, "重命名 pane").getByRole("textbox");
    await box2.fill("not a name");
    await box2.press("Enter");
    await expect.poll(() => pageText(browser)).toContain("bad pane name");
    expect(named()).toBe("builder");
    await screen.getByRole("button", "更多").tap();
    await entry(screen, "重命名这个 pane").tap();
    box2 = dialog(screen, "重命名 pane").getByRole("textbox");
    await box2.fill("");
    await box2.press("Enter");
    await expect.poll(named, { message: "empty takes the name away" }).toBe("");
  } finally {
    kp("rename-pane", "-t", B(), "builder");
  }

  // The switcher: to notes' pane.
  await browser.locator('button:has-text("work:0.1")').tap();
  await dialog(screen, "切换到 pane").getByRole("button", { name: /notes:0\.0/ }).tap();
  await header(browser, "notes:0.0").toBe(true);

  // Fold the session work, and unfold it.
  const work = browser.locator("button[aria-expanded]").filter({ hasText: "work" }).first();
  await work.tap();
  const windows = kp("list-windows", "-t", "work").trim().split("\n").length;
  await expect.poll(() => pageText(browser)).toContain(`${windows} 个窗口`);
  await expect(browser.locator('[data-pane][data-name="builder"]')).toHaveCount(0);
  await pace();
  await work.tap();
  await expect(browser.locator('[data-pane][data-name="builder"]')).toHaveCount(1);

  // History: what was sent is there to pick again.
  await browser.locator('[data-pane][data-name="builder"]').tap();
  await header(browser, "work:0.1").toBe(true);
  await screen.getByRole("button", "发过的命令").tap();
  await expect(dialog(screen, "发过的命令").getByRole("button", { name: new RegExp(`echo ${mark}`) })).toBeVisible();
  await browser.keyboard.press("Escape");
  await expect(dialog(screen, "发过的命令")).toHaveCount(0);

  // An agent pane that never said it is free: its messages wait in its inbox.
  // (A shell at its prompt put in ai: no agent there, as its card's dot says.)
  kp("set-work-mode", "-t", "notes:0.0", "ai");
  await expect(screen.getByRole("button", { name: /没有 agent/ })).toBeVisible();
  const [one, two] = [`waiting-one-${token()}`, `waiting-two-${token()}`];
  try {
    kp("send-message", "--to", "notes:0.0", one);
    kp("send-message", "--to", "notes:0.0", two);
    await expect.poll(() => pageText(browser)).toContain("排队 2");
    await browser.locator(`[data-pane="%${paneNumber("notes:0.0")}"] .chip`).filter({ hasText: "排队" }).tap();
    const inbox = dialog(screen, /收件箱/);
    await expect(inbox).toContainText(two);
    await inbox.getByRole("button", "删除").first().tap();
    await expect.poll(() => kp("list-messages", "-t", "notes:0.0"), { message: "delete takes the first away" }).not.toContain(one);
    await inbox.getByRole("button", "撤销").tap();
    await expect.poll(() => kp("list-messages", "-t", "notes:0.0"), { message: "undo brings it back" }).toContain(one);
    await browser.keyboard.press("Escape");
  } finally {
    // Nothing left waiting for the next test.
    for (const [, id] of kp("list-messages", "-t", "notes:0.0").matchAll(/#(\d+)/g)) kp("drop-message", id);
    kp("set-work-mode", "-t", "notes:0.0", "normal");
  }

  // A pane done: the banner.
  await withOption("done-after", "0", async () => {
    kp("send-keys", "-t", B(), "Start-Sleep -Milliseconds 300; Write-Output done-check", "Enter");
    await expect.poll(() => browser.evaluate(() => [...document.querySelectorAll("button.drop-in")].some((b) => b.textContent!.length > 0)), { timeout: 15_000 }).toBe(true);
  });
});

test("desktop: the list's border drags it wider or narrower, kept on reload, double-click gives its width back", async ({ app, browser, screen }) => {
  await browser.setViewport({ width: 1440, height: 900 });
  await app.open(page(portOf(app.baseUrl), paneNumber("work:0.1")));
  await expect(browser.locator("pre.term")).toContainText("PS ");
  const divider = browser.locator('[data-divider="list"]');
  const width = () => browser.evaluate(() => Math.round(document.querySelector('[data-divider="list"]')!.previousElementSibling!.getBoundingClientRect().width));
  const termLeft = () => browser.evaluate(() => Math.round(document.querySelector("pre.term")!.getBoundingClientRect().left));
  const kept = () => browser.evaluate(() => localStorage.getItem("keepane-w-list"));
  try {
    // Its own width at this size (xl: 380 px), nothing kept; the separator says so.
    expect(await width()).toBe(380);
    const said = () => browser.evaluate(() => document.querySelector('[data-divider="list"]')!.getAttribute("aria-valuenow"));
    await expect.poll(said).toBe("380");
    expect(await kept()).toBeNull();
    const left0 = await termLeft();
    // Dragged 120 px right: the list is 120 px wider, the terminal 120 px
    // further right, and the width kept.
    const b = (await divider.boundingBox())!;
    const x = b.x + b.width / 2;
    const y = b.y + b.height / 2;
    await browser.mouse.move(x, y);
    await browser.mouse.down();
    for (const dx of [30, 60, 90, 120]) await browser.mouse.move(x + dx, y);
    await browser.mouse.up();
    await expect.poll(width).toBe(500);
    await expect.poll(termLeft).toBe(left0 + 120);
    await expect.poll(said).toBe("500");
    expect(await kept()).toBe("500");
    // Kept across a reload.
    await browser.reload();
    await expect(browser.locator("pre.term")).toContainText("PS ");
    await expect.poll(width).toBe(500);
    // The keys: an arrow is 16 px, with Shift 64.
    await divider.focus();
    await browser.keyboard.press("ArrowLeft");
    await expect.poll(width).toBe(484);
    await browser.keyboard.press("Shift+ArrowLeft");
    await expect.poll(width).toBe(420);
    // Never narrower than its least (240 px), however far it is dragged.
    const c = (await divider.boundingBox())!;
    await browser.mouse.move(c.x + c.width / 2, y);
    await browser.mouse.down();
    for (const dx of [100, 300, 600]) await browser.mouse.move(c.x - dx, y);
    await browser.mouse.up();
    await expect.poll(width).toBe(240);
    // A double click: its own width back, nothing kept.
    await divider.doubleTap();
    await expect.poll(width).toBe(380);
    expect(await kept()).toBeNull();
    await expect.poll(termLeft).toBe(left0);
    // A width kept wrong (written by hand, an old page): not a number or
    // not more than 0 is no width; too wide is held to its widest.
    for (const [stored, drawn] of [["abc", 380], ["-5", 380], ["99999", 640]] as const) {
      await browser.evaluate((v) => (localStorage.setItem("keepane-w-list", v), null), stored);
      await browser.reload();
      await expect(browser.locator("pre.term")).toContainText("PS ");
      await expect.poll(width, { message: `kept ${stored}` }).toBe(drawn);
    }
    await browser.evaluate(() => (localStorage.removeItem("keepane-w-list"), null));
    await browser.reload();
    await expect(browser.locator("pre.term")).toContainText("PS ");
    // Fitted to this screen, the pane follows the room it has: the list
    // made wider, the pane has fewer columns on the server; its own width
    // back, the columns it had; fit off, its own size again.
    const cols = () => Number(kp("display-message", "-p", "-t", B(), "#{pane_width}").trim());
    const own = cols();
    await browser.locator("#view").click();
    await entry(screen, "适配这块屏幕").click();
    await expect.poll(cols, { message: "fitted" }).not.toBe(own);
    const fitted = cols();
    await divider.focus();
    await browser.keyboard.press("Shift+ArrowRight");
    await browser.keyboard.press("Shift+ArrowRight");
    await expect.poll(cols, { message: "fewer columns, the list wider" }).toBeLessThan(fitted);
    await browser.keyboard.press("Enter");
    await expect.poll(cols, { message: "the columns it had" }).toBe(fitted);
    await browser.locator("#view").click();
    await entry(screen, "适配这块屏幕").click();
    await expect.poll(cols, { message: "its own size again" }).toBe(own);
  } finally {
    await browser.evaluate(() => (localStorage.removeItem("keepane-w-list"), null));
  }
});

test("read-only: nothing to type into, nothing to change", async ({ app, browser }) => {
  const port = portOf(app.baseUrl);
  kp("web", "stop");
  try {
    kp("web", "-r", "-b", "127.0.0.1", "-p", port);
    await browser.setViewport({ width: 1440, height: 900 });
    await app.open(page(port, paneNumber("work:0.1")));
    await expect(browser.locator("#screen")).toContainText("PS ");
    await expect(box(browser)).toHaveCount(0);
    await expect(browser.locator('button[aria-label="更多"]')).toHaveCount(0);
    await expect(browser.locator('button[aria-label="重命名"]')).toHaveCount(0);
    await expect.poll(() => pageText(browser)).toContain("只读");
  } finally {
    kp("web", "stop");
    kp("web", "-b", "127.0.0.1", "-p", port);
  }
});

test("phone: a card opens its pane, Back the list", async ({ app, browser, screen }) => {
  await browser.addInitScript(() => localStorage.getItem("keepane-mode") === null && localStorage.setItem("keepane-mode", "dark"));
  await app.open(page(portOf(app.baseUrl)));
  const finger = await phone(browser);
  await expect.poll(() => pageText(browser)).toContain("builder");
  await finger.tap(browser.locator('[data-pane][data-name="builder"]'));
  await expect(browser.locator("pre.term")).toBeVisible();
  await expect(browser.locator("[data-pane]")).toHaveCount(0);
  await expect(browser.locator("#tabs")).toHaveCount(0);
  await finger.tap(screen.getByRole("button", "返回"));
  await expect(browser.locator('[data-pane][data-name="builder"]')).toBeVisible();
  await expect(browser.locator("pre.term")).toHaveCount(0);
  await expect(browser.locator("#tabs")).toBeVisible();
  // A 320-pixel screen holds the list's head and the tabs with no sideways
  // scroll, the settings in view.
  await browser.setViewport({ width: 320, height: 640 });
  await expect.poll(() => browser.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await expect.poll(() => browser.evaluate(() => document.getElementById("settings")!.getBoundingClientRect().right <= innerWidth)).toBe(true);
  await finger.close();
});
