import type { Theme } from "./api";

/** The page's colours that come from the terminal's theme, as HeroUI's
 *  variables (styles.css reads the rest from these). */
const VARS = [
  "--background",
  "--foreground",
  "--surface",
  "--surface-secondary",
  "--surface-tertiary",
  "--overlay",
  "--muted",
  "--default",
  "--default-foreground",
  "--field-background",
  "--field-foreground",
  "--segment",
  "--segment-foreground",
  "--border",
  "--separator",
  "--accent",
  "--accent-2",
  "--accent-foreground",
  "--success",
  "--success-foreground",
  "--warning",
  "--warning-foreground",
  "--danger",
  "--danger-foreground",
  "--focus",
  "--link",
] as const;

/** `#rrggbb` (or `#rgb`) as 0..255 parts; null for anything else. */
function rgb(c: string): [number, number, number] | null {
  const m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(c.trim());
  if (!m) return null;
  const h = m[1].length === 3 ? [...m[1]].map((x) => x + x).join("") : m[1];
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as [number, number, number];
}

/** Whether a colour reads as dark: its relative luminance under a half. */
export function isDark(c: string): boolean {
  const p = rgb(c);
  if (!p) return true;
  const [r, g, b] = p.map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b < 0.5;
}

const mix = (a: string, pct: number, b: string) => `color-mix(in oklab, ${a} ${pct}%, ${b})`;

/** The page in the terminal's colours: its background and text, its blue
 *  for what is chosen, its green, yellow and red for the states. Light or
 *  dark follows the theme's background. A theme with a second accent gives
 *  the page both (`--accent`, `--accent-2`). */
export function themeVars(th: Theme): { dark: boolean; vars: Record<(typeof VARS)[number], string> } {
  const dark = isDark(th.bg);
  const pal = (i: number, fallback: string) => th.palette[i] || fallback;
  // Its accents: the theme's two when it has a second (the page sweeps
  // from one to the other), else the blue of its panes.
  const blue = th.accent && th.accent2 ? th.accent : pal(4, th.fg);
  // A light theme's yellow is often too pale to read as text: darkened
  // toward its text colour.
  const yellow = dark ? pal(3, th.fg) : mix(pal(3, th.fg), 70, th.fg);
  const vars = {
    "--background": th.bg,
    "--foreground": th.fg,
    "--surface": mix(th.fg, dark ? 5 : 4, th.bg),
    "--surface-secondary": mix(th.fg, 8, th.bg),
    "--surface-tertiary": mix(th.fg, 11, th.bg),
    "--overlay": dark ? mix(th.fg, 7, th.bg) : th.bg,
    "--muted": mix(th.fg, 64, th.bg),
    "--default": mix(th.fg, 9, th.bg),
    "--default-foreground": th.fg,
    "--field-background": mix(th.fg, 6, th.bg),
    "--field-foreground": th.fg,
    "--segment": mix(th.fg, 14, th.bg),
    "--segment-foreground": th.fg,
    "--border": mix(th.fg, 14, th.bg),
    "--separator": mix(th.fg, 10, th.bg),
    "--accent": blue,
    "--accent-2": th.accent && th.accent2 ? th.accent2 : blue,
    "--accent-foreground": th.bg,
    "--success": pal(2, th.fg),
    "--success-foreground": th.bg,
    "--warning": yellow,
    "--warning-foreground": th.bg,
    "--danger": pal(1, th.fg),
    "--danger-foreground": th.bg,
    "--focus": blue,
    "--link": blue,
  };
  return { dark, vars };
}

/** Puts the page in the terminal's colours (`th`), or back in its own
 *  light or dark ones (null). */
export function applyPageTheme(th: Theme | null) {
  const root = document.documentElement.style;
  if (!th) {
    for (const k of VARS) root.removeProperty(k);
    return;
  }
  for (const [k, v] of Object.entries(themeVars(th).vars)) root.setProperty(k, v);
}
