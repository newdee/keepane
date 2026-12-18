// How a plugin's values look on the page: times as how long ago, bytes in
// KiB/MiB, a share as a small bar, tags, and the theme's colours by name
// (UnifyTerm's docs/plan-plugins.md, part five and 20.1).
import { createContext, type CSSProperties } from "react";
import type { Theme } from "../api";
import type { Rule, Tag, Tone } from "./types";

/** The terminal theme's colours: its text, paper and 16 for a log, drawn
 *  as a pane's screen is (on its paper, whatever the page's colours). */
export const Term = createContext<Pick<Theme, "fg" | "bg" | "palette">>({ fg: "", bg: "", palette: [] });

/** A colour by name, on the page: the page's own (pageTheme.ts: the
 *  terminal theme's when the page wears it, else its light or dark), so it
 *  reads on the page in every colour and style. Magenta and cyan, which the
 *  page has none of, are mixed from the ones it has. */
const PAGE_TONE: Record<string, string> = {
  red: "var(--danger)",
  green: "var(--success)",
  yellow: "var(--warning)",
  blue: "var(--accent)",
  magenta: "color-mix(in oklab, var(--danger) 50%, var(--accent))",
  cyan: "color-mix(in oklab, var(--success) 50%, var(--accent))",
};

/** A colour by name as CSS; `faint` and names not known: none. */
export function useTone() {
  return (tone?: Tone | null): CSSProperties | undefined => {
    if (!tone) return undefined;
    if (tone === "faint") return { opacity: 0.55 };
    return PAGE_TONE[tone] ? { color: PAGE_TONE[tone] } : undefined;
  };
}

/** A number by a rule's steps (the highest it reaches), else its base. */
export function ruleTone(rule: Rule | undefined, v: number): Tone | undefined {
  if (!rule?.steps?.length || !Number.isFinite(v)) return rule?.base ?? undefined;
  let tone = rule.base;
  for (const s of [...rule.steps].sort((a, b) => a.from - b.from)) if (v >= s.from) tone = s.color;
  return tone ?? undefined;
}

/** A time (Unix ms) as how long ago: `12s`, `3m`, `2h`, `4d`. */
export function ago(ms: number, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

/** Bytes as B, KiB, MiB, GiB, TiB. */
export function bytes(n: number): string {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let v = n;
  let u = 0;
  while (Math.abs(v) >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  return u === 0 ? `${v} B` : `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[u]}`;
}

export const num = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

export function TagChip({ tag }: { tag: Tag }) {
  const tone = useTone();
  const text = typeof tag === "string" ? tag : tag?.text;
  if (!text) return null;
  const color = typeof tag === "string" ? undefined : tag.color;
  return (
    <span className="tag inline-flex h-5 items-center rounded-md border border-separator px-1.5 text-[11px] leading-none" style={tone(color)}>
      {text}
    </span>
  );
}

/** A share (0..1) as a small bar and its percent. */
export function ShareBar({ v, tone }: { v: number; tone?: CSSProperties }) {
  const p = Math.max(0, Math.min(1, v));
  return (
    <span className="inline-flex items-center gap-1.5">
      <span className="inline-block h-1.5 w-12 overflow-hidden rounded-full bg-surface-secondary">
        <span className="block h-full rounded-full bg-current" style={{ width: `${p * 100}%`, ...tone }} />
      </span>
      <span style={tone}>{`${Math.round(p * 1000) / 10}%`}</span>
    </span>
  );
}

/** A value by its kind (a column's, a stat's), as text or a small drawing. */
export function Value({ v, kind, rule }: { v: unknown; kind?: string; rule?: Rule }) {
  const tone = useTone();
  const n = num(v);
  switch (kind) {
    case "number":
      // As written, as UnifyTerm's window shows it (a PID, a port: no commas).
      return n === null ? null : <span style={tone(ruleTone(rule, n))}>{String(n)}</span>;
    case "time":
      return n === null ? null : <span title={new Date(n).toLocaleString()}>{ago(n)}</span>;
    case "bytes":
      return n === null ? null : <span style={tone(ruleTone(rule, n))}>{bytes(n)}</span>;
    case "share":
      return n === null ? null : <ShareBar v={n} tone={tone(ruleTone(rule, n))} />;
    case "tag":
      return typeof v === "string" || (v && typeof v === "object") ? <TagChip tag={v as Tag} /> : null;
    case "trend": {
      // The first part draws no lines: the last number.
      const a = Array.isArray(v) ? v.filter((x): x is number => typeof x === "number") : [];
      const last = a.length ? a[a.length - 1] : null;
      return last === null ? null : <span style={tone(ruleTone(rule, last))}>{String(last)}</span>;
    }
    default:
      return <TextCell v={v} />;
  }
}

/** A text cell: a string, or `{text, icon, iconColor}`. */
function TextCell({ v }: { v: unknown }) {
  const tone = useTone();
  if (typeof v === "string") return <>{v}</>;
  if (typeof v === "number") return <>{String(v)}</>;
  if (v && typeof v === "object" && typeof (v as { text?: unknown }).text === "string") {
    const c = v as { text: string; icon?: string; iconColor?: Tone };
    return (
      <>
        {c.icon ? (
          <span className="mr-1 inline-block max-w-8 overflow-hidden align-bottom" style={tone(c.iconColor)}>
            {c.icon}
          </span>
        ) : null}
        {c.text}
      </>
    );
  }
  return null;
}

/** What a value sorts and is searched by. */
export function sortKey(v: unknown, kind?: string): number | string {
  if (kind === "number" || kind === "time" || kind === "bytes" || kind === "share") return num(v) ?? -Infinity;
  if (kind === "trend") {
    const a = Array.isArray(v) ? v.filter((x): x is number => typeof x === "number") : [];
    return a.length ? a[a.length - 1] : -Infinity;
  }
  return textOf(v).toLowerCase();
}

export function textOf(v: unknown): string {
  if (v == null) return "";
  if (typeof v === "string" || typeof v === "number") return String(v);
  if (typeof v === "object" && typeof (v as { text?: unknown }).text === "string") return (v as { text: string }).text;
  return "";
}
