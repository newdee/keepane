import { LoaderCircle, Mic, Square } from "lucide-react";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api, getJson, type Info } from "../api";
import { copyText } from "../copy";
import { t, zh } from "../i18n";

// Speaking instead of typing (docs/design/voice-https.md §5): the page
// records, makes the recording 16 kHz mono WAV itself, and the server's
// speech to text (`keepane web voice`) gives the words back, which go into
// the box as if typed. Where the browser may use the microphone (HTTPS, or
// this machine), it records on its own; elsewhere (http on the network) the
// phone's own recorder makes the recording, or a sound file is picked.

/** The longest recording the server takes, in seconds (`asr::MAX_SECONDS`). */
const MAX_SECONDS = 120;
const RATE = 16000;

/** Speech to text here: on; off (not installed: the microphone says how);
 *  none (a read-only page: no microphone). */
export type Voice = "on" | "off" | "none";

/** What /api/info says of it. */
export const voiceOf = (i: Pick<Info, "readOnly" | "asr">): Voice => (i.readOnly ? "none" : i.asr ? "on" : "off");

// Set by App from /api/info, read by every microphone button.
let voice: Voice = "none";
const subs = new Set<() => void>();
export function setVoice(v: Voice) {
  if (voice === v) return;
  voice = v;
  subs.forEach((f) => f());
}
const useVoice = () =>
  useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    () => voice,
  );

/** Held longer than this, a press is talking while held; shorter, a tap. */
export const HOLD_MS = 300;
/** A recording held for less than this is a slip: not sent. */
export const SHORTEST_MS = 500;
/** This far off the button (px), letting go cancels. */
const CANCEL_PX = 48;
const INSTALL = "keepane web voice";
/** How long the install help stays beside the microphone. */
const HELP_MS = 10000;
/** How long an error stays beside the microphone. */
const ERROR_MS = 6000;

/** Whether this page may record on its own (HTTPS, or this machine). */
const canRecord = () => window.isSecureContext && !!navigator.mediaDevices?.getUserMedia && typeof MediaRecorder !== "undefined";

/** Samples (-1..1) as a 16-bit PCM WAV. */
export function wavOf(samples: Float32Array, rate = RATE): Blob {
  const data = samples.length * 2;
  const v = new DataView(new ArrayBuffer(44 + data));
  const str = (at: number, s: string) => [...s].forEach((c, i) => v.setUint8(at + i, c.charCodeAt(0)));
  str(0, "RIFF");
  v.setUint32(4, 36 + data, true);
  str(8, "WAVEfmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true);
  v.setUint16(22, 1, true);
  v.setUint32(24, rate, true);
  v.setUint32(28, rate * 2, true);
  v.setUint16(32, 2, true);
  v.setUint16(34, 16, true);
  str(36, "data");
  v.setUint32(40, data, true);
  samples.forEach((s, i) => v.setInt16(44 + i * 2, Math.max(-1, Math.min(1, s)) * 0x7fff, true));
  return new Blob([v.buffer], { type: "audio/wav" });
}

/** Any sound the browser can read, as 16 kHz mono samples. */
async function samplesOf(sound: ArrayBuffer): Promise<Float32Array> {
  const ctx = new AudioContext();
  let audio: AudioBuffer;
  try {
    audio = await ctx.decodeAudioData(sound);
  } finally {
    ctx.close();
  }
  if (audio.duration > MAX_SECONDS) throw new Error(t(`Longer than ${MAX_SECONDS / 60} minutes`, `超过 ${MAX_SECONDS / 60} 分钟`));
  // Rendered offline at 16 kHz into one channel: resampled and mixed down.
  const off = new OfflineAudioContext(1, Math.max(1, Math.ceil(audio.duration * RATE)), RATE);
  const src = off.createBufferSource();
  src.buffer = audio;
  src.connect(off.destination);
  src.start();
  return (await off.startRendering()).getChannelData(0);
}

/** Two pieces of text as one: a space between words, none beside Chinese. */
export function joinSaid(before: string, said: string) {
  if (!before) return said;
  if (/[\s\p{Script=Han}　-〿＀-￯]$/u.test(before) || /^[\p{Script=Han}\p{P}]/u.test(said)) return before + said;
  return before + " " + said;
}

type Phase = "idle" | "opening" | "rec" | "hearing";
/** A press on the microphone: when, whether it started the recording, and
 *  whether the finger is off the button (letting go cancels). */
type Press = { at: number; began: boolean; off: boolean };
type Note = { text: string; tone: "plain" | "danger" | "success" };
/** How long a note stays beside the microphone. */
const NOTE_MS = 2500;

/** The microphone. Held: speak, let go to send (off the button: cancel).
 *  Tapped: speak until tapped again. The words go to `onText`. Not
 *  installed, it says how; a read-only page has none. */
export function MicButton({ onText, className = "" }: { onText: (text: string) => void; className?: string }) {
  const can = useVoice();
  const [phase, setPhase] = useState<Phase>("idle");
  const [secs, setSecs] = useState(0);
  // Held past HOLD_MS (the hint shows), and off the button.
  const [held, setHeld] = useState(false);
  const [off, setOff] = useState(false);
  // Not installed: how to install it, said beside the microphone.
  const [help, setHelp] = useState(false);
  const helpTimer = useRef(0);
  // What became of a recording (cancelled, too short, heard nothing, an
  // error): said beside the microphone too. A toast would cover it on a
  // wide page (toasts sit bottom right, where the microphone is).
  const [note, setNote] = useState<Note | null>(null);
  const noteTimer = useRef(0);
  const say = (text: string, tone: Note["tone"] = "plain", ms = NOTE_MS) => {
    setNote({ text, tone });
    clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(null), ms);
  };
  const [copied, setCopied] = useState<boolean | null>(null);
  const rec = useRef<MediaRecorder | null>(null);
  const recAt = useRef(0);
  const press = useRef<Press | null>(null);
  // Let go while the microphone was still opening: what to do once it is.
  const pending = useRef<"send" | "cancel" | null>(null);
  // The recording ends unheard (cancelled, too short).
  const discard = useRef(false);
  const picker = useRef<HTMLInputElement>(null);
  const timers = useRef<number[]>([]);
  const heldTimer = useRef(0);
  const clear = () => {
    timers.current.forEach((x) => clearTimeout(x));
    timers.current = [];
  };
  // Unmounted: a microphone that opens after (its permission asked) is let go.
  const gone = useRef(false);
  // Gone mid-recording (another pane): the microphone is let go. (Set again
  // on each mount: React's strict mode mounts twice in development.)
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      clear();
      clearTimeout(heldTimer.current);
      clearTimeout(helpTimer.current);
      clearTimeout(noteTimer.current);
      const r = rec.current;
      if (r && r.state !== "inactive") {
        r.onstop = null;
        r.stop();
        r.stream.getTracks().forEach((tr) => tr.stop());
      }
    };
  }, []);
  // The help goes on a press anywhere else.
  useEffect(() => {
    if (!help) return;
    const away = (e: PointerEvent) => !(e.target as Element).closest?.("[data-voice-help], [data-voice]") && setHelp(false);
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [help]);
  if (can === "none") return null;

  const hear = async (sound: ArrayBuffer) => {
    setPhase("hearing");
    try {
      const wav = wavOf(await samplesOf(sound));
      const r = await api(`/api/transcribe?lang=${zh ? "zh" : "en"}`, { method: "POST", body: wav, headers: { "Content-Type": "audio/wav" } });
      const { text } = (await r.json()) as { text: string };
      if (text.trim()) onText(text.trim());
      else say(t("Heard no words", "没听到说话"));
    } catch (e) {
      say((e as Error).message, "danger", ERROR_MS);
    } finally {
      setPhase("idle");
    }
  };

  const tooShort = () => say(t("Too short: hold while you speak", "太短了：按住说话，说完再松开"));

  const start = async () => {
    pending.current = null;
    discard.current = false;
    setNote(null);
    setPhase("opening");
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
    } catch (e) {
      setPhase("idle");
      say(t(`No microphone: ${(e as Error).message}`, `用不了麦克风：${(e as Error).message}`), "danger", ERROR_MS);
      return;
    }
    // Gone while it opened (another pane): not recorded at all.
    if (gone.current) {
      stream.getTracks().forEach((tr) => tr.stop());
      return;
    }
    // Let go before it opened: nothing was recorded.
    if (pending.current) {
      stream.getTracks().forEach((tr) => tr.stop());
      setPhase("idle");
      if (pending.current === "send") tooShort();
      return;
    }
    const r = new MediaRecorder(stream);
    const chunks: Blob[] = [];
    r.ondataavailable = (ev) => ev.data.size && chunks.push(ev.data);
    r.onstop = async () => {
      clear();
      stream.getTracks().forEach((tr) => tr.stop());
      rec.current = null;
      if (discard.current) {
        setPhase("idle");
        return;
      }
      hear(await new Blob(chunks, { type: r.mimeType }).arrayBuffer());
    };
    r.start();
    rec.current = r;
    recAt.current = Date.now();
    setSecs(0);
    setPhase("rec");
    const tick = () => {
      setSecs(Math.floor((Date.now() - recAt.current) / 1000));
      timers.current.push(window.setTimeout(tick, 500));
    };
    tick();
    // Stopped a little before the server's limit.
    timers.current.push(window.setTimeout(() => r.state === "recording" && r.stop(), (MAX_SECONDS - 2) * 1000));
  };

  /** The recording ends: heard, or let go unheard. */
  const finish = (how: "send" | "cancel") => {
    const r = rec.current;
    if (!r) {
      if (phase === "opening") pending.current = how;
      return;
    }
    discard.current = how === "cancel";
    if (r.state === "recording") r.stop();
  };

  /** The finger lifted (`lost`: the browser took the gesture over). */
  const end = (lost: boolean) => {
    const p = press.current;
    press.current = null;
    clearTimeout(heldTimer.current);
    setHeld(false);
    setOff(false);
    if (!p) return;
    const long = Date.now() - p.at >= HOLD_MS;
    if (p.off) {
      finish("cancel");
      say(t("Cancelled", "已取消"), "plain", 1500);
    } else if (lost) {
      // A recording this press began goes with it; one tapped on stays.
      if (p.began) finish("cancel");
    } else if (!p.began) {
      // A tap (or press) on a recording that was tapped on: it is done.
      finish("send");
    } else if (long) {
      // Talking while held: sent, unless it was a slip.
      if (rec.current && Date.now() - recAt.current >= SHORTEST_MS) finish("send");
      else {
        finish("cancel");
        if (rec.current) tooShort();
        else pending.current = "send";
      }
    }
    // Else a tap that began it: it records until tapped again.
  };

  /** Not installed: asked again (installed meanwhile?), else said how. */
  const notInstalled = async () => {
    try {
      const i = await getJson<Info>("/api/info");
      setVoice(voiceOf(i));
      if (i.asr) {
        setHelp(false);
        say(t("Speech to text is ready: tap again", "语音已就绪：再点一下话筒"), "success");
        return;
      }
    } catch {
      // Said below as not installed.
    }
    // Beside the microphone, not a toast: a toast there would cover it.
    setHelp(true);
    setCopied(null);
    clearTimeout(helpTimer.current);
    helpTimer.current = window.setTimeout(() => setHelp(false), HELP_MS);
  };

  const holds = can === "on" && canRecord();
  const label =
    can === "off"
      ? t("Speak instead of typing (not installed)", "说话输入（还没装）")
      : off
        ? t("Let go to cancel", "松开取消")
        : held
          ? t(`Let go to send, slide off to cancel (${secs} s)`, `松开发送，移开取消（${secs} 秒）`)
          : phase === "opening"
            ? t("Opening the microphone…", "正在打开麦克风…")
            : phase === "rec"
              ? t(`Stop and turn into text (${secs} s)`, `停止并转成文字（${secs} 秒）`)
              : phase === "hearing"
                ? t("Turning speech into text…", "正在转成文字…")
                : t("Speak instead of typing", "说话输入");
  const recording = phase === "rec" || phase === "opening";
  return (
    <span className="relative mb-0.5 inline-flex shrink-0">
      {held ? (
        <span
          role="status"
          className={
            "pointer-events-none absolute right-0 bottom-full mb-2 rounded-lg px-2.5 py-1 text-xs whitespace-nowrap shadow-md " +
            (off ? "bg-danger text-danger-foreground" : "bg-foreground text-background")
          }
          data-voice-hint
        >
          {off ? t("Let go to cancel", "松开取消") : t(`Let go to send · slide off to cancel · ${secs} s`, `松开发送 · 移开取消 · ${secs} 秒`)}
        </span>
      ) : null}
      {note && !held && !help ? (
        <span
          role="status"
          className={
            "pointer-events-none absolute right-0 bottom-full z-20 mb-2 w-max max-w-[min(20rem,calc(100vw-1.5rem))] rounded-lg px-2.5 py-1 text-xs shadow-md " +
            (note.tone === "danger" ? "bg-danger text-danger-foreground" : note.tone === "success" ? "bg-success text-success-foreground" : "bg-foreground text-background")
          }
          data-voice-note={note.tone}
        >
          {note.text}
        </span>
      ) : null}
      {help && !held ? (
        <span
          role="status"
          className="absolute right-0 bottom-full z-20 mb-2 flex w-max max-w-[min(20rem,calc(100vw-1.5rem))] flex-col gap-1.5 rounded-xl bg-overlay p-3 text-xs shadow-lg"
          data-voice-help
        >
          <span className="font-medium">{t("Speech to text is not installed", "语音还没装")}</span>
          <span className="text-muted">{t("On the computer, run:", "在电脑上运行：")}</span>
          <span className="flex items-center gap-2">
            <code className="rounded-md bg-surface px-1.5 py-0.5 font-data select-text">{INSTALL}</code>
            <button
              type="button"
              className="button button--sm button--ghost"
              onClick={async () => setCopied(await copyText(INSTALL))}
            >
              {copied === null ? t("Copy", "复制") : copied ? t("Copied", "已复制") : t("Could not copy", "复制失败")}
            </button>
          </span>
          <span className="text-muted">{t("Then tap the microphone again.", "装好后再点一下话筒。")}</span>
        </span>
      ) : null}
      <button
        type="button"
        className={
          "button button--icon-only button--sm mic-button pointer-coarse:size-11 " +
          (recording ? "button--danger " : "button--ghost ") +
          (phase === "rec" ? "mic-rec " : "") +
          (can === "off" ? "opacity-60 " : "") +
          className
        }
        aria-label={label}
        aria-pressed={recording}
        data-voice={can === "off" ? "off" : phase}
        data-held={held || undefined}
        data-off={off || undefined}
        disabled={phase === "hearing"}
        onContextMenu={(e) => e.preventDefault()}
        onPointerDown={(e) => {
          if (!holds || e.button !== 0 || phase === "hearing") return;
          // No text picked, no focus taken; the finger followed off the button.
          e.preventDefault();
          e.currentTarget.setPointerCapture(e.pointerId);
          press.current = { at: Date.now(), began: phase === "idle", off: false };
          clearTimeout(heldTimer.current);
          if (phase === "idle") {
            heldTimer.current = window.setTimeout(() => press.current && setHeld(true), HOLD_MS);
            start();
          }
        }}
        onPointerMove={(e) => {
          const p = press.current;
          if (!p) return;
          const b = e.currentTarget.getBoundingClientRect();
          const away =
            e.clientX < b.left - CANCEL_PX || e.clientX > b.right + CANCEL_PX || e.clientY < b.top - CANCEL_PX || e.clientY > b.bottom + CANCEL_PX;
          if (away !== p.off) {
            p.off = away;
            setOff(away);
          }
        }}
        onPointerUp={() => end(false)}
        onPointerCancel={() => end(true)}
        onClick={(e) => {
          if (can === "off") return void notInstalled();
          // Not the page's to record (http on the network): the phone's own
          // recorder, or a sound file (opened by a click, as a phone wants).
          if (!canRecord()) return picker.current?.click();
          // From the keyboard (a pointer's press is handled above): a toggle.
          if (e.detail !== 0) return;
          if (phase === "idle") start();
          else if (recording) finish("send");
        }}
      >
        {recording ? <Square className="size-3.5 fill-current" /> : phase === "hearing" ? <LoaderCircle className="size-4.5 animate-spin" /> : <Mic className="size-4.5" />}
      </button>
      <input
        ref={picker}
        type="file"
        accept="audio/*"
        // The phone's recorder where it has one.
        capture
        hidden
        data-voice-file
        onChange={async (e) => {
          const f = e.currentTarget.files?.[0];
          e.currentTarget.value = "";
          if (f) hear(await f.arrayBuffer());
        }}
      />
    </span>
  );
}