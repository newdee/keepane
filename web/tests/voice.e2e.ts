// Speaking instead of typing: with speech to text on the server (here a
// stand-in for CrispASR, tests/fixtures/fake-asr.mjs, named by web-asr-bin),
// the chat box and the pane's box have a microphone; what is said comes
// back as words in the box. The page records on its own where it may (this
// machine), else the phone's recorder gives a sound file; either way the
// server gets 16 kHz mono WAV. What the server was sent is read from the
// stand-in's own record, never from the page.
import fs from "node:fs";
import path from "node:path";
import { expect } from "e2e";
import { afterEach } from "@e2e-dev/web";
import { test } from "../e2e/fixtures.ts";
import { DIR, kp, page, paneNumber, portOf, token, withOption } from "../e2e/keepane.ts";
import { phone } from "../e2e/phone.ts";

const FAKE = path.resolve("tests/fixtures/fake-asr.mjs");
type Heard = { language: string | null; rate: number; channels: number; bits: number; seconds: number };

let dir = "";
let channel = "";

/** The stand-in, as a program web-asr-bin can name, and a model file. */
function standIn() {
  dir = path.join(DIR, `asr-${token()}`);
  fs.mkdirSync(dir, { recursive: true });
  const model = path.join(dir, "model.gguf");
  fs.writeFileSync(model, "not a model");
  let bin: string;
  if (process.platform === "win32") {
    bin = path.join(dir, "crispasr.cmd");
    fs.writeFileSync(bin, `@node "${FAKE}" %*\r\n`);
  } else {
    bin = path.join(dir, "crispasr");
    fs.writeFileSync(bin, `#!/bin/sh\nexec node "${FAKE}" "$@"\n`, { mode: 0o755 });
  }
  return { bin, model };
}
const heard = (): Heard[] =>
  fs.existsSync(path.join(dir, "requests.jsonl"))
    ? fs.readFileSync(path.join(dir, "requests.jsonl"), "utf8").trim().split("\n").filter(Boolean).map((l) => JSON.parse(l))
    : [];

/** A WAV of `seconds` of a tone at `rate`, `channels` (not what the server takes). */
function toneWav(file: string, seconds: number, rate: number, channels: number) {
  const n = Math.round(seconds * rate);
  const data = n * channels * 2;
  const b = Buffer.alloc(44 + data);
  b.write("RIFF", 0);
  b.writeUInt32LE(36 + data, 4);
  b.write("WAVEfmt ", 8);
  b.writeUInt32LE(16, 16);
  b.writeUInt16LE(1, 20);
  b.writeUInt16LE(channels, 22);
  b.writeUInt32LE(rate, 24);
  b.writeUInt32LE(rate * channels * 2, 28);
  b.writeUInt16LE(channels * 2, 32);
  b.writeUInt16LE(16, 34);
  b.write("data", 36);
  b.writeUInt32LE(data, 40);
  for (let i = 0; i < n; i++) for (let c = 0; c < channels; c++) b.writeInt16LE(Math.round(Math.sin((i / rate) * 2 * Math.PI * 440) * 8000), 44 + (i * channels + c) * 2);
  fs.writeFileSync(file, b);
}

afterEach(() => {
  if (channel) kp("chat-delete", channel);
  channel = "";
  if (!dir) return;
  // The stand-in keepane started (it would run ten idle minutes): ended,
  // keepane starts another when asked next.
  const pid = path.join(dir, "fake-asr.pid");
  if (fs.existsSync(pid)) {
    try {
      process.kill(Number(fs.readFileSync(pid, "utf8")));
    } catch {
      // Ended already.
    }
  }
  fs.rmSync(dir, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
});

test("said into the chat box's microphone, it comes back as words in the box", async ({ app, screen, browser }) => {
  const { bin, model } = standIn();
  channel = `voice-${token()}`;
  kp("chat-new", channel);
  await withOption("web-asr-bin", bin, () =>
    withOption("web-asr-model", model, async () => {
      await app.open(page(portOf(app.baseUrl)));
      await browser.locator("#nav-chat").click();
      await screen.getByRole("complementary", "频道").getByRole("button", `#${channel}`).click();
      const talk = screen.getByRole("region", `#${channel}`);
      const box = talk.getByRole("textbox", `在 #${channel} 里说点什么`);
      await box.fill("ok");
      // The page records on its own here (this machine may use the microphone).
      const mic = browser.locator(`section[aria-label="#${channel}"] [data-voice]`);
      await expect(mic).toHaveAttribute("aria-label", "说话输入");
      await mic.click();
      await expect(mic).toHaveAttribute("data-voice", "rec");
      await expect(mic).toHaveAttribute("aria-label", /（[1-9]\d* 秒）/);
      await mic.click();
      await expect(box).toHaveValue(/^ok heard \d+\.\d s in zh$/);
      await expect(mic).toHaveAttribute("data-voice", "idle");
      // What the server was sent: one recording, as it takes them, in the
      // page's language, about as long as it recorded.
      const got = heard();
      expect(got.length).toBe(1);
      expect([got[0].rate, got[0].channels, got[0].bits, got[0].language]).toEqual([16000, 1, 16, "zh"]);
      expect(got[0].seconds).toBeGreaterThan(0.8);
      expect(got[0].seconds).toBeLessThan(10);
      // Nothing said into the channel until it is sent.
      expect(kp("chat-read", channel, "--all", "-J")).not.toContain("heard");
    }),
  );
  await browser.locator("#nav-panes").click();
});

test("where the page may not record, the phone's recorder gives the sound; not installed, the microphone says how", async ({ app, browser }) => {
  const { bin, model } = standIn();
  const n = paneNumber("work:0.1");
  const sound = path.join(dir, "memo.wav");
  // As a phone's recorder makes one: 44.1 kHz stereo, 0.6 s.
  toneWav(sound, 0.6, 44100, 2);
  await withOption("web-asr-bin", bin, () =>
    withOption("web-asr-model", model, async () => {
      await app.open(page(portOf(app.baseUrl), n));
      // As on http over the network: the microphone is not the page's to use.
      await browser.evaluate(() => {
        Object.defineProperty(window, "isSecureContext", { value: false });
        return null;
      });
      const mic = browser.locator("[data-voice]");
      await mic.click();
      await expect(mic).toHaveAttribute("data-voice", "idle");
      expect(heard().length).toBe(0);
      await browser.locator("[data-voice-file]").setInputFiles([sound]);
      await expect(browser.locator("#text")).toHaveValue(/heard 0\.6 s in zh/);
      const got = heard();
      expect(got.length).toBe(1);
      expect([got[0].rate, got[0].channels, got[0].bits]).toEqual([16000, 1, 16]);
      expect(Math.abs(got[0].seconds - 0.6)).toBeLessThan(0.05);
      // The box back as it was (live: the pane's line too).
      await browser.locator("#text").fill("");
    }),
  );
  // No program there: the microphone is there, and says how to install it.
  const mic = browser.locator("[data-voice]");
  await withOption("web-asr-bin", path.join(dir, "missing"), async () => {
    await browser.reload();
    await expect(browser.locator("#text")).toBeVisible();
    await expect(mic).toHaveAttribute("data-voice", "off");
    await expect(mic).toHaveAttribute("aria-label", "说话输入（还没装）");
    await mic.click();
    // Said beside the microphone, which stays free to press again.
    const help = browser.locator("[data-voice-help]");
    await expect(help).toContainText("语音还没装");
    await expect(help).toContainText("keepane web voice");
    expect(heard().length).toBe(1);
  });
  // Installed meanwhile: the next press asks again and finds it, no reload.
  await withOption("web-asr-bin", bin, () =>
    withOption("web-asr-model", model, async () => {
      await mic.click();
      await expect(mic).toHaveAttribute("data-voice", "idle");
      await expect(mic).toHaveAttribute("aria-label", "说话输入");
      await expect(browser.locator("[data-voice-help]")).toHaveCount(0);
    }),
  );
});

test("a pane left while its microphone opens lets the microphone go, recording nothing", async ({ app, browser }) => {
  const { bin, model } = standIn();
  const n = paneNumber("work:0.1");
  await withOption("web-asr-bin", bin, () =>
    withOption("web-asr-model", model, async () => {
      await app.open(page(portOf(app.baseUrl), n));
      const mic = browser.locator("[data-voice]");
      await expect(mic).toHaveAttribute("data-voice", "idle");
      // The microphone takes its time to open (as while its permission is
      // asked); what it gives and every recording begun are kept to look at.
      await browser.evaluate(() => {
        const w = window as unknown as { kpStreams: MediaStream[]; kpStarts: number };
        w.kpStreams = [];
        w.kpStarts = 0;
        const open = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
        navigator.mediaDevices.getUserMedia = async (c) => {
          const s = await open(c);
          w.kpStreams.push(s);
          await new Promise((r) => setTimeout(r, 1500));
          return s;
        };
        const start = MediaRecorder.prototype.start;
        MediaRecorder.prototype.start = function (this: MediaRecorder, ...a: [number?]) {
          w.kpStarts++;
          return start.apply(this, a);
        };
        return null;
      });
      await mic.click();
      await expect(mic).toHaveAttribute("data-voice", "opening");
      // Another place: the pane, its box and its microphone are gone.
      await browser.locator("#nav-chat").click();
      await expect(browser.locator("#text")).toHaveCount(0);
      // Once it opens: let go at once, nothing recorded, nothing sent.
      await expect
        .poll(() => browser.evaluate(() => (window as unknown as { kpStreams: MediaStream[] }).kpStreams.flatMap((s) => s.getTracks().map((t) => t.readyState)).join(",")))
        .toBe("ended");
      expect(await browser.evaluate(() => (window as unknown as { kpStarts: number }).kpStarts)).toBe(0);
      expect(heard().length).toBe(0);
    }),
  );
  await browser.locator("#nav-panes").click();
});
/** The middle of the microphone, for a pointer kept down on it. */
async function middleOf(mic: { boundingBox(): Promise<{ x: number; y: number; width: number; height: number } | null> }) {
  const b = await mic.boundingBox();
  if (!b) throw new Error("no microphone to hold");
  return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
}

test("held, the microphone records until let go; slid off, or let go at once, nothing is sent", async ({ app, browser }) => {
  const { bin, model } = standIn();
  const n = paneNumber("work:0.1");
  await withOption("web-asr-bin", bin, () =>
    withOption("web-asr-model", model, async () => {
      await app.open(page(portOf(app.baseUrl), n));
      const mic = browser.locator("[data-voice]");
      const hint = browser.locator("[data-voice-hint]");
      // Read once it is there (a box is read at once, not waited for).
      await expect(mic).toHaveAttribute("data-voice", "idle");
      const at = await middleOf(mic);
      // Held: the hint says how it ends; let go, the words come.
      await browser.mouse.move(at.x, at.y);
      await browser.mouse.down();
      await expect(mic).toHaveAttribute("data-voice", "rec");
      await expect(hint).toContainText("松开发送");
      await expect(mic).toHaveAttribute("aria-label", /（[1-9]\d* 秒）/);
      await browser.mouse.up();
      await expect(browser.locator("#text")).toHaveValue(/heard \d+\.\d s in zh/);
      await expect(mic).toHaveAttribute("data-voice", "idle");
      await expect(hint).toHaveCount(0);
      expect(heard().length).toBe(1);
      expect(heard()[0].seconds).toBeGreaterThan(0.8);
      await browser.locator("#text").fill("");
      // Slid off the button and let go: cancelled.
      await browser.mouse.down();
      await expect(hint).toBeVisible();
      await browser.mouse.move(at.x, at.y - 120);
      await expect(mic).toHaveAttribute("data-off", "true");
      await expect(hint).toHaveText("松开取消");
      await browser.mouse.up();
      await expect(mic).toHaveAttribute("data-voice", "idle");
      const note = browser.locator("[data-voice-note]");
      await expect(note).toHaveText("已取消");
      // A slip: held past a tap, let go before half a second of sound.
      await browser.mouse.move(at.x, at.y);
      await browser.mouse.down();
      await expect(mic).toHaveAttribute("data-held", "true");
      await browser.mouse.up();
      await expect(mic).toHaveAttribute("data-voice", "idle");
      await expect(note).toContainText("太短了");
      expect(heard().length).toBe(1);
      await expect(browser.locator("#text")).toHaveValue("");
    }),
  );
});

test("on a touch screen, a finger held on the microphone talks; a tap still records until tapped again", async ({ app, browser }) => {
  const { bin, model } = standIn();
  const n = paneNumber("work:0.1");
  await withOption("web-asr-bin", bin, () =>
    withOption("web-asr-model", model, async () => {
      await app.open(page(portOf(app.baseUrl), n));
      const finger = await phone(browser);
      try {
        const mic = browser.locator("[data-voice]");
        // A long press is the gesture itself: talking for its length.
        await finger.longPress(mic, 1500);
        await expect(browser.locator("#text")).toHaveValue(/heard \d+\.\d s in zh/);
        expect(heard().length).toBe(1);
        expect(heard()[0].seconds).toBeGreaterThan(0.8);
        await browser.locator("#text").fill("");
        // A tap: it records on its own until the next tap.
        await finger.tap(mic);
        await expect(mic).toHaveAttribute("data-voice", "rec");
        await expect(mic).toHaveAttribute("aria-label", /停止并转成文字（[1-9]\d* 秒）/);
        expect(await mic.getAttribute("data-held")).toBeNull();
        await finger.tap(mic);
        await expect(browser.locator("#text")).toHaveValue(/heard \d+\.\d s in zh/);
        expect(heard().length).toBe(2);
        await browser.locator("#text").fill("");
      } finally {
        await finger.close();
      }
    }),
  );
});
