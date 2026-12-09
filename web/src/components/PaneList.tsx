import { Chip } from "@heroui/react";
import {
  BellRing,
  Bot,
  Circle,
  ChevronDown,
  ChevronRight,
  Columns2,
  Inbox,
  LayoutGrid,
  List,
  Moon,
  PanelBottom,
  Plus,
  RotateCcw,
  Rows2,
  SquareArrowOutUpRight,
  SquarePen,
  SquareTerminal,
  Tag,
  Terminal,
  X,
} from "lucide-react";
import { useMemo, useState } from "react";
import { ContextMenu, useContextPress, type MenuAt, type MenuEntry } from "./ContextMenu";
import type { Agent, Pane, Renamed, Theme } from "../api";
import { bounced, headOf, quietFor, stateOf, under } from "../format";
import { useStored } from "../hooks";
import { t } from "../i18n";

const sKey = (p: Pane) => `s ${p.session}`;

type Props = {
  panes: Pane[];
  current: string | null;
  /** Shown as a grid: a cell per pane, its last `lines` lines in it, in the
   *  terminal's colours (`theme`); `onGrid` switches. */
  grid: boolean;
  lines: number;
  onGrid: (on: boolean) => void;
  theme: Theme;
  readOnly: boolean;
  onOpen: (id: string) => void;
  onRename: (kind: Renamed, pane: Pane) => void;
  onInbox: (id: string) => void;
  /** A pane's menu entry that acts on the computer: split, new window, close. */
  onAction: (pane: Pane, what: string) => void;
  /** Under the list: the keys that move between panes and answer (a wide screen). */
  keysHint?: boolean;
};

/** Every pane, as keepane holds them: each session, its windows, their panes
 *  (`list-panes -a` gives them in that order). Folded sessions and windows
 *  are kept on this device. As a grid, each session's panes are cells side
 *  by side, each naming its window (windows do not fold there). */
export function PaneList({ panes, current, grid, lines, onGrid, theme, readOnly, onOpen, onRename, onInbox, onAction, keysHint }: Props) {
  const [foldedList, setFolded] = useStored<string[]>("keepane-folded", []);
  const folded = useMemo(() => new Set(foldedList), [foldedList]);
  // Folded or unfolded: a tap on its row (a bouncing tap once), or its
  // menu's entry (picked, never a bounce).
  const toggle = (k: string) => {
    if (!bounced("fold " + k)) flip(k);
  };
  const flip = (k: string) => {
    const next = new Set(folded);
    if (next.has(k)) next.delete(k);
    else next.add(k);
    setFolded([...next]);
  };
  // Right click or long press: a menu of what can be done there.
  const [menu, setMenu] = useState<MenuAt | null>(null);
  const paneMenu = (p: Pane, x: number, y: number) => {
    const items: MenuEntry[] = [
      { id: "open", label: t("Open", "打开"), icon: <SquareArrowOutUpRight className="size-4" /> },
      { id: "inbox", label: t("Inbox", "收件箱"), icon: <Inbox className="size-4" /> },
    ];
    if (!readOnly)
      items.push(
        { id: "split-h", label: t("Split left | right", "左右分屏"), icon: <Columns2 className="size-4" /> },
        { id: "split-v", label: t("Split top / bottom", "上下分屏"), icon: <Rows2 className="size-4" /> },
        { id: "new-window", label: t("New window", "新窗口"), icon: <Plus className="size-4" /> },
        { id: "rename-pane", label: t("Rename this pane", "重命名这个 pane"), icon: <Tag className="size-4" /> },
        { id: "rename-window", label: t("Rename its window", "重命名所在窗口"), icon: <SquarePen className="size-4" /> },
        { id: "rename-session", label: t("Rename its session", "重命名所在 session"), icon: <PanelBottom className="size-4" /> },
        { id: "kill-pane", label: t("Close this pane", "关闭这个 pane"), icon: <X className="size-4" />, danger: true },
      );
    // Its program ended: run it again.
    if (!readOnly && p.dead)
      items.splice(1, 0, { id: "respawn", label: t("Run it again", "重新运行"), icon: <RotateCcw className="size-4" /> });
    // What it does with the messages it gets.
    if (!readOnly) {
      const mode = p.mode || "normal";
      items.push(
        { id: "mode:normal", label: t("normal: leaves them waiting", "normal：消息留着等"), icon: <Circle className="size-4" />, section: t("Messages it gets", "收到的消息"), checked: mode === "normal" },
        { id: "mode:shell", label: t("shell: runs them at its prompt", "shell：在提示符下执行"), icon: <SquareTerminal className="size-4" />, checked: mode === "shell" },
        { id: "mode:ai", label: t("ai: hands them to its agent", "ai：交给 agent"), icon: <Bot className="size-4" />, checked: mode === "ai" },
      );
    }
    setMenu({
      x,
      y,
      title: `${headOf(p)} · ${p.session}:${p.window}.${p.pane}`,
      items,
      onPick: (k) => {
        if (k === "open") onOpen(p.id);
        else if (k === "inbox") onInbox(p.id);
        else if (k === "rename-pane") onRename("pane", p);
        else if (k === "rename-window") onRename("window", p);
        else if (k === "rename-session") onRename("session", p);
        else onAction(p, k);
      },
    });
  };
  const groupMenu = (p: Pane, x: number, y: number) => {
    const key = sKey(p);
    const items: MenuEntry[] = [];
    if (!readOnly)
      items.push({ id: "rename", label: t("Rename", "重命名"), icon: <SquarePen className="size-4" /> });
    items.push(
      folded.has(key)
        ? { id: "toggle", label: t("Unfold", "展开"), icon: <ChevronDown className="size-4" /> }
        : { id: "toggle", label: t("Fold", "折叠"), icon: <ChevronRight className="size-4" /> },
    );
    setMenu({
      x,
      y,
      title: p.session,
      items,
      onPick: (k) => {
        if (k === "rename") onRename("session", p);
        else if (k === "toggle") flip(key);
      },
    });
  };

  // How much each session holds, and the directory most of its
  // panes are in (said once on its line; a pane elsewhere says its own).
  const count = useMemo(() => {
    const m = new Map<string, { windows: Set<number>; panes: number; paths: Map<string, number> }>();
    for (const p of panes) {
      const s = m.get(sKey(p)) || { windows: new Set(), panes: 0, paths: new Map() };
      s.windows.add(p.window);
      s.panes++;
      if (p.path) s.paths.set(p.path, (s.paths.get(p.path) || 0) + 1);
      m.set(sKey(p), s);
    }
    return { s: m };
  }, [panes]);
  const home = (p: Pane) => {
    let best = "";
    let most = 0;
    for (const [path, n] of count.s.get(sKey(p))!.paths) if (n > most) [best, most] = [path, n];
    return best;
  };

  if (!panes.length) {
    return (
      <div className="flex flex-col items-center gap-2 px-6 py-16 text-center text-muted">
        <Terminal className="size-8 opacity-60" />
        <p>{t("No panes.", "没有 pane。")}</p>
      </div>
    );
  }

  const out: React.ReactNode[] = [];
  let lastSession: string | null = null;
  // The grid's cells of the session being read, put in once it ends.
  let cells: React.ReactNode[] = [];
  const endCells = () => {
    if (cells.length)
      out.push(
        <div key={`g ${lastSession}`} data-grid={lastSession} className="grid grid-cols-[repeat(auto-fill,minmax(150px,1fr))] gap-2">
          {cells}
        </div>,
      );
    cells = [];
  };
  // Who waits on the person comes first, on its own (not again below).
  const waiting = grid ? [] : panes.filter((p) => p.waiting != null && !p.dead);
  if (waiting.length) {
    out.push(
      <div key="waiting" data-group="waiting" className="mt-1 flex min-h-8 items-center gap-1.5 pl-1 font-data text-xs font-semibold text-warning">
        {t("Waiting on you", "等你")}
        <span className="font-normal">{waiting.length}</span>
      </div>,
    );
    for (const p of waiting)
      out.push(
        <PaneCard
          key={p.id}
          p={p}
          home=""
          selected={p.id === current}
          here={p.active && p.windowActive}
          onOpen={() => !bounced("open") && onOpen(p.id)}
          onInbox={() => !bounced("inbox") && onInbox(p.id)}
          onMenu={(x, y) => paneMenu(p, x, y)}
        />,
      );
  }
  for (const p of waiting.length ? panes.filter((x) => !waiting.includes(x)) : panes) {
    if (p.session !== lastSession) {
      endCells();
      const c = count.s.get(sKey(p))!;
      const isFolded = folded.has(sKey(p));
      out.push(
        <Group
          key={sKey(p)}
          open={!isFolded}
          onToggle={() => toggle(sKey(p))}
          title={p.session}
          note={home(p)}
          count={isFolded ? t(`${c.windows.size} windows · ${c.panes} panes`, `${c.windows.size} 个窗口 · ${c.panes} 个 pane`) : ""}
          onMenu={(x, y) => groupMenu(p, x, y)}
        />,
      );
      lastSession = p.session;
    }
    if (folded.has(sKey(p))) continue;
    if (grid) {
      cells.push(
        <PaneCell
          key={p.id}
          p={p}
          lines={lines}
          theme={theme}
          selected={p.id === current}
          here={p.active && p.windowActive}
          onOpen={() => !bounced("open") && onOpen(p.id)}
          onInbox={() => !bounced("inbox") && onInbox(p.id)}
          onMenu={(x, y) => paneMenu(p, x, y)}
        />,
      );
      continue;
    }
    out.push(
      <PaneCard
        key={p.id}
        p={p}
        home={home(p)}
        selected={p.id === current}
        here={p.active && p.windowActive}
        onOpen={() => !bounced("open") && onOpen(p.id)}
        onInbox={() => !bounced("inbox") && onInbox(p.id)}
        onMenu={(x, y) => paneMenu(p, x, y)}
      />,
    );
  }
  endCells();
  return (
    <div className="flex flex-col gap-1.5 px-3 pt-1 pb-6">
      <div className="flex items-center gap-2 pl-1">
        <span className="min-w-0 flex-1" />
        <div role="group" aria-label={t("Show the panes as", "pane 的显示方式")} className="flex rounded-xl bg-default p-0.5">
          <ViewButton id="view-list" on={!grid} label={t("List", "列表")} icon={<List className="size-4" />} onPress={() => onGrid(false)} />
          <ViewButton id="view-grid" on={grid} label={t("Grid", "网格")} icon={<LayoutGrid className="size-4" />} onPress={() => onGrid(true)} />
        </div>
      </div>
      <div className="flex flex-col gap-0.5">{out}</div>
      <Legend />
      {keysHint ? <KeysHint /> : null}
      <ContextMenu at={menu} onClose={() => setMenu(null)} />
    </div>
  );
}

/** One of the list's two ways (a list, a grid): pressed when it is the one shown. */
function ViewButton(props: { id: string; on: boolean; label: string; icon: React.ReactNode; onPress: () => void }) {
  return (
    <button
      type="button"
      id={props.id}
      aria-label={props.label}
      title={props.label}
      aria-pressed={props.on}
      onClick={props.onPress}
      className={
        "grid size-9 place-items-center rounded-[10px] outline-none pointer-coarse:size-10 focus-visible:ring-2 focus-visible:ring-focus " +
        (props.on ? "bg-surface text-foreground shadow-sm" : "text-muted hover:text-foreground")
      }
    >
      {props.icon}
    </button>
  );
}

function Group(props: {
  title: string;
  note?: string;
  count: string;
  open: boolean;
  onToggle: () => void;
  onMenu: (x: number, y: number) => void;
}) {
  const press = useContextPress(props.onMenu);
  const Chev = props.open ? ChevronDown : ChevronRight;
  return (
    <div className="group mt-4 flex min-h-8 items-center gap-1.5 select-none first:mt-1">
      <button
        type="button"
        {...press}
        onClick={props.onToggle}
        className="flex min-w-0 flex-1 items-center gap-1.5 rounded-lg py-1 pl-1 text-left outline-none focus-visible:ring-2 focus-visible:ring-focus"
        aria-expanded={props.open}
      >
        <span className="truncate font-data text-[12.5px] font-semibold text-foreground">{props.title}</span>
        {props.note ? <span className="truncate font-data text-xs text-muted">{props.note}</span> : null}
        {props.count ? <span className="ml-auto shrink-0 text-xs text-muted">{props.count}</span> : null}
        <Chev className="ml-auto size-3.5 shrink-0 text-muted opacity-0 transition-opacity group-hover:opacity-100 pointer-coarse:opacity-60" />
      </button>
    </div>
  );
}

/** A pane's state as a mark that reads by shape as well as colour: waiting
 *  on you a filled dot that breathes, working a turning ring, free a ring,
 *  ended a square, anything else (a normal pane) a faint ring. */
export function StateMark({ p }: { p: Pane }) {
  const st = stateOf(p);
  const label = p.waiting != null && !p.dead ? t("waiting on you", "等你") : st.label;
  const kind = p.dead ? "exit" : p.waiting != null ? "wait" : p.state === "busy" || (st.tone === "warning" && !p.unheard) ? "busy" : st.tone === "success" ? "idle" : "none";
  return <span className={"st st-" + kind} title={label || undefined} aria-label={label || undefined} role={label ? "img" : undefined} />;
}

/** The keys a wide screen moves and answers with, under the list. */
export function KeysHint() {
  return (
    <div className="mt-3 flex flex-wrap items-center gap-1 pl-1 text-[11.5px] text-muted" aria-hidden>
      <span className="kbd">J</span>
      <span className="kbd">K</span>
      <span className="mr-2">{t("next pane", "换 pane")}</span>
      <span className="kbd">1</span>
      <span className="kbd">2</span>
      <span className="kbd">Y</span>
      <span className="kbd">N</span>
      <span className="mr-2">{t("answer", "回答")}</span>
      <span>{t("right click: more", "右键：更多")}</span>
    </div>
  );
}

/** What the marks mean, under the list. */
function Legend() {
  return (
    <div className="mt-5 flex flex-wrap items-center gap-x-3.5 gap-y-1 pl-1 text-[11.5px] text-muted" aria-hidden>
      {(
        [
          ["wait", t("waiting on you", "等你")],
          ["busy", t("working", "在干活")],
          ["idle", t("free", "空闲")],
          ["exit", t("ended", "已退出")],
        ] as const
      ).map(([k, l]) => (
        <span key={k} className="flex items-center gap-1.5">
          <span className={"st st-" + k} />
          {l}
        </span>
      ))}
    </div>
  );
}
const DOT: Record<string, string> = { success: "bg-success", warning: "bg-warning", danger: "bg-danger" };

/** The list folded away to a strip: a button per pane (its state dot and
 *  the first letters of its name; the whole name on hover and to a screen
 *  reader), a gap between sessions. */
export function PaneRail({ panes, current, onOpen }: { panes: Pane[]; current: string | null; onOpen: (id: string) => void }) {
  let last: string | null = null;
  return (
    <nav aria-label={t("Panes", "pane 列表")} className="flex flex-col items-center gap-1 py-2">
      {panes.map((p) => {
        const gap = last !== null && p.session !== last;
        last = p.session;
        const st = stateOf(p);
        const name = headOf(p);
        return (
          <button
            key={p.id}
            type="button"
            data-rail={p.id}
            title={`${name} · ${p.session}:${p.window}.${p.pane}`}
            aria-label={`${name} · ${p.session}:${p.window}.${p.pane}`}
            aria-current={p.id === current ? "true" : undefined}
            onClick={() => !bounced("open") && onOpen(p.id)}
            className={
              (gap ? "mt-3 " : "") +
              "relative grid size-10 place-items-center rounded-xl text-[11px] font-semibold uppercase outline-none " +
              "focus-visible:ring-2 focus-visible:ring-focus " +
              (p.id === current ? "bg-accent-soft text-accent-soft-foreground" : "text-muted hover:bg-surface-hover")
            }
          >
            {name.slice(0, 2)}
            <span
              className={
                "absolute top-1 right-1 size-1.5 rounded-full " + (p.waiting != null && !p.dead ? "bg-warning" : st.tone ? DOT[st.tone] : "ring-1 ring-border")
              }
            />
          </button>
        );
      })}
    </nav>
  );
}

function PaneCard({
  p,
  home,
  selected,
  here,
  onOpen,
  onInbox,
  onMenu,
}: {
  p: Pane;
  home: string;
  selected: boolean;
  here: boolean;
  onOpen: () => void;
  onInbox: () => void;
  onMenu: (x: number, y: number) => void;
}) {
  const press = useContextPress(onMenu);
  const sub = [...under(p), p.path !== home ? p.path : ""].filter(Boolean).join(" · ");
  const alert = p.activity || p.bell || p.silence;
  const waiting = p.waiting != null && !p.dead;
  return (
    <div
      role="button"
      tabIndex={0}
      data-pane={p.id}
      data-name={p.name || undefined}
      aria-current={selected ? "true" : undefined}
      {...press}
      onClick={onOpen}
      onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onOpen())}
      className={
        "row-press cursor-pointer rounded-xl px-3 py-2.5 text-left outline-none " +
        "focus-visible:ring-2 focus-visible:ring-focus " +
        (selected ? "bg-accent-soft" : waiting ? "bg-warning-soft hover:bg-warning-soft-hover" : "hover:bg-surface-hover")
      }
    >
      <div className="flex items-center gap-2.5">
        <StateMark p={p} />
        <span className="min-w-0 truncate font-medium text-foreground">{headOf(p)}</span>
        <span className="min-w-0 flex-1 truncate font-data text-[11px] text-muted" title={t("its window", "所在窗口")}>
          {p.windowName}
        </span>
        {here ? <span className="size-1.5 shrink-0 rounded-full bg-accent" title={t("on the computer's screen", "电脑上正显示")} /> : null}
        {p.working > 0 ? (
          <Chip size="sm" color="success" variant="soft" className="cursor-pointer" onClick={(e) => (e.stopPropagation(), onInbox())}>
            {t(`on #${p.working}`, `处理中 #${p.working}`)}
          </Chip>
        ) : null}
        {p.inbox > 0 ? (
          <Chip size="sm" color="accent" variant="soft" className="cursor-pointer" onClick={(e) => (e.stopPropagation(), onInbox())}>
            {t(`${p.inbox} queued`, `排队 ${p.inbox}`)}
          </Chip>
        ) : null}
        <span className="shrink-0 font-data text-[11px] tabular-nums text-muted">{quietFor(waiting ? (p.waited ?? p.quiet) : p.quiet)}</span>
      </div>
      {waiting ? (
        <div data-waiting className="mt-1 truncate pl-[18px] text-[13px] text-warning-soft-foreground">{p.waiting}</div>
      ) : null}
      {sub || (p.mode && p.mode !== "normal") ? (
        <div className="mt-1 flex items-center gap-1.5 pl-[18px] text-xs text-muted">
          {p.mode && p.mode !== "normal" ? (
            <span className="rounded-md bg-default px-1.5 py-px font-data text-[11px] text-default-foreground">{p.mode}</span>
          ) : null}
          <span className="min-w-0 truncate">{sub}</span>
        </div>
      ) : null}
      {p.agent ? <AgentLine a={p.agent} /> : null}
      {p.unheard && p.inbox > 0 ? (
        <div className="mt-1.5 pl-[18px] text-xs text-warning">
          {t(
            "Its agent never said it is free, so these wait: run keepane setup on the computer",
            "agent 从没报告过空闲，消息会一直排队：在电脑上运行 keepane setup",
          )}
        </div>
      ) : null}
      {p.last && !waiting ? (
        <div className="mt-1 truncate pl-[18px] font-term text-xs text-muted">{p.last}</div>
      ) : null}
      {alert ? (
        <div className="mt-2 flex gap-1.5 pl-[18px]">
          {p.activity ? <Mark icon={<Terminal className="size-3" />} label={t("printed", "有输出")} /> : null}
          {p.bell ? <Mark icon={<BellRing className="size-3" />} label={t("bell", "响铃")} /> : null}
          {p.silence ? <Mark icon={<Moon className="size-3" />} label={t("quiet", "没动静")} /> : null}
        </div>
      ) : null}
    </div>
  );
}
/** A pane as a cell of the grid: its state, name, what waits in its inbox;
 *  its window and how long it has been quiet; its last `lines` lines in the
 *  terminal's colours, the latest at the bottom (its last line alone until
 *  they come). Tapped, it opens; held, its menu. */
function PaneCell({
  p,
  lines,
  theme,
  selected,
  here,
  onOpen,
  onInbox,
  onMenu,
}: {
  p: Pane;
  lines: number;
  theme: Theme;
  selected: boolean;
  here: boolean;
  onOpen: () => void;
  onInbox: () => void;
  onMenu: (x: number, y: number) => void;
}) {
  const st = stateOf(p);
  const press = useContextPress(onMenu);
  const alert = p.activity || p.bell || p.silence;
  const tail = (p.tail ?? (p.last ? [p.last] : [])).slice(-lines);
  const name = headOf(p);
  return (
    <div
      role="button"
      tabIndex={0}
      data-cell={p.id}
      data-name={p.name || undefined}
      aria-label={[name, `${p.session}:${p.window}.${p.pane}`, st.label].filter(Boolean).join(" · ")}
      {...press}
      onClick={onOpen}
      onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onOpen())}
      className={
        "flex min-w-0 cursor-pointer flex-col gap-1.5 rounded-2xl border p-2.5 text-left transition-colors outline-none " +
        "focus-visible:ring-2 focus-visible:ring-focus " +
        (selected
          ? "border-accent bg-accent-soft"
          : alert
            ? "border-warning/50 bg-surface hover:bg-surface-hover"
            : "border-border bg-surface hover:bg-surface-hover")
      }
    >
      <div className="flex min-w-0 items-center gap-1.5">
        <StateMark p={p} />
        <span className="min-w-0 flex-1 truncate text-sm font-medium text-foreground">{name}</span>
        {here ? <span className="size-1.5 shrink-0 rounded-full bg-accent" title={t("on the computer's screen", "电脑上正显示")} /> : null}
        {p.working > 0 ? (
          <Chip size="sm" color="success" variant="soft" className="cursor-pointer" onClick={(e) => (e.stopPropagation(), onInbox())}>
            #{p.working}
          </Chip>
        ) : null}
        {p.inbox > 0 ? (
          <Chip
            size="sm"
            color="accent"
            variant="soft"
            className="cursor-pointer"
            aria-label={t(`${p.inbox} queued`, `排队 ${p.inbox}`)}
            onClick={(e) => (e.stopPropagation(), onInbox())}
          >
            <Inbox className="size-3" />
            {p.inbox}
          </Chip>
        ) : null}
      </div>
      <div className="flex min-w-0 items-center gap-1 text-[11px] text-muted">
        <span className="min-w-0 flex-1 truncate">{`${p.window}: ${p.windowName}`}</span>
        {p.activity ? <Terminal className="size-3 shrink-0 text-warning" aria-label={t("printed", "有输出")} /> : null}
        {p.bell ? <BellRing className="size-3 shrink-0 text-warning" aria-label={t("bell", "响铃")} /> : null}
        {p.silence ? <Moon className="size-3 shrink-0 text-warning" aria-label={t("quiet", "没动静")} /> : null}
        <span className="shrink-0 tabular-nums">{quietFor(p.quiet)}</span>
      </div>
      <div
        data-tail
        className="flex flex-col justify-end overflow-hidden rounded-lg px-2 py-1.5 font-term text-[10px] leading-[14px] whitespace-pre"
        style={{ background: theme.bg, color: theme.fg, height: lines * 14 + 12 }}
      >
        {tail.map((l, i) => (
          <div key={i} className="overflow-hidden text-ellipsis">
            {l}
          </div>
        ))}
      </div>
    </div>
  );
}

/** The pane's agent: its model, what it has cost, how full its context is
 *  (a bar when it is a share), the tokens it has used, its CPU. */
function AgentLine({ a }: { a: Agent }) {
  const pct = a.context.endsWith("%") ? Math.min(100, Number(a.context.slice(0, -1)) || 0) : null;
  const tone = pct === null ? "" : pct >= 80 ? "bg-danger" : pct >= 60 ? "bg-warning" : "bg-accent";
  return (
    <div
      data-agent={a.kind}
      className="mt-1 flex min-w-0 items-center gap-2 pl-[18px] font-data text-[11px] tabular-nums text-muted"
      title={
        a.tokens
          ? t(`${a.kind}: ${a.tokens} tokens, memory ${a.mem}`, `${a.kind}：${a.tokens} tokens，内存 ${a.mem}`)
          : t(`${a.kind}: memory ${a.mem}`, `${a.kind}：内存 ${a.mem}`)
      }
    >
      <span className="min-w-0 truncate font-medium text-foreground">{a.model || a.kind}</span>
      {a.cost ? <span className="shrink-0">{a.cost}</span> : null}
      {a.context ? (
        <span className="flex shrink-0 items-center gap-1" aria-label={t(`context ${a.context}`, `上下文 ${a.context}`)}>
          {pct !== null ? (
            <span className="h-1 w-8 overflow-hidden rounded-full bg-default">
              <span className={"block h-full rounded-full " + tone} style={{ width: `${pct}%` }} />
            </span>
          ) : null}
          {a.context}
        </span>
      ) : null}
      {a.tokens ? <span className="shrink-0">{a.tokens}</span> : null}
      <span className="shrink-0">{t(`cpu ${a.cpu}`, `CPU ${a.cpu}`)}</span>
    </div>
  );
}

function Mark({ icon, label }: { icon: React.ReactNode; label: string }) {
  return (
    <span className="inline-flex items-center gap-1 rounded-full bg-warning-soft px-2 py-0.5 text-[11px] font-medium text-warning-soft-foreground">
      {icon}
      {label}
    </span>
  );
}
