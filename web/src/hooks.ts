import { useCallback, useEffect, useRef, useState, type TouchEvent } from "react";
import { api, getJson, key, needsCode, post, type Done, type DoneItem, type Pane, type Screen, type StatusLine, type Theme } from "./api";
import { store, stored } from "./format";
import { t } from "./i18n";
import { applyPageTheme, isDark } from "./pageTheme";

/** Whether the page is shown: nothing is asked for while it is hidden
 *  (which saves the phone's battery). */
export function useVisible() {
  const [visible, setVisible] = useState(document.visibilityState === "visible");
  useEffect(() => {
    const on = () => setVisible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", on);
    return () => document.removeEventListener("visibilitychange", on);
  }, []);
  return visible;
}

export function useMedia(query: string) {
  const [match, setMatch] = useState(() => matchMedia(query).matches);
  useEffect(() => {
    const m = matchMedia(query);
    const on = () => setMatch(m.matches);
    m.addEventListener("change", on);
    return () => m.removeEventListener("change", on);
  }, [query]);
  return match;
}

/** A setting kept on this device. */
export function useStored<T>(name: string, fallback: T): [T, (v: T) => void] {
  const [v, setV] = useState<T>(() => stored(name, fallback));
  const set = useCallback(
    (x: T) => {
      setV(x);
      store(name, x);
    },
    [name],
  );
  return [v, set];
}

/** Every pane, asked for every two seconds while the page is shown; with
 *  `tail` (the grid shown), each one's last `tail` lines too. */
export function usePanes(enabled: boolean, tail = 0) {
  const visible = useVisible();
  const [panes, setPanes] = useState<Pane[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const reload = useCallback(async () => {
    try {
      setPanes(await getJson<Pane[]>(tail ? `/api/panes?tail=${tail}` : "/api/panes"));
      setError(null);
    } catch (e) {
      setError((e as Error).message);
    }
  }, [tail]);
  useEffect(() => {
    if (!visible || !enabled) return;
    let stop = false;
    let timer: number | undefined;
    const loop = async () => {
      await reload();
      if (!stop) timer = window.setTimeout(loop, 2000);
    };
    loop();
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [visible, enabled, reload]);
  return { panes, error, reload };
}

/** The status line of the session of `pane`, as drawn where the page shows
 *  that pane (its window the current one: the page keeps its own view, the
 *  terminal's current window may be another), asked again every 2 s while
 *  the page is in view and `enabled`; null until it comes, or when it cannot. */
export function useStatusLine(pane: string | null, enabled: boolean) {
  const visible = useVisible();
  const [line, setLine] = useState<StatusLine | null>(null);
  useEffect(() => {
    if (!visible || !enabled || !pane) return;
    let stop = false;
    let timer: number | undefined;
    const loop = async () => {
      try {
        const l = await getJson<StatusLine>(`/api/status?pane=${encodeURIComponent(pane)}`);
        if (!stop) setLine(l);
      } catch {
        if (!stop) setLine(null);
      }
      if (!stop) timer = window.setTimeout(loop, 2000);
    };
    loop();
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [visible, enabled, pane]);
  return line;
}

export type ScreenState = Screen & { error: string | null; gone: boolean };

/** A pane's screen, pushed: one long response that carries the screen again
 *  each time it changes (reconnecting after a drop), or asked for every half
 *  second by a browser that cannot read a response as it arrives. */
export function useScreen(pane: string | null, query: string) {
  const visible = useVisible();
  const [state, setState] = useState<ScreenState>({ text: "", marks: [], error: null, gone: false });
  const streaming = useRef(true);
  const poll = useCallback(async () => {
    if (!pane) return;
    try {
      const s = await getJson<Screen>(`/api/screen?${query}`);
      setState({ ...s, error: null, gone: false });
    } catch (e) {
      setState((x) => ({ ...x, error: (e as Error).message }));
    }
  }, [pane, query]);
  useEffect(() => {
    setState({ text: "", marks: [], error: null, gone: false });
  }, [pane]);
  useEffect(() => {
    if (!pane || !visible) return;
    const ctl = new AbortController();
    let timer: number | undefined;
    const watch = async () => {
      while (!ctl.signal.aborted) {
        if (!streaming.current) {
          await poll();
          await new Promise((r) => (timer = window.setTimeout(r, 500)));
          continue;
        }
        try {
          const r = await fetch(`/api/watch?${query}`, {
            headers: { "X-Keepane-Key": key },
            cache: "no-store",
            signal: ctl.signal,
          });
          if (r.status === 401) {
            setState((x) => ({ ...x, error: needsCode() }));
            return;
          }
          if (!r.ok) throw new Error((await r.text()) || r.statusText);
          if (!r.body || !r.body.getReader) {
            streaming.current = false;
            continue;
          }
          const reader = r.body.getReader();
          const dec = new TextDecoder();
          let buf = "";
          for (;;) {
            const { value, done } = await reader.read();
            if (done) break;
            buf += dec.decode(value, { stream: true });
            let end: number;
            while ((end = buf.indexOf("\n\n")) >= 0) {
              const ev = buf.slice(0, end);
              buf = buf.slice(end + 2);
              if (ev.startsWith("event: gone")) {
                setState((x) => ({ ...x, gone: true, error: t("This pane is gone.", "这个 pane 已经关了。") }));
                return;
              }
              const data = ev
                .split("\n")
                .filter((l) => l.startsWith("data: "))
                .map((l) => l.slice(6))
                .join("\n");
              if (data) {
                const s = JSON.parse(data) as Screen;
                setState({ ...s, error: null, gone: false });
              }
            }
          }
        } catch (e) {
          if (ctl.signal.aborted) return;
          setState((x) => ({ ...x, error: (e as Error).message }));
        }
        await new Promise((r) => (timer = window.setTimeout(r, 1000)));
      }
    };
    watch();
    return () => {
      ctl.abort();
      clearTimeout(timer);
    };
  }, [pane, query, visible, poll]);
  return { ...state, streaming: streaming.current, poll };
}

/** How many of the panes done are kept for the page's "just done". */
const DONE_KEPT = 30;

/** Panes done (`done-events` on the computer): asked for every three seconds
 *  while the page is shown; what was done while it was hidden is told when it
 *  is shown again. The first look is not news: it fills the list of what was
 *  done lately (newest first), which each later one joins. */
export function useDone(onDone: (d: Done) => void) {
  const visible = useVisible();
  const seen = useRef<number | null>(null);
  const cb = useRef(onDone);
  cb.current = onDone;
  const [log, setLog] = useState<DoneItem[]>([]);
  useEffect(() => {
    if (!visible) return;
    let stop = false;
    let timer: number | undefined;
    const loop = async () => {
      try {
        const r = await getJson<Done>(`/api/done?after=${seen.current || 0}`);
        if (seen.current === null || r.last < seen.current) {
          // The first look, or the server started again (its numbers with it).
          if (seen.current === null) setLog(r.done.slice(-DONE_KEPT).reverse());
          seen.current = r.last;
        } else if (r.done.length) {
          seen.current = r.last;
          setLog((was) => [...r.done.slice().reverse(), ...was].slice(0, DONE_KEPT));
          cb.current(r);
        }
      } catch {
        /* told by the list's own error */
      }
      if (!stop) timer = window.setTimeout(loop, 3000);
    };
    loop();
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [visible]);
  return log;
}

/** The time now, again every `ms` while `on`: for what counts up on screen. */
export function useTick(on: boolean, ms = 1000) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!on) return;
    const id = window.setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(id);
  }, [on, ms]);
  return now;
}
const TOKYO_NIGHT: Theme = {
  name: "tokyo-night",
  names: ["tokyo-night", "tokyo-day"],
  fg: "#c0caf5",
  bg: "#1a1b26",
  palette: [
    "#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#a9b1d6",
    "#414868", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5",
  ],
};

/** The terminal's theme (what a pane's text is drawn in), asked for at the
 *  start, every ten seconds, and after it is set from here. */
export function useTermTheme() {
  const visible = useVisible();
  const [theme, setTheme] = useState<Theme>(() => stored("keepane-term-theme", TOKYO_NIGHT));
  const load = useCallback(async () => {
    try {
      const th = await getJson<Theme>("/api/theme");
      setTheme(th);
      store("keepane-term-theme", th);
    } catch {
      /* an older keepane: Tokyo Night, as the page always had */
    }
  }, []);
  useEffect(() => {
    if (!visible) return;
    load();
    const id = window.setInterval(load, 10000);
    return () => clearInterval(id);
  }, [visible, load]);
  const set = useCallback(
    async (name: string) => {
      await post(`/api/theme?name=${encodeURIComponent(name)}`);
      await load();
    },
    [load],
  );
  return { theme, set };
}

export type Mode = "term" | "light" | "dark" | "system";

/** The page's colours, chosen on this device: the terminal's theme (`term`,
 *  the default: the page wears the same colours as its panes), or the
 *  page's own light or dark, or the system's light or dark. */
export function usePageMode(theme: Theme) {
  const [mode, setModeState] = useState<Mode>(() => {
    try {
      const m = localStorage.getItem("keepane-mode");
      return m === "light" || m === "dark" || m === "system" ? m : "term";
    } catch {
      return "term";
    }
  });
  const systemDark = useMedia("(prefers-color-scheme: dark)");
  const dark = mode === "term" ? isDark(theme.bg) : mode === "dark" || (mode === "system" && systemDark);
  useEffect(() => {
    const r = document.documentElement;
    r.classList.toggle("dark", dark);
    r.classList.toggle("light", !dark);
    r.dataset.theme = dark ? "dark" : "light";
    applyPageTheme(mode === "term" ? theme : null);
  }, [dark, mode, theme]);
  const setMode = useCallback((m: Mode) => {
    setModeState(m);
    try {
      if (m === "term") localStorage.removeItem("keepane-mode");
      else localStorage.setItem("keepane-mode", m);
    } catch {
      /* kept for this visit */
    }
  }, []);
  return { mode, dark, setMode };
}
/** How the page is drawn apart from its colours: its fonts, corners,
 *  spacing, depth, icons and motion (styles.css, `html[data-style]`). The
 *  colours stay the mode's (`usePageMode`), so any style goes with any
 *  colours; a pane's screen is the terminal's whatever the style. */
export const STYLES = ["default", "clean", "compact", "lively", "glass", "tactile", "sketch", "tui", "soft"] as const;
export type PageStyle = (typeof STYLES)[number];
/** The styles a touch leaves a mark in (a ring where the finger was). */
const SPLASH: readonly PageStyle[] = ["clean", "lively", "glass", "tactile"];

/** The page's style, chosen on this device; `default` is the page as it
 *  always was (no `data-style`, no rule of a style applies). */
export function usePageStyle() {
  const [style, setState] = useState<PageStyle>(() => {
    try {
      const s = localStorage.getItem("keepane-style");
      return (STYLES as readonly string[]).includes(s ?? "") ? (s as PageStyle) : "default";
    } catch {
      return "default";
    }
  });
  useEffect(() => {
    const r = document.documentElement;
    if (style === "default") delete r.dataset.style;
    else r.dataset.style = style;
    if (!SPLASH.includes(style)) return;
    const on = (e: PointerEvent) => {
      const hit = (e.target as HTMLElement | null)?.closest?.("button, a, [role=button], [role=menuitem], [role=tab], [role=option]");
      if (!hit || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
      const ring = document.createElement("span");
      ring.className = "touch-ring";
      ring.style.left = e.clientX + "px";
      ring.style.top = e.clientY + "px";
      document.body.append(ring);
      ring.addEventListener("animationend", () => ring.remove());
      // A key pressed: felt as well, where the phone can.
      if (style === "tactile" && e.pointerType === "touch") navigator.vibrate?.(8);
    };
    document.addEventListener("pointerdown", on, { passive: true });
    return () => document.removeEventListener("pointerdown", on);
  }, [style]);
  const setStyle = useCallback((s: PageStyle) => {
    setState(s);
    try {
      if (s === "default") localStorage.removeItem("keepane-style");
      else localStorage.setItem("keepane-style", s);
    } catch {
      /* kept for this visit */
    }
  }, []);
  return { style, setStyle };
}

/** A line's bubble swiped right (`tactile`): it follows the finger, and
 *  past `REPLY_PX` the line is replied to; anything else, nothing. A swipe
 *  from the screen's left edge is the page's own (back), not this. */
const REPLY_PX = 64;
/** A touch starting this near the left edge, in px, is an edge swipe (App's):
 *  back, or the list opened; nothing else takes it. */
export const EDGE = 32;
/** The swipe a bubble is in, kept on the bubble itself: the handlers are
 *  made again at every render (a line arriving mid-swipe), the swipe goes on. */
const swiping = new WeakMap<HTMLElement, { x: number; y: number; dx: number }>();
export function swipeToReply(onReply?: () => void) {
  if (!onReply) return {};
  // Back in place, whatever ended the swipe (a lift, the browser taking it).
  const reset = (el: HTMLElement) => {
    el.style.transition = "";
    el.style.transform = "";
    swiping.delete(el);
  };
  return {
    onTouchStart: (e: TouchEvent<HTMLElement>) => {
      const t = e.touches[0];
      if (document.documentElement.dataset.style === "tactile" && e.touches.length === 1 && t.clientX >= EDGE)
        swiping.set(e.currentTarget, { x: t.clientX, y: t.clientY, dx: 0 });
      else reset(e.currentTarget);
    },
    onTouchMove: (e: TouchEvent<HTMLElement>) => {
      const s = swiping.get(e.currentTarget);
      if (!s) return;
      const t = e.touches[0];
      const x = t.clientX - s.x;
      if (Math.abs(t.clientY - s.y) > Math.abs(x)) return reset(e.currentTarget);
      s.dx = Math.max(0, Math.min(96, x));
      e.currentTarget.style.transition = "none";
      e.currentTarget.style.transform = `translateX(${s.dx}px)`;
    },
    onTouchEnd: (e: TouchEvent<HTMLElement>) => {
      const s = swiping.get(e.currentTarget);
      if (!s) return;
      reset(e.currentTarget);
      if (s.dx >= REPLY_PX) {
        navigator.vibrate?.(10);
        onReply();
      }
    },
    onTouchCancel: (e: TouchEvent<HTMLElement>) => reset(e.currentTarget),
  };
}

/** The phone's keyboard takes part of the screen: the page's height follows
 *  what is left, so the input stays above it. */
export function useViewportHeight() {
  useEffect(() => {
    const vv = window.visualViewport;
    if (!vv) return;
    const set = () => document.documentElement.style.setProperty("--vh", vv.height + "px");
    vv.addEventListener("resize", set);
    set();
    return () => vv.removeEventListener("resize", set);
  }, []);
}

export { api };

/** The time a small request takes to the computer and back, in ms, asked
 *  every five seconds while the page is shown; null before the first
 *  answer, "off" when the last one did not come. */
export function useLatency(enabled: boolean) {
  const visible = useVisible();
  const [ms, setMs] = useState<number | "off" | null>(null);
  useEffect(() => {
    if (!enabled || !visible) return;
    let stop = false;
    let timer: number | undefined;
    const loop = async () => {
      const t0 = performance.now();
      try {
        await api("/api/info");
        if (!stop) setMs(Math.max(1, Math.round(performance.now() - t0)));
      } catch {
        if (!stop) setMs("off");
      }
      if (!stop) timer = window.setTimeout(loop, 5000);
    };
    loop();
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [enabled, visible]);
  return ms;
}

type FsDoc = Document & { webkitFullscreenEnabled?: boolean; webkitFullscreenElement?: Element | null; webkitExitFullscreen?: () => void };
type FsEl = HTMLElement & { webkitRequestFullscreen?: () => void };

/** The page over the whole screen, where the browser can (not an iPhone's
 *  Safari): whether it can, whether it is, and the switch. `onLeave` runs
 *  when the browser leaves it (its Escape, a swipe), told by the browser's
 *  own event: however quickly it went in and out again. */
export function useFullscreen(onLeave?: () => void) {
  const d = document as FsDoc;
  const can = !!(d.fullscreenEnabled || d.webkitFullscreenEnabled);
  const now = () => !!(d.fullscreenElement || d.webkitFullscreenElement);
  const [on, setOn] = useState(now);
  const leave = useRef(onLeave);
  leave.current = onLeave;
  useEffect(() => {
    const changed = () => {
      const full = now();
      setOn(full);
      if (!full) leave.current?.();
    };
    document.addEventListener("fullscreenchange", changed);
    document.addEventListener("webkitfullscreenchange", changed);
    return () => {
      document.removeEventListener("fullscreenchange", changed);
      document.removeEventListener("webkitfullscreenchange", changed);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const toggle = useCallback(() => {
    const el = document.documentElement as FsEl;
    if (now()) {
      if (d.exitFullscreen) d.exitFullscreen().catch(() => {});
      else d.webkitExitFullscreen?.();
    } else if (el.requestFullscreen) {
      el.requestFullscreen().catch(() => {});
    } else {
      el.webkitRequestFullscreen?.();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return { can, on, toggle };
}