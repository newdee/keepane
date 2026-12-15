// One picture of `keepane web` as a phone shows it: an iPhone-sized, touch,
// twice-the-pixels page in the machine's Edge, taken once the page has
// something on it. Used by tools/make-phone-shots.ps1.
//
//   node phone-shot.mjs <edge.exe> <url> <out.png> <list|pane|pane-detail|chat|chat-at> [en|zh-CN]
//
// pane-detail: the pane with its command times on (the clock button).
// chat: the group chat's first channel, its latest lines; chat-at: the same
// with "@" typed, the list of members to name open over them.
import puppeteer from "puppeteer-core";

const [edge, url, out, view, lang = "en"] = process.argv.slice(2);
const browser = await puppeteer.launch({ executablePath: edge, headless: true, args: ["--disable-gpu", `--lang=${lang}`] });
try {
  const page = await browser.newPage();
  // The page picks its words by the phone's language.
  await page.evaluateOnNewDocument((l) => {
    Object.defineProperty(navigator, "language", { get: () => l });
  }, lang);
  await page.evaluateOnNewDocument((on) => localStorage.setItem("keepane-detail", on ? "1" : "0"), view === "pane-detail");
  const chat = view === "chat" || view === "chat-at";
  // The page in its own light or dark when KEEPANE_PHONE_MODE says; else in
  // the terminal's theme's colours, as it comes (the place is in the address:
  // `v=`).
  const mode = process.env.KEEPANE_PHONE_MODE;
  if (mode) await page.evaluateOnNewDocument((m) => localStorage.setItem("keepane-mode", m), mode);
  // The page's style (web/src/pageStyles.ts) when KEEPANE_PHONE_STYLE names one.
  const style = process.env.KEEPANE_PHONE_STYLE;
  if (style) await page.evaluateOnNewDocument((s) => localStorage.setItem("keepane-style", s), style);
  await page.emulate({
    viewport: { width: 390, height: 844, deviceScaleFactor: 2, isMobile: true, hasTouch: true },
    userAgent:
      "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
  });
  await page.goto(url, { waitUntil: "load" });
  if (chat) {
    // The first channel, opened; ready when its lines are there.
    const first = 'aside button[aria-label^="#"]';
    await page.waitForSelector(first, { timeout: 15000 });
    await page.click(first);
    await page.waitForFunction(() => document.querySelectorAll('section[aria-label^="#"] ol > li').length >= 5, { timeout: 15000 });
    if (view === "chat-at") {
      await page.focus('section[aria-label^="#"] textarea');
      await page.keyboard.type("@");
      await page.waitForSelector('[role="listbox"]', { timeout: 15000 });
    }
  }
  // Ready: the list has its panes, or the pane its text.
  if (!chat) try {
    await page.waitForFunction(
      (v) =>
        v === "list"
          ? document.querySelectorAll("[data-pane]").length > 0
          : v === "pane-detail"
            ? document.querySelectorAll(".stamp").length >= 2
            : document.getElementById("screen").textContent.trim().length > 0,
      { timeout: 15000 },
      view,
    );
  } catch (e) {
    console.error(JSON.stringify(await page.evaluate(() => ({ stamps: document.querySelectorAll('.stamp').length, detail: localStorage.getItem('keepane-detail'), mode: localStorage.getItem('keepane-mode'), screen: (document.getElementById('screen')?.textContent || '').slice(0, 400), body: document.body.innerText.slice(0, 300) }))));
    throw e;
  }
  await new Promise((r) => setTimeout(r, 700));
  const state = await page.evaluate(() => {
    const m = document.getElementById("main");
    // The list and the chat have no screen.
    if (!m || !document.getElementById("screen")) return { panes: document.querySelectorAll("[data-pane]").length };
    return { scrollTop: m.scrollTop, scrollHeight: m.scrollHeight, clientHeight: m.clientHeight, lines: document.getElementById("screen").textContent.split("\n").length };
  });
  console.log(JSON.stringify(state));
  await page.screenshot({ path: out });
} finally {
  await browser.close();
}
