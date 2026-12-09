import { Button, toast } from "@heroui/react";
import { LoaderCircle, Mic, Square } from "lucide-react";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../api";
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

// Whether the server can hear (`asr` in /api/info): set by App, read by
// every microphone button.
let asr = false;
const subs = new Set<() => void>();
export function setAsr(on: boolean) {
  if (asr === on) return;
  asr = on;
  subs.forEach((f) => f());
}
const useAsr = () =>
  useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    () => asr,
  );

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

type Phase = "idle" | "rec" | "hearing";

/** The microphone: tap to speak, tap again to stop; the words go to
 *  `onText`. Not shown when the server cannot hear. */
export function MicButton({ onText, className = "" }: { onText: (text: string) => void; className?: string }) {
  const can = useAsr();
  const [phase, setPhase] = useState<Phase>("idle");
  const [secs, setSecs] = useState(0);
  const rec = useRef<MediaRecorder | null>(null);
  const picker = useRef<HTMLInputElement>(null);
  const timers = useRef<number[]>([]);
  const clear = () => {
    timers.current.forEach((x) => clearTimeout(x));
    timers.current = [];
  };
  // Gone mid-recording (another pane): the microphone is let go.
  useEffect(
    () => () => {
      clear();
      const r = rec.current;
      if (r && r.state !== "inactive") {
        r.onstop = null;
        r.stop();
        r.stream.getTracks().forEach((tr) => tr.stop());
      }
    },
    [],
  );
  if (!can) return null;

  const hear = async (sound: ArrayBuffer) => {
    setPhase("hearing");
    try {
      const wav = wavOf(await samplesOf(sound));
      const r = await api(`/api/transcribe?lang=${zh ? "zh" : "en"}`, { method: "POST", body: wav, headers: { "Content-Type": "audio/wav" } });
      const { text } = (await r.json()) as { text: string };
      if (text.trim()) onText(text.trim());
      else toast(t("Heard no words", "没听到说话"), { timeout: 2500 });
    } catch (e) {
      toast.danger((e as Error).message);
    } finally {
      setPhase("idle");
    }
  };

  const start = async () => {
    // Not allowed the microphone here (http on the network): the phone's
    // own recorder, or a sound file.
    if (!window.isSecureContext || !navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined") {
      picker.current?.click();
      return;
    }
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
    } catch (e) {
      toast.danger(t(`No microphone: ${(e as Error).message}`, `用不了麦克风：${(e as Error).message}`));
      return;
    }
    const r = new MediaRecorder(stream);
    const chunks: Blob[] = [];
    r.ondataavailable = (ev) => ev.data.size && chunks.push(ev.data);
    r.onstop = async () => {
      clear();
      stream.getTracks().forEach((tr) => tr.stop());
      rec.current = null;
      hear(await new Blob(chunks, { type: r.mimeType }).arrayBuffer());
    };
    r.start();
    rec.current = r;
    setSecs(0);
    setPhase("rec");
    const began = Date.now();
    const tick = () => {
      setSecs(Math.floor((Date.now() - began) / 1000));
      timers.current.push(window.setTimeout(tick, 500));
    };
    tick();
    // Stopped a little before the server's limit.
    timers.current.push(window.setTimeout(() => r.state === "recording" && r.stop(), (MAX_SECONDS - 2) * 1000));
  };

  const label =
    phase === "rec"
      ? t(`Stop and turn into text (${secs} s)`, `停止并转成文字（${secs} 秒）`)
      : phase === "hearing"
        ? t("Turning speech into text…", "正在转成文字…")
        : t("Speak instead of typing", "说话输入");
  return (
    <>
      <Button
        isIconOnly
        size="sm"
        variant={phase === "rec" ? "danger" : "ghost"}
        className={"mb-0.5 shrink-0 pointer-coarse:size-11 " + (phase === "rec" ? "mic-rec " : "") + className}
        aria-label={label}
        aria-pressed={phase === "rec"}
        data-voice={phase}
        isDisabled={phase === "hearing"}
        onPress={() => (phase === "rec" ? rec.current?.stop() : phase === "idle" ? start() : undefined)}
      >
        {phase === "rec" ? <Square className="size-3.5 fill-current" /> : phase === "hearing" ? <LoaderCircle className="size-4.5 animate-spin" /> : <Mic className="size-4.5" />}
      </Button>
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
    </>
  );
}
