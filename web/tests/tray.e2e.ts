// The box's row on a phone: the box, the microphone and Send only; the other
// buttons (sent before, upload, keys, message, full screen's) wait behind +,
// in a row above the box that goes when the box is typed in. With all of them
// beside it, the box was left a few characters wide. A wide page keeps them
// all in the box's row, no +.
import { expect } from "e2e";
import { box, test, tool } from "../e2e/fixtures.ts";
import { page, paneNumber, portOf } from "../e2e/keepane.ts";
import { phone } from "../e2e/phone.ts";
import type { Browser } from "@e2e-dev/web";

/** The box holds `n` characters on one line (set without an input event:
 *  nothing goes to the pane), then is left empty again. */
const holds = (browser: Browser, n: number) =>
  browser.evaluate((n) => {
    const t = document.querySelector<HTMLTextAreaElement>("#text")!;
    const was = t.value;
    t.value = "x".repeat(n);
    const one = t.scrollHeight <= t.clientHeight + 1;
    t.value = was;
    return one;
  }, n);

/** The buttons in the box's own row (the microphone, in a wrapper of its
 *  own, aside), by id or name. */
const rowButtons = (browser: Browser) =>
  browser.evaluate(() => {
    const row = document.querySelector("#text")!.closest("div.flex.items-end")!;
    return [...row.querySelectorAll(":scope > button")].map((b) => b.id || b.getAttribute("aria-label"));
  });

test("the box's row at its edges: 320 px, either side of 640 px, a phone on its side, a pane with no envelope", async ({ app, browser }) => {
  await app.open(page(portOf(app.baseUrl), paneNumber("work:0.1")));
  // The narrowest phone: still +, and 13 characters (2 before the + at 390).
  let finger = await phone(browser, { width: 320, height: 640 });
  await browser.reload();
  await expect(browser.locator("#tools")).toBeVisible();
  expect(await holds(browser, 13), "320: 13 on one line").toBe(true);
  expect(await browser.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "320: no sideways scroll").toBe(true);
  await finger.close();
  // 639 px: +; 640 px: every button in the row again.
  for (const [width, behind] of [[639, true], [640, false]] as const) {
    finger = await phone(browser, { width, height: 900 });
    await browser.reload();
    await expect(box(browser)).toBeVisible();
    await expect(browser.locator("#tools")).toHaveCount(behind ? 1 : 0);
    await expect(browser.locator("#keys-toggle")).toHaveCount(behind ? 0 : 1);
    await finger.close();
  }
  // A phone on its side (844 wide): one row, the box still the widest thing in it.
  finger = await phone(browser, { width: 844, height: 390 });
  await browser.reload();
  await expect(browser.locator("#tell")).toBeVisible();
  expect(await holds(browser, 30), "844: 30 on one line").toBe(true);
  await finger.close();
  // A pane that takes no messages: the tray has no envelope.
  await app.open(page(portOf(app.baseUrl), paneNumber("work:0.0")));
  finger = await phone(browser);
  await browser.reload();
  await finger.tap(browser.locator("#tools"));
  await expect(browser.locator("#tray #keys-toggle")).toBeVisible();
  await expect(browser.locator("#tell")).toHaveCount(0);
  await finger.close();
});

test("on a phone the box keeps its row: the other buttons wait behind +", async ({ app, browser }) => {
  const at = page(portOf(app.baseUrl), paneNumber("work:0.1"));
  // Wide: every button beside the box, as before; no +.
  await app.open(at);
  await browser.reload();
  await expect(box(browser)).toBeVisible();
  await expect(browser.locator("#keys-toggle")).toBeVisible();
  await expect(browser.locator("#tell")).toBeVisible();
  await expect(browser.locator("#tools")).toHaveCount(0);
  expect(await holds(browser, 20)).toBe(true);

  // What the box holds on one line at each width (16 px type, which a phone
  // does not zoom into; 44 px buttons): before, at 390, it held 2.
  for (const [width, fits] of [[360, 17], [390, 20], [430, 25]]) {
    const finger = await phone(browser, { width, height: 844 });
    await browser.reload();
    await expect(box(browser)).toBeVisible();
    // The row: +, the box, the microphone, Send.
    await expect(browser.locator("#tools")).toBeVisible();
    await expect(browser.locator("#tray")).toHaveCount(0);
    await expect(browser.locator("#keys-toggle")).toHaveCount(0);
    expect(await browser.evaluate(() => document.querySelector("#tools")!.hasAttribute("aria-controls")), "no row named while shut").toBe(false);
    expect(await rowButtons(browser), `${width}: the row`).toEqual(["tools", "send"]);
    await expect(browser.locator("[data-voice]")).toBeVisible();
    expect(await holds(browser, fits), `${width}: ${fits} characters on one line`).toBe(true);
    // + opens the tray above the box; the box keeps its width.
    await finger.tap(browser.locator("#tools"));
    await expect(browser.locator("#tray")).toBeVisible();
    await expect(browser.locator("#tools")).toHaveAttribute("aria-expanded", "true");
    // It names the row it opens only while that row is there.
    await expect(browser.locator("#tools")).toHaveAttribute("aria-controls", "tray");
    for (const id of ["#keys-toggle", "#tell", "#upload"]) await expect(browser.locator(`#tray ${id}`)).toBeVisible();
    expect(await holds(browser, fits)).toBe(true);
    // Typing: the tray goes; on a touch screen the keys come, More keys with them.
    await finger.tap(box(browser));
    await expect(browser.locator("#tray")).toHaveCount(0);
    await expect(browser.locator("#keys")).toBeVisible();
    await expect(browser.locator("#keys #more-keys")).toBeVisible();
    expect(await holds(browser, fits), `${width}: typing, still ${fits} on one line`).toBe(true);
    // The message switch on: + says so while the tray is shut.
    await finger.tap(await tool(browser, "#tell"));
    await expect(browser.locator("#tell")).toHaveAttribute("aria-pressed", "true");
    await finger.tap(browser.locator("#tools"));
    await expect(browser.locator("#tray")).toHaveCount(0);
    await expect(browser.locator("#tools")).toHaveAttribute("aria-expanded", "false");
    expect(await browser.evaluate(() => document.querySelector("#tools")!.classList.contains("button--secondary")), "+ marked").toBe(true);
    await finger.tap(await tool(browser, "#tell"));
    await expect(browser.locator("#tell")).toHaveAttribute("aria-pressed", "false");
    // + again shuts the tray (it stays open across its buttons).
    await finger.tap(browser.locator("#tools"));
    await expect(browser.locator("#tray")).toHaveCount(0);
    // Full screen: its buttons behind + too; the box still roomy.
    await finger.tap(browser.locator("#fullscreen"));
    await expect(browser.locator("#fullscreen-exit")).toHaveCount(0);
    expect(await holds(browser, fits), `${width}: full screen, ${fits} on one line`).toBe(true);
    await finger.tap(await tool(browser, "#fullscreen-exit"));
    await expect(browser.locator("#fullscreen")).toBeVisible();
    await finger.close();
  }
});
