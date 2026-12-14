// The terminal's themes, in their groups, each with a swatch of its colours:
// a sheet opened from the gear menu (`/api/theme`'s `themes`).
import { Button } from "@heroui/react";
import { Check } from "lucide-react";
import type { ReactNode } from "react";
import type { Theme, ThemeRow } from "../api";
import { t } from "../i18n";
import { Sheet } from "./Sheets";

const NAMES: Record<string, string> = {
  "paper-dark": "Paper Dark",
  paper: "Paper",
  terminal: "Terminal",
  "tokyo-night": "Tokyo Night",
  "tokyo-day": "Tokyo Day",
  nord: "Nord",
  "gruvbox-dark": "Gruvbox Dark",
  "catppuccin-mocha": "Catppuccin Mocha",
  dracula: "Dracula",
  prism: "Prism",
  citrus: "Citrus",
  aurora: "Aurora",
  "synth-day": "Synth Day",
  "y2k-sky": "Y2K Sky",
  "y2k-candy": "Y2K Candy",
  "y2k-goth": "Y2K Goth",
  "y2k-netcafe": "Y2K Netcafe",
};

/** A theme's name as the page writes it: a built-in one's title, the
 *  user's own as it is. */
export function themeLabel(name: string) {
  return NAMES[name] || name;
}

/** A group's title in the page's language; one the page does not know
 *  (a newer server's) by the title the server gives. */
function groupLabel(id: string, title: string) {
  switch (id) {
    case "keepane":
      return t("keepane's own", "keepane 自己的");
    case "classic":
      return t("Classics", "经典配色");
    case "two-accents":
      return t("Two accents", "双色渐变");
    case "y2k":
      return "Y2K";
    case "own":
      return t("Yours (theme-path)", "你自己的（theme-path）");
    default:
      return title;
  }
}

/** The rows to list: the server's, or, from a server before 1.14, each
 *  name in one group with no colours. */
function rowsOf(theme: Theme): ThemeRow[] {
  if (theme.themes?.length) return theme.themes;
  return theme.names.map((name) => ({ name, group: "", title: "", paper: null, bar: null, accent: null, accent2: null }));
}

/** A theme at a glance: its paper, its bar along the bottom, its accent
 *  (a sweep into the second when it has one). Dashed and empty for one
 *  whose colours are the terminal's own. */
function Swatch({ row }: { row: ThemeRow }) {
  if (!row.paper) {
    return <span aria-hidden className="h-6 w-9 shrink-0 rounded-md border border-dashed border-current opacity-50" />;
  }
  const accent = row.accent2 ? `linear-gradient(135deg, ${row.accent}, ${row.accent2})` : (row.accent ?? undefined);
  return (
    <span
      aria-hidden
      className="relative h-6 w-9 shrink-0 overflow-hidden rounded-md ring-1 ring-black/15 dark:ring-white/20"
      style={{ background: row.paper }}
    >
      {accent ? <span className="absolute left-1.5 top-1.5 size-2.5 rounded-full" style={{ background: accent }} /> : null}
      {row.bar ? <span className="absolute inset-x-0 bottom-0 h-1.5" style={{ background: row.bar }} /> : null}
    </span>
  );
}

/** Every theme, under its group's title; a tap sets it at once (the
 *  computer's too) and the sheet stays, to try another. */
export function ThemeSheet({
  open,
  onClose,
  theme,
  onPick,
}: {
  open: boolean;
  onClose: () => void;
  theme: Theme;
  onPick: (name: string) => void;
}) {
  const out: ReactNode[] = [];
  let group: string | null = null;
  for (const row of rowsOf(theme)) {
    if (row.group !== group) {
      group = row.group;
      if (group) {
        out.push(
          <div key={"g" + group} className="mt-3 px-2 text-xs font-semibold tracking-wide text-muted first:mt-0">
            {groupLabel(row.group, row.title)}
          </div>,
        );
      }
    }
    const on = row.name === theme.name;
    out.push(
      <Button
        key={row.name}
        fullWidth
        variant={on ? "secondary" : "ghost"}
        className="justify-start gap-3"
        aria-pressed={on}
        onPress={() => onPick(row.name)}
      >
        <Swatch row={row} />
        <span className="min-w-0 flex-1 truncate text-left">{themeLabel(row.name)}</span>
        {on ? <Check className="size-4 shrink-0 text-accent" /> : null}
      </Button>,
    );
  }
  return (
    <Sheet open={open} onClose={onClose} title={t("Terminal theme (the computer's too)", "终端主题（电脑上也会变）")}>
      <div className="flex flex-col gap-0.5 pb-2">{out}</div>
    </Sheet>
  );
}
