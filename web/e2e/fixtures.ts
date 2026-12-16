// What every browser test shares: `test` that fails on anything the page
// threw, and the few steps the tests repeat.
import { test as base } from "@e2e-dev/web";
import type { Browser } from "@e2e-dev/web";
import { expect, type Locator, type Screen } from "e2e";
import { STYLES } from "../src/pageStyles.ts";

/** `test` from the web engine, plus: nothing thrown by the page, reloads included. */
export const test = base.extend<{ pageErrors: void }>({
  pageErrors: async ({ browser }, use) => {
    await use();
    const url = await browser.url().catch(() => "about:blank");
    if (!url.startsWith("http")) return;
    const thrown = await browser.evaluate(() => JSON.parse(sessionStorage.getItem("e2e-errors") || "[]") as string[]);
    expect(thrown, "the page threw").toEqual([]);
  },
});

/**
 * That something stays true for `ms`: for what must NOT happen (nothing sent
 * while an input method composes). A wait for what must happen is `expect`.
 */
export async function stays(what: string, holds: () => boolean | Promise<boolean>, ms = 800): Promise<void> {
  const end = Date.now() + ms;
  for (;;) {
    expect(await holds(), what).toBe(true);
    if (Date.now() >= end) return;
    await new Promise((r) => setTimeout(r, 100));
  }
}

/**
 * A person's pace between two taps of one control: the page takes a second
 * tap within 250 ms as the first one bouncing (format.ts, bounced).
 */
export const pace = () => new Promise((r) => setTimeout(r, 300));

/** A menu's entry by its words. */
export const entry = (screen: Screen, name: string): Locator => screen.getByRole("menuitem", name);

/** The entries the open menu ticks (the one chosen of a few, in each group). */
export const ticked = (browser: Browser): Locator => browser.locator('[role="menuitem"]:has(svg.text-accent)');

/** No notice left at the top (one covers the pane's bar for a few seconds). */
export const noNotice = (browser: Browser) => expect(browser.locator('[data-slot="toast"]')).toHaveCount(0, { timeout: 10_000 });

/**
 * The dialog by its title. By name: a menu's popover is a dialog too, and
 * stays a moment while it fades out.
 */
export const dialog = (screen: Screen, name: string | RegExp): Locator => screen.getByRole("dialog", { name, visible: true });

/** The box under the screen. */
export const box = (browser: Browser): Locator => browser.locator("#text");

/** The text of the page as a person reads it. */
export const pageText = (browser: Browser): Promise<string> => browser.evaluate(() => document.body.innerText);

/**
 * A button of the box's row other than the box, the microphone and Send. On a
 * narrow screen these wait behind + (the tray above the box): opened first.
 */
export async function tool(browser: Browser, css: string): Promise<Locator> {
  await expect(box(browser)).toBeVisible();
  if ((await browser.locator("#tools").count()) > 0 && (await browser.locator("#tray").count()) === 0) {
    await browser.locator("#tools").click();
    await expect(browser.locator("#tray")).toBeVisible();
  }
  return browser.locator(css);
}

/** The row of keys under the box (Esc, Ctrl, arrows…): hidden until its
 *  button is pressed; shown, it stays so on this device. */
export async function showKeys(browser: Browser): Promise<void> {
  const toggle = await tool(browser, "#keys-toggle");
  await expect(toggle).toBeVisible();
  if ((await browser.locator("#keys").count()) === 0) await toggle.click();
  await expect(browser.locator("#keys")).toBeVisible();
}

/**
 * The contrast of each visible element `css` finds: its text colour against
 * its own fill (WCAG ratio, rounded to 2 places), with what it says. For text
 * that `illegible` does not look at (not a button, or hidden from readers).
 */
export const contrasts = (browser: Browser, css: string): Promise<{ text: string; ratio: number }[]> =>
  browser.evaluate((sel) => {
    const ink = document.createElement("canvas").getContext("2d", { willReadFrequently: true })!;
    const rgb = (c: string): number[] => {
      ink.clearRect(0, 0, 1, 1);
      ink.fillStyle = "#000";
      ink.fillStyle = c;
      ink.fillRect(0, 0, 1, 1);
      return [...ink.getImageData(0, 0, 1, 1).data.slice(0, 3)];
    };
    const lum = (c: number[]) => {
      const [r, g, b] = c.map((v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    return [...document.querySelectorAll<HTMLElement>(sel as string)]
      .filter((el) => el.getBoundingClientRect().width > 0)
      .map((el) => {
        const st = getComputedStyle(el);
        const [a, b] = [lum(rgb(st.color)), lum(rgb(st.backgroundColor))].sort((x, y) => y - x);
        return { text: el.textContent ?? "", ratio: Math.round(((a + 0.05) / (b + 0.05)) * 100) / 100 };
      });
  }, css);

/**
 * What cannot be read, in each of the page's styles: every visible button
 * and chat bubble with a fill of its own whose text (or icon) against that
 * fill is under 3:1 (WCAG, for controls). A fill not quite opaque is taken
 * over the page's background. Transitions and animations are held for the
 * look so that the colours read are the ones that stay. The style the page
 * had is put back. Empty when everything reads.
 */
export const illegible = (browser: Browser): Promise<string[]> =>
  browser.evaluate((styles) => {
    const ink = document.createElement("canvas").getContext("2d", { willReadFrequently: true })!;
    const rgba = (c: string): number[] => {
      ink.clearRect(0, 0, 1, 1);
      ink.fillStyle = "#000";
      ink.fillStyle = c;
      ink.fillRect(0, 0, 1, 1);
      const [r, g, b, a] = ink.getImageData(0, 0, 1, 1).data;
      return [r, g, b, a / 255];
    };
    const over = (top: number[], under: number[]) => top.slice(0, 3).map((v, i) => v * top[3] + under[i] * (1 - top[3]));
    const lum = (c: number[]) => {
      const [r, g, b] = c.map((v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const still = document.createElement("style");
    still.textContent = "*,*::before,*::after{transition:none!important;animation:none!important}";
    document.head.append(still);
    const was = document.documentElement.dataset.style;
    const out: string[] = [];
    for (const s of styles) {
      if (s === "default") delete document.documentElement.dataset.style;
      else document.documentElement.dataset.style = s;
      const page = rgba(getComputedStyle(document.documentElement).getPropertyValue("--background").trim());
      for (const el of document.querySelectorAll<HTMLElement>("button, .bubble")) {
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0 || el.closest("[hidden], [aria-hidden=true]")) continue;
        const st = getComputedStyle(el);
        const fill = rgba(st.backgroundColor);
        if (fill[3] < 0.5) continue;
        const bg = over(fill, page);
        const fg = over(rgba(st.color), bg);
        const [a, b] = [lum(fg), lum(bg)].sort((x, y) => y - x);
        const ratio = (a + 0.05) / (b + 0.05);
        if (ratio < 3) out.push(`${s}: ${el.id ? `#${el.id}` : el.className.toString().split(" ").slice(0, 2).join(".")} "${(el.getAttribute("aria-label") ?? el.textContent ?? "").trim().slice(0, 20)}" ${ratio.toFixed(2)}`);
      }
    }
    if (was === undefined) delete document.documentElement.dataset.style;
    else document.documentElement.dataset.style = was;
    still.remove();
    return out;
  }, STYLES as readonly string[]);