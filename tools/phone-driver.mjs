// `keepane web` on a phone, driven one step at a time: the tour recording
// (tests/demo_frames.rs, record_tour) sends a command per line on stdin and
// waits for "ok" (or "error ...") on stdout, taking a picture whenever the
// phone's screen should appear in the recording. An iPhone-sized, touch,
// twice-the-pixels page in the machine's Edge, as tools/phone-shot.mjs.
//
//   node phone-driver.mjs <edge.exe>
//
// Commands (JSON, one per line):
//   {"do":"open","url":"http://..."}   the page, until its pane list or its places show
//   {"do":"tap","name":"build"}         the pane named so (%build)
//   {"do":"type","text":"git log"}      into the box, as typed
//   {"do":"send"}                       the Send button (the text; again: Enter)
//   {"do":"wait","text":"..."}          until the pane's screen shows it
//   {"do":"back"}                       to the list
//   {"do":"chat"}                       the group chat button: its channels
//   {"do":"channel","name":"review"}    that channel (#review), its lines
//   {"do":"visit","url":"http://..."}  any page (a share's preview), loaded and settled
//   {"do":"goto","place":"shares"}      a place on the bottom bar (now, panes, chat, shares)
//   {"do":"press"}                      the microphone pressed (and held), until it records
//   {"do":"release"}                    let go, until what was heard is in
//   {"do":"shot","path":"p.png"}        a picture of the screen
//   {"do":"quit"}
//
// KEEPANE_PHONE_MIC: a WAV the browser hears as its microphone (Chromium's
// fake capture device), so the page's own recorder records it.
// KEEPANE_PHONE_LANG: the page's language (en when not set; zh-CN for Chinese).
import puppeteer from "puppeteer-core";
import readline from "node:readline";

const [edge] = process.argv.slice(2);
const args = ["--disable-gpu", `--lang=${process.env.KEEPANE_PHONE_LANG || "en"}`];
if (process.env.KEEPANE_PHONE_MIC) {
  args.push("--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", `--use-file-for-fake-audio-capture=${process.env.KEEPANE_PHONE_MIC}`);
}
const browser = await puppeteer.launch({ executablePath: edge, headless: true, args });
const page = await browser.newPage();
await page.emulate({
  viewport: { width: 390, height: 844, deviceScaleFactor: 2, isMobile: true, hasTouch: true },
  userAgent:
    "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
});
// The page's own look: dark unless KEEPANE_PHONE_MODE says light (the light
// recordings) or term (the terminal's theme).
await page.evaluateOnNewDocument((m) => (m ? localStorage.setItem("keepane-mode", m) : localStorage.removeItem("keepane-mode")), (process.env.KEEPANE_PHONE_MODE || "dark").replace("term", ""));
const settle = (ms) => new Promise((r) => setTimeout(r, ms));

async function run(c) {
  switch (c.do) {
    case "open":
      await page.goto(c.url, { waitUntil: "load" });
      // The page as it opens: its places (the pane list, or the newer page's bar).
      await page.waitForFunction(() => document.querySelectorAll("[data-pane], #nav-panes").length > 0, { timeout: 15000 });
      await settle(300);
      return;
    case "tap": {
      // The page opens on its first place ("now"): the panes are a place of
      // their own since 1.9.
      if (!(await page.$("[data-pane]")) && (await page.$("#nav-panes"))) {
        await page.click("#nav-panes");
        await page.waitForSelector("[data-pane]", { timeout: 15000 });
        await settle(300);
      }
      const hit = await page.evaluate((name) => {
        const b = document.querySelector(`[data-pane][data-name="${name}"]`);
        if (!b) return false;
        b.click();
        return true;
      }, c.name);
      if (!hit) throw new Error(`no pane %${c.name}`);
      await page.waitForFunction(() => document.getElementById("screen").textContent.trim().length > 0, { timeout: 15000 });
      await settle(400);
      return;
    }
    case "type":
      await page.focus("#text");
      await page.keyboard.type(c.text, { delay: 35 });
      return;
    case "send":
      // The page takes a second tap within a quarter second as the same one.
      await page.click("#send");
      await settle(400);
      return;
    case "wait":
      await page.waitForFunction((t) => document.getElementById("screen").textContent.includes(t), { timeout: 15000 }, c.text);
      await settle(200);
      return;
    case "back":
      await page.click("#back");
      await page.waitForFunction(() => document.querySelectorAll("[data-pane]").length > 0, { timeout: 15000 });
      return;
    case "chat":
      // Its own place on the bottom bar since 1.9 (the list's button before).
      await page.click((await page.$("#chat-toggle")) ? "#chat-toggle" : "#nav-chat");
      await page.waitForSelector('aside button[aria-label^="#"]', { timeout: 15000 });
      await settle(400);
      return;
    case "channel":
      await page.click(`aside button[aria-label="#${c.name}"]`);
      await page.waitForFunction(() => document.querySelectorAll('section[aria-label^="#"] ol > li').length >= 5, { timeout: 15000 });
      await settle(600);
      return;
    case "visit":
      // Any page (a share's preview), until it has loaded and settled.
      await page.goto(c.url, { waitUntil: "load" });
      await settle(c.ms || 800);
      return;
    case "goto":
      await page.click(`#nav-${c.place}`);
      await settle(700);
      return;
    case "press": {
      const mic = await page.waitForSelector("button[data-voice]", { timeout: 15000 });
      const b = await mic.boundingBox();
      await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
      await page.mouse.down();
      await page.waitForSelector('button[data-voice="rec"]', { timeout: 10000 });
      return;
    }
    case "release":
      await page.mouse.up();
      // Heard: the button idle again (it was "hearing").
      await page.waitForSelector('button[data-voice="idle"]', { timeout: 60000 });
      await settle(400);
      return;
    case "shot":
      await page.screenshot({ path: c.path });
      return;
    default:
      throw new Error(`unknown command ${c.do}`);
  }
}

const lines = readline.createInterface({ input: process.stdin });
for await (const line of lines) {
  if (!line.trim()) continue;
  const c = JSON.parse(line);
  if (c.do === "quit") break;
  try {
    await run(c);
    process.stdout.write("ok\n");
  } catch (e) {
    process.stdout.write(`error ${String(e.message || e).replace(/\n/g, " ")}\n`);
  }
}
lines.close();
await browser.close();
// Nothing else may keep node alive (stdin stays open until the recorder
// lets go of it).
process.exit(0);
