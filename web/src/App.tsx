import { Button, Chip, Dropdown, Header, Label, Separator, Toast, toast } from "@heroui/react";
import { setVoice, voiceOf } from "./components/Voice";
import { HttpsSheet, httpsOffered, useHttpsUpgrade } from "./components/Https";
import {
  Check,
  ChevronRight,
  Cloud,
  Droplets,
  Hand,
  Languages,
  Laptop,
  Moon,
  MousePointerClick,
  Palette,
  PanelLeftClose,
  PanelLeftOpen,
  PenTool,
  Plus,
  Rows3,
  Settings as Gear,
  ShieldCheck,
  Smile,
  Sparkles,
  Square,
  SquareTerminal,
  Sun,
  SwatchBook,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { getJson, key, keptPane, post, q, startPlace, type DoneItem, type Info, type Pane, type Renamed } from "./api";
import {
  useDone,
  useFullscreen,
  useLatency,
  useMedia,
  EDGE,
  usePageMode,
  usePageStyle,
  usePanes,
  useStored,
  useTermTheme,
  useViewportHeight,
  type Mode,
  type PageStyle,
} from "./hooks";
import { dropDrafts } from "./draft";
import { headOf, where } from "./format";
import { lang as currentLang, setLang, t, type Lang } from "./i18n";
import { Latency } from "./components/Status";
import { NavRail, NavTabs, PLACES, type Place } from "./components/Nav";
import { PluginsView } from "./components/Plugins";
import { usePluginsAvailable } from "./plugins/available";
import { NowView, waits } from "./components/Now";
import { PaneList, PaneRail } from "./components/PaneList";
import { PaneView } from "./components/PaneView";
import { ConfirmClose, InboxSheet, RenameDialog, Switcher } from "./components/Sheets";
import { ChatView, useChatUnread } from "./components/Chat";
import { SharesView } from "./components/Shares";
import { Divider, useColumnWidth, widthStyle } from "./components/Divider";
import { ThemeSheet, themeLabel } from "./components/Themes";
import { store, stored } from "./format";

/** A swipe: at least this far across, in px, within this long, in ms. */
const SWIPE_PX = 70;
const SWIPE_MS = 800;
/** How long an edge swipe waits for the system's own back, in ms. */
const SYSTEM_BACK_MS = 350;
/** The lines of each pane a cell of the grid shows. */
const GRID_LINES = 4;
/** The pane list's column on a wide page, its border dragged (its own width: the classes'). */
const LIST_COLUMN = { name: "list", width: 340, min: 240, max: 640 };

/** The place the address names (`v=`), else the one the page was on last time; before places, the chat or the
 *  shares if one of them was left open, else what happens now. */
function placeAtStart(): Place {
  if (startPlace) {
    store("keepane-place", startPlace);
    return startPlace as Place;
  }
  const p = stored<string | null>("keepane-place", null);
  if (p && (PLACES as string[]).includes(p)) return p as Place;
  if (stored<boolean>("keepane-chat", false)) return "chat";
  if (stored<boolean>("keepane-shares", false)) return "shares";
  return "now";
}

/** Worked out once, as the page loads (an address's `v=` is stored then,
 *  not again on every draw over what the person picked since). */
const START_PLACE = placeAtStart();

/** How the part of the page that changes comes in: a pane pushed in (a
 *  phone), the list back (a phone), another pane beside the list, another
 *  place. Its number makes the same way again play again. */
type Enter = { how: "push" | "pop" | "swap" | "place"; n: number };

export default function App() {
  useViewportHeight();
  const wide = useMedia("(min-width: 960px)");
  const [listWidth, setListWidth] = useColumnWidth(LIST_COLUMN);
  const [info, setInfo] = useState<Info | null>(null);
  const [fatal, setFatal] = useState<string | null>(null);
  const [current, setCurrent] = useState<string | null>(null);
  const [placeStored, setPlaceStored] = useStored<Place>("keepane-place", START_PLACE);
  // UnifyTerm's plugins: a place only while there are (asked now and then).
  const plugins = usePluginsAvailable(!!info);
  // Not known yet and the place shown: its button is there with it.
  const places = PLACES.filter((p) => p !== "ut" || plugins || (plugins === null && placeStored === "ut"));
  // Plugins kept as the last place and not known yet: shown, they say so.
  const place = (PLACES as string[]).includes(placeStored) && (placeStored !== "ut" || plugins !== false) ? placeStored : "now";
  const [enter, setEnter] = useState<Enter>({ how: "place", n: 0 });
  const play = (how: Enter["how"]) => setEnter((e) => ({ how, n: e.n + 1 }));
  // The list as a list or a grid (kept on this device); shown as a grid,
  // each pane's last lines come with it.
  const [view, setView] = useStored<string>("keepane-view", "list");
  const grid = view === "grid";
  const [railStored, setRail] = useStored<boolean>("keepane-rail", false);
  const rail = wide && !!railStored;
  // Full screen: only the pane's screen and its input are left, over the
  // whole screen where the browser can (elsewhere, over the whole page).
  const [focus, setFocus] = useState(false);
  const panesPlace = place === "now" || place === "panes";
  const showList = panesPlace && (wide || !current) && !(focus && current);
  const unread = useChatUnread(!!info && place !== "chat");
  // Asked for in every place: the places' badges need who waits.
  const { panes, error, reload } = usePanes(!!info, grid && showList && !rail && place === "panes" ? GRID_LINES : 0);
  // A pane closed: what was left in its box goes too.
  useEffect(() => void (panes && dropDrafts(panes.map((p) => p.id))), [panes]);
  const term = useTermTheme();
  const page = usePageMode(term.theme);
  const look = usePageStyle();
  // The language is kept in i18n; this state only redraws the page when it changes.
  const [lang, setLangState] = useState<Lang>(currentLang);
  const latency = useLatency(!!info);
  // Leaving the browser's full screen (its Escape, a swipe) leaves it too.
  const fs = useFullscreen(() => setFocus(false));
  const setFocused = (on: boolean) => {
    setFocus(on);
    if (fs.can && fs.on !== on) fs.toggle();
  };
  // Back to the list: out of it.
  useEffect(() => {
    if (!current) {
      setFocus(false);
      if (fs.on) fs.toggle();
    }
    // fs changes as it goes in and out; only leaving the pane matters here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [current]);
  const [switcher, setSwitcher] = useState(false);
  const [inbox, setInbox] = useState<string | null>(null);
  const [ask, setAsk] = useState<{
    title: string;
    value: string;
    kind: Renamed | "new";
    pane: string;
    placeholder?: string;
    ok?: string;
  } | null>(null);
  const [done, setDone] = useState<{ item: DoneItem; more: number } | null>(null);
  const unseen = useRef(0);

  // Going from pane to pane: Back (the phone's, or the page's) goes to the list.
  const wideNow = useRef(wide);
  wideNow.current = wide;
  const open = useCallback((id: string, push = true) => {
    setCurrent(id);
    if (push) history.pushState({ pane: id }, "");
    play(wideNow.current ? "swap" : "push");
  }, []);
  const go = useCallback((id: string) => {
    setCurrent(id);
    history.replaceState({ pane: id }, "");
    play("swap");
  }, []);
  useEffect(() => {
    const on = (e: PopStateEvent) => {
      const id = e.state && e.state.pane ? e.state.pane : null;
      setCurrent((was) => {
        if (was && !id) play("pop");
        return id;
      });
    };
    addEventListener("popstate", on);
    return () => removeEventListener("popstate", on);
  }, []);
  const back = () => {
    if (history.state && history.state.pane) history.back();
    else {
      setCurrent(null);
      play("pop");
    }
  };
  const goPlace = (p: Place) => {
    // The list folded to a strip, and a place of the list asked for: it
    // unfolds, to show that place (the strip is the same for both).
    if (rail && (p === "now" || p === "panes")) {
      setRail(false);
      if (p === place) return;
    }
    if (p === place && !(current && !wide && (p === "now" || p === "panes"))) return;
    setPlaceStored(p);
    // On a phone a place starts at its top: out of the pane.
    // (Back through the history, as Back would: no second entry of the list
    // left behind it.)
    if (!wide && current) {
      if (history.state && history.state.pane) history.back();
      else setCurrent(null);
    }
    play("place");
  };

  useEffect(() => {
    (async () => {
      try {
        const i = await getJson<Info>("/api/info");
        setInfo(i);
        setVoice(voiceOf(i));
        document.title = `keepane · ${i.host}`;
        if (keptPane) setCurrent(keptPane);
        else history.replaceState({}, "");
      } catch (e) {
        setFatal((e as Error).message);
      }
    })();
  }, [open]);

  // A pane done (`done-events` on the computer): a banner to tap, a short
  // sound and a buzz, and the count in the tab's title until the page is touched.
  const audio = useRef<AudioContext | null>(null);
  useEffect(() => {
    const on = () => {
      unseen.current = 0;
      if (info) document.title = `keepane · ${info.host}`;
      if (!audio.current) {
        try {
          const A = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
          audio.current = new A();
        } catch {
          /* no sound here */
        }
      }
    };
    document.addEventListener("pointerdown", on, { passive: true });
    return () => document.removeEventListener("pointerdown", on);
  }, [info]);
  const doneLog = useDone((d) => {
    const last = d.done[d.done.length - 1];
    setDone({ item: last, more: d.done.length - 1 });
    const a = audio.current;
    if (a) {
      try {
        const o = a.createOscillator();
        const g = a.createGain();
        o.frequency.value = 880;
        g.gain.value = 0.06;
        o.connect(g);
        g.connect(a.destination);
        o.start();
        o.stop(a.currentTime + 0.15);
      } catch {
        /* no sound */
      }
    }
    navigator.vibrate?.([120, 60, 120]);
    unseen.current += d.done.length;
    if (info) document.title = `(${unseen.current}) keepane · ${info.host}`;
  });
  useEffect(() => {
    if (!done) return;
    const id = window.setTimeout(() => setDone(null), 8000);
    return () => clearTimeout(id);
  }, [done]);

  const rename = (kind: Renamed, p: Pane) =>
    setAsk(
      kind === "pane"
        ? {
            kind,
            pane: p.id,
            value: p.name,
            title: t("Rename the pane", "重命名 pane"),
            placeholder: t("letters, digits, - and _; empty: no name", "字母、数字、- 和 _；留空即去掉名字"),
          }
        : {
            kind,
            pane: p.id,
            value: kind === "session" ? p.session : p.windowName,
            title: kind === "session" ? t("Rename the session", "重命名 session") : t("Rename the window", "重命名窗口"),
          },
    );
  const renamed = async (name: string | null) => {
    const a = ask;
    setAsk(null);
    if (a?.kind === "new" && name !== null) return made("/api/new-session", name);
    // An empty name takes a pane's away; a session and a window keep theirs.
    if (!a || name === null || name === a.value || (!name && a.kind !== "pane")) return;
    try {
      await post(`/api/action?pane=${q(a.pane)}&do=rename-${a.kind}`, name);
      await reload();
      toast.success(t("Renamed", "已重命名"));
    } catch (e) {
      toast.danger((e as Error).message);
    }
  };

  const list = panes ?? [];
  const waiting = list.filter(waits);

  // A pane's menu entries that act on the computer (from the list).
  const [closing, setClosing] = useState<Pane | null>(null);
  // What the dialog names, kept while it fades out after the answer.
  const named = useRef<Pane | null>(null);
  if (closing) named.current = closing;
  // Something that makes a pane (a window, a split, a session): done, the
  // new pane is opened.
  const made = async (url: string, body?: string) => {
    try {
      const before = new Set(list.map((x) => x.id));
      await post(url, body);
      const now = await getJson<Pane[]>("/api/panes");
      await reload();
      const p = now.find((x) => !before.has(x.id));
      if (p) (wide && current ? go : open)(p.id);
    } catch (e) {
      toast.danger((e as Error).message);
    }
  };
  const newSession = () =>
    setAsk({
      kind: "new",
      pane: "",
      value: "",
      title: t("New session", "新 session"),
      placeholder: t("Its name (may be left empty)", "名字（可以不填）"),
      ok: t("Start", "新建"),
    });
  const paneAction = async (p: Pane, what: string) => {
    if (what === "kill-pane") return setClosing(p);
    if (what.startsWith("mode:")) {
      const m = what.slice(5);
      try {
        await post(`/api/action?pane=${q(p.id)}&do=mode&mode=${m}`);
        await reload();
        toast.success(t(`${headOf(p)}: ${m} mode`, `${headOf(p)}：${m} 模式`), { timeout: 2000 });
      } catch (e) {
        toast.danger((e as Error).message);
      }
      return;
    }
    return made(`/api/action?pane=${q(p.id)}&do=${what}`);
  };
  const closed = async (yes: boolean) => {
    const p = closing;
    setClosing(null);
    if (!yes || !p) return;
    try {
      await post(`/api/action?pane=${q(p.id)}&do=kill-pane`);
      await reload();
      if (current === p.id) back();
    } catch (e) {
      toast.danger((e as Error).message);
    }
  };

  // On a wide screen, from the keyboard: J and K go down and up the panes
  // (who waits first, as listed), whatever has the focus but a box.
  useEffect(() => {
    if (!wide) return;
    const on = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.defaultPrevented) return;
      const el = e.target as HTMLElement | null;
      if (el && el.closest("input, textarea, select, [contenteditable=true], [role=dialog], [role=menu]")) return;
      const k = e.key.toLowerCase();
      if (k !== "j" && k !== "k") return;
      const order = [...waiting, ...list.filter((p) => !waits(p))];
      if (!order.length) return;
      const i = order.findIndex((p) => p.id === current);
      const next = order[i < 0 ? 0 : (i + (k === "j" ? 1 : order.length - 1)) % order.length];
      e.preventDefault();
      if (!panesPlace) setPlaceStored("panes");
      (current ? go : open)(next.id);
      window.setTimeout(() => document.querySelector(`[data-pane="${next.id}"], [data-work="${next.id}"]`)?.scrollIntoView({ block: "nearest" }));
    };
    addEventListener("keydown", on);
    return () => removeEventListener("keydown", on);
  });

  // On a wide screen the list folds down to a strip (kept on this device):
  // its button, a swipe left on the list, a swipe right on the strip.
  const swipe = useRef<{ x: number; y: number; at: number; onList: boolean } | null>(null);
  const onTouchStart = (e: React.TouchEvent) => {
    if (!wide || e.touches.length !== 1) return void (swipe.current = null);
    const t0 = e.touches[0];
    const onList = !!(e.target as HTMLElement).closest("aside");
    swipe.current = { x: t0.clientX, y: t0.clientY, at: Date.now(), onList };
  };
  const onTouchEnd = (e: React.TouchEvent) => {
    const s = swipe.current;
    swipe.current = null;
    if (!s) return;
    const dx = e.changedTouches[0].clientX - s.x;
    const dy = e.changedTouches[0].clientY - s.y;
    if (Math.abs(dx) < SWIPE_PX || Math.abs(dy) > Math.abs(dx) * 0.6 || Date.now() - s.at > SWIPE_MS) return;
    if (dx < 0 && s.onList && !rail) setRail(true);
    else if (dx > 0 && rail && (s.onList || s.x < EDGE)) setRail(false);
  };
  // On a phone, a swipe right from the left edge inside a pane goes back to
  // the list: read on the whole page, so a pane still sliding in (its left
  // edge not yet under the finger) takes it too. Unless the system's own edge
  // gesture went back already (it goes back in the history too; twice would
  // leave the page): what is open is looked at again a moment later.
  const edge = useRef<{ x: number; y: number; at: number } | null>(null);
  const shownPane = useRef(current);
  shownPane.current = current;
  const onEdgeStart = (e: React.TouchEvent) => {
    const t0 = e.touches[0];
    const inDialog = !!(e.target as HTMLElement).closest?.("[role=dialog], [role=alertdialog], [role=menu]");
    edge.current = !wide && current && e.touches.length === 1 && t0.clientX < EDGE && !inDialog ? { x: t0.clientX, y: t0.clientY, at: Date.now() } : null;
  };
  const onEdgeEnd = (e: React.TouchEvent) => {
    const s = edge.current;
    edge.current = null;
    if (!s) return;
    const dx = e.changedTouches[0].clientX - s.x;
    const dy = e.changedTouches[0].clientY - s.y;
    if (dx < SWIPE_PX || Math.abs(dy) > dx * 0.6 || Date.now() - s.at > SWIPE_MS) return;
    const was = current;
    window.setTimeout(() => {
      if (shownPane.current === was) back();
    }, SYSTEM_BACK_MS);
  };
  const message = fatal || error;
  // The list column has its own menus (right click, long press): not the
  // system's, nor its text selection and copy bar. Only the error stays
  // copyable.
  const noSystemMenu = (e: React.MouseEvent) => {
    if (!(e.target as HTMLElement).closest("[data-copy]")) e.preventDefault();
  };
  const listCol = "thin-scroll min-h-0 overflow-y-auto select-none [-webkit-touch-callout:none] ";

  // On http with keepane's CA there: to https once this device trusts it.
  useHttpsUpgrade(info?.ca, info?.tailnet, key, current);
  const [httpsOpen, setHttpsOpen] = useState(false);
  const [themesOpen, setThemesOpen] = useState(false);
  // The sheet stays open on a pick: the check and the colours say it.
  const pickTheme = async (n: string) => {
    try {
      await term.set(n);
    } catch (e) {
      toast.danger((e as Error).message);
    }
  };
  const settings = (
    <Settings
      lang={lang}
      setLang={(l) => {
        setLang(l);
        setLangState(l);
        if (info) document.title = `keepane · ${info.host}`;
      }}
      mode={page.mode}
      setMode={page.setMode}
      style={look.style}
      setStyle={look.setStyle}
      theme={term.theme.name}
      readOnly={!!info?.readOnly}
      onHttps={httpsOffered(info?.ca) ? () => setHttpsOpen(true) : undefined}
      onThemes={() => setThemesOpen(true)}
    />
  );
  const badges = { now: waiting.length, chat: unread };
  const sessions = new Set(list.map((p) => p.session)).size;
  const enterClass = (how: Enter["how"][]) => (how.includes(enter.how) ? "enter-" + enter.how : "");

  // On a wide screen, at the head of either place of the list: fold it
  // away to a strip.
  const foldButton = (
    <Button id="sidebar-toggle" isIconOnly variant="ghost" size="sm" aria-label={t("Fold the list away", "收起列表")} aria-expanded onPress={() => setRail(true)}>
      <PanelLeftClose className="size-4.5" />
    </Button>
  );

  // The list column's head: this machine, how much it holds, a new session;
  // on a phone the settings too, on a wide screen the fold.
  const listHead = (
    <div className="flex items-center gap-1.5 px-4 pt-[calc(env(safe-area-inset-top)+10px)] pb-1.5">
      <div className="min-w-0 flex-1">
        <div className="truncate font-data text-[15px] font-semibold">{info ? info.host : " "}</div>
        <div className="truncate font-data text-[11.5px] text-muted">
          {panes ? t(`${list.length} panes · ${sessions} sessions`, `${list.length} 个 pane · ${sessions} 个 session`) : " "}
        </div>
      </div>
      {info?.readOnly ? (
        <Chip size="sm" variant="soft" color="warning">
          {t("read-only", "只读")}
        </Chip>
      ) : null}
      {info && !info.readOnly ? (
        <Button id="new-session" isIconOnly variant="ghost" size="sm" className="pointer-coarse:size-11" aria-label={t("New session", "新 session")} onPress={newSession}>
          <Plus className="size-4.5" />
        </Button>
      ) : null}
      {wide ? (
        foldButton
      ) : (
        <>
          <Latency ms={latency} small />
          {settings}
        </>
      )}
    </div>
  );

  const panesArea = (
    <div data-place={place} className="flex min-h-0 min-w-0 flex-1" onTouchStart={onTouchStart} onTouchEnd={onTouchEnd}>
      {showList && rail ? (
        <aside className={listCol + "flex w-14 shrink-0 flex-col items-center border-r border-separator"} onContextMenu={noSystemMenu}>
          <Button
            id="sidebar-toggle"
            isIconOnly
            variant="ghost"
            size="sm"
            className="mt-[calc(env(safe-area-inset-top)+10px)]"
            aria-label={t("Show the list", "展开列表")}
            aria-expanded={false}
            onPress={() => setRail(false)}
          >
            <PanelLeftOpen className="size-4.5" />
          </Button>
          <PaneRail panes={list} current={current} onOpen={(id) => (current ? go(id) : open(id))} />
        </aside>
      ) : showList ? (
        <aside
          key={place}
          aria-label={place === "now" ? t("Now", "现在") : t("Panes", "pane 列表")}
          className={listCol + (wide ? "w-[340px] shrink-0 border-r border-separator xl:w-[380px] " : "flex-1 ") + enterClass(["pop", "place"])}
          style={wide ? widthStyle(listWidth) : undefined}
          data-enter={enter.n}
          onContextMenu={noSystemMenu}
        >
          {place === "panes" ? listHead : null}
          {message ? (
            <p
              data-copy
              className="m-4 rounded-xl bg-danger-soft p-3 text-sm text-danger-soft-foreground select-text [-webkit-touch-callout:default]"
            >
              {message}
            </p>
          ) : null}
          {panes ? (
            place === "now" ? (
              <NowView
                panes={list}
                log={doneLog}
                readOnly={!!info?.readOnly}
                current={current}
                onOpen={(id) => (wide && current ? go(id) : open(id))}
                onAll={() => goPlace("panes")}
                reload={reload}
                head={wide ? foldButton : (
                  <>
                    <Latency ms={latency} small />
                    {settings}
                  </>
                )}
              />
            ) : (
              <PaneList
                panes={list}
                current={current}
                grid={grid}
                lines={GRID_LINES}
                onGrid={(on) => setView(on ? "grid" : "list")}
                theme={term.theme}
                readOnly={!!info?.readOnly}
                onOpen={(id) => (wide && current ? go(id) : open(id))}
                onRename={rename}
                onInbox={setInbox}
                onAction={paneAction}
                keysHint={wide}
              />
            )
          ) : !message ? (
            <div className="flex flex-col gap-2 p-4">
              {[0, 1, 2].map((i) => (
                <div key={i} className="h-14 animate-pulse rounded-xl bg-surface" />
              ))}
            </div>
          ) : null}
        </aside>
      ) : null}
      {showList && !rail && wide ? (
        <Divider column={LIST_COLUMN} side="left" width={listWidth} set={setListWidth} label={t("Width of the list", "列表宽度")} />
      ) : null}
      {current && info ? (
        <div key={current} className={"flex min-h-0 min-w-0 flex-1 " + enterClass(wide ? ["swap"] : ["push"])} data-enter={enter.n}>
          <PaneView
            key={current}
            id={current}
            panes={list}
            readOnly={info.readOnly}
            theme={term.theme}
            wide={wide}
            onBack={back}
            onSwitcher={() => setSwitcher(true)}
            onGo={go}
            onMade={(id) => open(id)}
            reloadPanes={reload}
            onRename={rename}
            onInbox={setInbox}
            status={wide ? null : <Latency ms={latency} />}
            focus={focus}
            onFocus={setFocused}
          />
        </div>
      ) : wide ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-3 text-center text-muted">
          <span className="grid size-14 place-items-center rounded-2xl bg-surface">
            <MousePointerClick className="size-6" />
          </span>
          <p className="text-sm">{t("Pick a pane on the left.", "在左边选一个 pane。")}</p>
        </div>
      ) : null}
    </div>
  );

  const body =
    place === "shares" && info ? (
      <div key="shares" data-place="shares" className={"flex min-h-0 min-w-0 flex-1 flex-col pt-[env(safe-area-inset-top)] " + enterClass(["place"])}>
        <SharesView wide={wide} readOnly={info.readOnly} />
      </div>
    ) : place === "ut" && info ? (
      <div key="ut" data-place="ut" className={"flex min-h-0 min-w-0 flex-1 flex-col pt-[env(safe-area-inset-top)] " + enterClass(["place"])}>
        <PluginsView wide={wide} readOnly={info.readOnly} theme={term.theme} />
      </div>
    ) : place === "chat" && info ? (
      <div key="chat" data-place="chat" className={"flex min-h-0 min-w-0 flex-1 flex-col pt-[env(safe-area-inset-top)] " + enterClass(["place"])}>
        <ChatView wide={wide} readOnly={info.readOnly} />
      </div>
    ) : (
      panesArea
    );
  // On a phone the places run along the bottom, except inside a pane.
  const tabs = !wide && !(panesPlace && current);

  return (
    <div
      // `overflow-x-clip`: what slides in (a pane, a place) is outside the
      // screen while it moves; no sideways scroll for it meanwhile.
      className={"flex h-full overflow-x-clip bg-background text-foreground " + (wide ? "flex-row" : "flex-col")}
      onTouchStart={onEdgeStart}
      onTouchEnd={onEdgeEnd}
    >
      <Toast.Provider placement={wide ? "bottom end" : "top"} />
      {/* The hand-drawn style's pencil: lines that shake a little (styles.css). */}
      <svg width="0" height="0" className="absolute" aria-hidden>
        <filter id="kp-rough" x="-20%" y="-20%" width="140%" height="140%">
          <feTurbulence type="fractalNoise" baseFrequency="0.06" numOctaves="2" seed="4" />
          <feDisplacementMap in="SourceGraphic" scale="1.6" />
        </filter>
      </svg>
      {wide && !(focus && current) ? (
        <NavRail
          place={place}
          onPlace={goPlace}
          badges={badges}
          places={places}
          foot={
            <div className="flex flex-col items-center gap-2">
              {settings}
              <Latency ms={latency} small />
            </div>
          }
        />
      ) : null}
      {body}
      {tabs ? <NavTabs place={place} onPlace={goPlace} badges={badges} places={places} /> : null}

      {done ? (
        <button
          type="button"
          className="drop-in fixed top-[calc(env(safe-area-inset-top)+12px)] left-1/2 z-50 w-[min(560px,calc(100%-24px))] -translate-x-1/2 rounded-2xl border border-success/40 bg-overlay p-3.5 text-left shadow-xl"
          onClick={() => {
            const p = done.item.pane;
            setDone(null);
            if (p && list.some((x) => x.id === p)) {
              if (!panesPlace) setPlaceStored("panes");
              (current ? go : open)(p);
            }
          }}
        >
          <div className="flex items-center gap-2 text-sm font-medium">
            <Check className="size-4 text-success" />
            <span className="min-w-0 flex-1">
              {done.item.text}
              {done.more > 0 ? <span className="text-muted">{t(` (and ${done.more} more)`, `（还有 ${done.more} 条）`)}</span> : null}
            </span>
          </div>
          {done.item.output?.length ? (
            <pre className="mt-2 max-h-[5.4em] overflow-hidden font-term text-xs whitespace-pre-wrap text-muted [overflow-wrap:anywhere]">
              {done.item.output.slice(-3).join("\n")}
            </pre>
          ) : null}
        </button>
      ) : null}

      <Switcher open={switcher} onClose={() => setSwitcher(false)} panes={list} current={current} onPick={go} />
      <InboxSheet pane={inbox} onClose={() => setInbox(null)} panes={list} readOnly={!!info?.readOnly} />
      <RenameDialog ask={ask} onDone={renamed} />
      {info?.ca ? <HttpsSheet open={httpsOpen} onClose={() => setHttpsOpen(false)} fingerprint={info.ca} /> : null}
      <ThemeSheet open={themesOpen} onClose={() => setThemesOpen(false)} theme={term.theme} onPick={pickTheme} />
      <ConfirmClose
        open={!!closing}
        onDone={closed}
        what={named.current ? `${headOf(named.current)} · ${where(named.current)}` : undefined}
        program={named.current?.command}
      />
    </div>
  );
}

function Settings({
  lang,
  setLang,
  mode,
  setMode,
  style,
  setStyle,
  theme,
  readOnly,
  onHttps,
  onThemes,
}: {
  lang: Lang;
  setLang: (l: Lang) => void;
  mode: Mode;
  setMode: (m: Mode) => void;
  style: PageStyle;
  setStyle: (s: PageStyle) => void;
  theme: string;
  readOnly: boolean;
  /** HTTPS by keepane's CA is there and the page is not on it: how to. */
  onHttps?: () => void;
  /** Open the list of the terminal's themes. */
  onThemes: () => void;
}) {
  // The one place for how the page looks: its colours (the terminal's, its
  // own light or dark, the system's), its style (shapes, depth, motion;
  // never a colour), the language, the terminal's theme.
  return (
    <Dropdown>
      <Button id="settings" isIconOnly variant="ghost" size="sm" className="pointer-coarse:size-11" aria-label={t("Appearance", "外观")}>
        <Gear className="size-4.5" />
      </Button>
      <Dropdown.Popover placement="bottom end" className="min-w-60">
        <Dropdown.Menu
          onAction={(k) => {
            const key = String(k);
            if (key.startsWith("mode:")) setMode(key.slice(5) as Mode);
            else if (key.startsWith("style:")) setStyle(key.slice(6) as PageStyle);
            else if (key.startsWith("lang:")) setLang(key.slice(5) as Lang);
            else if (key === "themes") onThemes();
            else if (key === "https") onHttps?.();
          }}
        >
          {onHttps ? (
            <Dropdown.Section>
              <Dropdown.Item key="https" id="https" textValue={t("HTTPS: install the certificate", "HTTPS：装证书")}>
                <ShieldCheck className="size-4 text-success" />
                <Label>{t("HTTPS: install the certificate", "HTTPS：装证书")}</Label>
              </Dropdown.Item>
            </Dropdown.Section>
          ) : null}
          {onHttps ? <Separator /> : null}
          <Dropdown.Section>
            <Header>{t("This page's colours", "页面配色")}</Header>
            {(
              [
                ["term", t("The terminal's theme", "跟随终端主题"), SwatchBook],
                ["light", t("Light", "日间"), Sun],
                ["dark", t("Dark", "夜间"), Moon],
                ["system", t("Like the system", "跟随系统"), Laptop],
              ] as const
            ).map(([m, label, I]) => (
              <Dropdown.Item key={m} id={"mode:" + m} textValue={label}>
                <I className="size-4" />
                <Label>{label}</Label>
                {mode === m ? <Check className="ml-auto size-4 text-accent" /> : null}
              </Dropdown.Item>
            ))}
          </Dropdown.Section>
          <Separator />
          <Dropdown.Section>
            <Header>{t("This page's style", "页面样式")}</Header>
            {(
              [
                ["default", t("Default", "默认"), Square],
                ["clean", t("Clean", "清爽"), Sparkles],
                ["compact", t("Compact", "紧凑"), Rows3],
                ["lively", t("Lively", "活泼"), Smile],
                ["glass", t("Liquid glass", "液态玻璃"), Droplets],
                ["tactile", t("Tactile", "强交互"), Hand],
                ["sketch", t("Hand-drawn", "手绘"), PenTool],
                ["tui", t("Terminal", "终端"), SquareTerminal],
                ["soft", t("Soft relief", "柔光浮雕"), Cloud],
              ] as const
            ).map(([s, label, I]) => (
              <Dropdown.Item key={s} id={"style:" + s} textValue={label}>
                <I className="size-4" />
                <Label>{label}</Label>
                {style === s ? <Check className="ml-auto size-4 text-accent" /> : null}
              </Dropdown.Item>
            ))}
          </Dropdown.Section>
          <Separator />
          <Dropdown.Section>
            <Header>{t("Language", "语言")}</Header>
            {(
              [
                ["system", t("Like the system", "跟随系统")],
                ["zh", "中文"],
                ["en", "English"],
              ] as const
            ).map(([l, label]) => (
              <Dropdown.Item key={l} id={"lang:" + l} textValue={label}>
                <Languages className="size-4" />
                <Label>{label}</Label>
                {lang === l ? <Check className="ml-auto size-4 text-accent" /> : null}
              </Dropdown.Item>
            ))}
          </Dropdown.Section>
          {readOnly ? null : <Separator />}
          {readOnly ? null : (
            <Dropdown.Section>
              <Dropdown.Item key="themes" id="themes" textValue={t(`Terminal theme: ${themeLabel(theme)}`, `终端主题：${themeLabel(theme)}`)}>
                <Palette className="size-4" />
                <Label>
                  {t("Terminal theme: ", "终端主题：")}
                  {themeLabel(theme)}
                </Label>
                <ChevronRight className="ml-auto size-4 text-muted" />
              </Dropdown.Item>
            </Dropdown.Section>
          )}
        </Dropdown.Menu>
      </Dropdown.Popover>
    </Dropdown>
  );
}
