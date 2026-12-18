import { Activity, Link2, MessagesSquare, Puzzle, Terminal } from "lucide-react";
import type { ReactNode } from "react";
import { t } from "../i18n";

/** The page's places: what happens now, the panes, the group chat, what
 *  this machine shares, and UnifyTerm's plugins (only when there are). */
export type Place = "now" | "panes" | "chat" | "shares" | "ut";
export const PLACES: Place[] = ["now", "panes", "chat", "shares", "ut"];

const ICON: Record<Place, ReactNode> = {
  now: <Activity className="size-[18px]" />,
  panes: <Terminal className="size-[18px]" />,
  chat: <MessagesSquare className="size-[18px]" />,
  shares: <Link2 className="size-[18px]" />,
  ut: <Puzzle className="size-[18px]" />,
};
const label = (p: Place) =>
  ({ now: t("Now", "现在"), panes: "Pane", chat: t("Chat", "群聊"), shares: t("Shares", "分享"), ut: t("UT plugins", "UT 插件") })[p];

type Props = {
  place: Place;
  onPlace: (p: Place) => void;
  /** A number on a place's button: who waits (now), what is unread (chat). */
  badges: Partial<Record<Place, number>>;
  /** The places shown, in their order. */
  places: Place[];
};

function Items({ place, onPlace, badges, places, rail }: Props & { rail: boolean }) {
  const i = Math.max(0, places.indexOf(place));
  return (
    <div
      className={"nav-items relative " + (rail ? "flex flex-col gap-1" : "grid")}
      style={{ ["--i" as string]: i, ["--n" as string]: places.length, gridTemplateColumns: rail ? undefined : `repeat(${places.length}, minmax(0, 1fr))` }}
    >
      <span className={rail ? "nav-ind-rail" : "nav-ind-tabs"} aria-hidden />
      {places.map((p) => {
        const n = badges[p] || 0;
        return (
          <button
            key={p}
            type="button"
            id={"nav-" + p}
            aria-current={p === place ? "page" : undefined}
            aria-label={n ? `${label(p)} · ${n}` : label(p)}
            onClick={() => onPlace(p)}
            className={
              "relative z-[1] flex flex-col items-center justify-center gap-1 text-[11px] leading-none outline-none " +
              "focus-visible:ring-2 focus-visible:ring-focus " +
              (rail ? "h-[54px] w-[52px] rounded-xl " : "h-[52px] rounded-xl ") +
              (p === place ? "text-accent" : "text-muted hover:text-foreground")
            }
          >
            <span className="relative">
              {ICON[p]}
              {n ? (
                <span
                  key={n}
                  className={
                    "badge-bump absolute -top-1.5 -right-2.5 grid h-4 min-w-4 place-items-center rounded-full px-1 text-[10px] font-semibold " +
                    (p === "now" ? "bg-warning text-warning-foreground" : "bg-accent text-accent-foreground")
                  }
                >
                  {n > 99 ? "99+" : n}
                </span>
              ) : null}
            </span>
            <span>{label(p)}</span>
          </button>
        );
      })}
    </div>
  );
}

/** On a wide screen: a strip down the left with the places, and at its
 *  foot the settings and how long the computer takes to answer. */
export function NavRail(props: Props & { foot: ReactNode }) {
  return (
    <nav id="rail" aria-label={t("Places", "地方")} className="flex w-16 shrink-0 flex-col items-center gap-3 border-r border-separator py-3 pt-[calc(env(safe-area-inset-top)+12px)]">
      <span className="mb-1 grid size-9 place-items-center rounded-xl border border-border text-foreground" aria-hidden>
        <Terminal className="size-4" />
      </span>
      <Items {...props} rail />
      <div className="flex-1" />
      {props.foot}
    </nav>
  );
}

/** On a phone: the places along the bottom. */
export function NavTabs(props: Props) {
  return (
    <nav id="tabs" aria-label={t("Places", "地方")} className="bar nav-bar shrink-0 border-t border-separator bg-background/90 px-2 pt-1 pb-[calc(env(safe-area-inset-bottom)+4px)] backdrop-blur">
      <Items {...props} rail={false} />
    </nav>
  );
}
