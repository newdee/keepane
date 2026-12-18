import { t } from "./i18n";

// The key: from the address the QR code gave (then taken out of it, so it is
// not left in the address bar), or kept from last time on this device.
// `#...&p=N` (the pane's number, `%N` in keepane) opens that pane at once.
export const startPane = ((m) => (m ? "%" + m[1] : null))(location.hash.match(/[#&]p=(?:%25|%)?(\d+)/));
// `#...&v=chat` opens that place (now, panes, chat, shares) and keeps it.
export const startPlace = location.hash.match(/[#&]v=(now|panes|chat|shares|ut)(?=&|$)/)?.[1] ?? null;
export const key = (() => {
  const m = location.hash.match(/k=([A-Za-z0-9_-]+)/);
  try {
    if (m) {
      localStorage.setItem("keepane-key", m[1]);
      history.replaceState(null, "", location.pathname);
      return m[1];
    }
    return localStorage.getItem("keepane-key") || "";
  } catch {
    return m ? m[1] : "";
  }
})();
// The pane the address asked for goes into the history at once, the list's
// entry before it (so Back goes to the list), and `p=` out of the address:
// a reload, however soon, finds it there and asks nothing again.
if (startPane) {
  history.replaceState({}, "", location.pathname + location.hash.replace(/([#&])p=(?:%25|%)?\d+&?/, "$1").replace(/[#&]$/, ""));
  history.pushState({ pane: startPane }, "");
}
// The pane open: the one asked for, or after a reload the one that was open
// (its history entry is kept).
export const keptPane: string | null = history.state && typeof history.state.pane === "string" ? history.state.pane : null;

/** One pane, as `/api/panes` gives it. */
export type Pane = {
  id: string;
  session: string;
  window: number;
  windowName: string;
  pane: number;
  command: string;
  active: boolean;
  windowActive: boolean;
  cols: number;
  rows: number;
  dead: boolean;
  /** How its program ended, once it has. */
  exit: number | null;
  /** A full-screen program (the alternate screen): no history to scroll; the
   *  wheel goes to the program. */
  alt: boolean;
  attached: boolean;
  activity: boolean;
  bell: boolean;
  silence: boolean;
  name: string;
  mode: string;
  path: string;
  quiet: number;
  last: string;
  idle: boolean;
  /** What it is up to, in a word: idle, busy, typing (someone is at its
   *  line), no-agent (an ai pane back at its shell), unknown (a shell pane
   *  whose prompt hook was never heard), exited, or `-` (normal mode).
   *  Missing from an older server. */
  state?: string;
  inbox: number;
  unheard: boolean;
  working: number;
  /** The agent it runs (Claude Code, Codex, pi), its figures as they read;
   *  null for none. */
  agent: Agent | null;
  /** What its agent waits on the person for (a permission, a question), in
   *  its own words; null when it waits for nothing (missing from an older
   *  server). For how many seconds it has. */
  waiting?: string | null;
  waited?: number | null;
  /** What its agent still runs in the background (a CI it waits on, a
   *  server it started): how many, the oldest one's command, for how many
   *  seconds. Its turn may be over, the pane free for a message: the work
   *  is not done. null for none (missing from an older server). */
  background?: Background | null;
  title: string;
  /** Its last lines, oldest first (`/api/panes?tail=N`, for the grid):
   *  what it printed, as `last` is its last one. Missing when not asked. */
  tail?: string[];
};

export type Background = { count: number; text: string; for: number };

/** What the page renames, by one of its panes (`/api/action?do=rename-…`). */
export type Renamed = "session" | "window" | "pane";

/** A pane's agent (`list-agents`): `cost` "$2.10" and `context` "34%"
 *  (or its size when the window is not known) may be empty. */
export type Agent = {
  kind: string;
  model: string;
  cost: string;
  context: string;
  tokens: string;
  cpu: string;
  mem: string;
};

/** A colour as the server writes it: the terminal's own (null), one of the
 *  256 (a number), or `#rrggbb`. */
export type Colour = null | number | string;
/** A run of a status line with one style. */
export type Seg = {
  text: string;
  fg: Colour;
  bg: Colour;
  bold: boolean;
  dim: boolean;
  italic: boolean;
  underline: boolean;
  inverse: boolean;
};
/** A session's status line, as the terminal draws it (`status-line -J`):
 *  `status-left`, each window's label (with its number, whether it is the
 *  current one and its active pane), `status-right`; `on`: `status` is on. */
export type StatusLine = {
  session: string;
  on: boolean;
  fg: Colour;
  bg: Colour;
  separator: string;
  left: Seg[];
  windows: { index: number; current: boolean; pane: string; segments: Seg[] }[];
  right: Seg[];
};

/** A theme in the list (`list-themes -J`): its group (id and title) and
 *  its colours at a glance, `#rrggbb` or null (the terminal's own). */
export type ThemeRow = {
  name: string;
  group: string;
  title: string;
  paper: string | null;
  bar: string | null;
  accent: string | null;
  accent2: string | null;
};
/** The terminal's theme: its name, every name there is, the colours a
 *  pane's text is drawn in; and its two accents when it has a second
 *  (`@accent`, `@accent2`: the page sweeps its accents from one to the
 *  other), null or missing otherwise. `themes`: every theme with its group
 *  and colours (missing from a server before 1.14). */
export type Theme = {
  name: string;
  names: string[];
  themes?: ThemeRow[];
  fg: string;
  bg: string;
  palette: string[];
  accent?: string | null;
  accent2?: string | null;
};

/** A command on its line: [line, start ms, end ms, exit, last, stop,
 *  command]. What was typed runs to line `last` (it may wrap), what it
 *  printed from there to before line `stop` (where the next prompt starts,
 *  which may be a line above that prompt's own line). */
export type Mark = [number, number | null, number | null, number | null, number, number, string];
export type Screen = { text: string; marks: Mark[] };

export type Msg = { id: number; from: string; text: string; waited?: number; for?: string };
export type Inbox = {
  current?: Msg | null;
  queued?: Msg[];
  recent?: { id: number; stage: string; ok?: boolean | null; text?: string }[];
} | null;
/** A pane done (`done-events`): what it says, which pane, when (RFC 3339),
 *  what kind (`command`, `agent`, `wait`, …), whether it went well. */
export type DoneItem = { id?: number; text: string; pane: string; at?: string; kind?: string; ok?: boolean | null; output?: string[] };
export type Done = { last: number; done: DoneItem[] };
export type Info = { readOnly: boolean; host: string; version: string; /** Speech to text on the server (`keepane web voice`). */ asr?: boolean; /** keepane's local CA (its SHA-256), when the page has HTTPS by it. */ ca?: string | null; /** This machine's Tailscale name, when HTTPS answers by it. */ tailnet?: string | null };

/** Said in the page's language at the time. */
export const needsCode = () => t(
  "This page needs the code again: run `keepane web` and scan it.",
  "需要重新扫码：在电脑上运行 `keepane web` 再扫一次。",
);

/** A request with the key; an error with keepane's own words when it fails. */
export async function api(path: string, opts: RequestInit = {}): Promise<Response> {
  const r = await fetch(path, {
    ...opts,
    cache: "no-store",
    headers: { "X-Keepane-Key": key, ...(opts.headers || {}) },
  });
  if (r.status === 401) throw new Error(needsCode());
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  return r;
}

export const getJson = async <T,>(path: string): Promise<T> => (await api(path)).json() as Promise<T>;

/** A file at `path` saved as `name`: fetched with the key (a plain link
 *  cannot carry it), then handed to the browser as a download. */
export async function saveFile(path: string, name: string): Promise<void> {
  const blob = await (await api(path)).blob();
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  // After the browser took it.
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
export const post = (path: string, body?: string) => api(path, { method: "POST", body: body ?? "" });
export const q = (s: string) => encodeURIComponent(s);
