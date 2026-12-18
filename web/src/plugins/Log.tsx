// A `log` view (UnifyTerm's docs/plan-plugins.md, part five): lines come in
// at the bottom and the view follows them; scrolled up it stops and counts
// what came since, "Latest" goes back and follows again. By level, by a
// word (marked, or only the lines with it), with or without the time,
// wrapped or not. keepane keeps the lines between the page's visits
// (src/web/plugins.rs); the page asks for those after the last it has.
import { Button } from "@heroui/react";
import { ArrowDown, RotateCcw } from "lucide-react";
import { useContext, useEffect, useMemo, useRef, useState } from "react";
import { ansiToHtml, esc } from "../ansi";
import type { Theme } from "../api";
import { useVisible } from "../hooks";
import { t } from "../i18n";
import { openLog, readLog } from "./api";
import { Term } from "./look";
import type { LogLine } from "./types";

/** The lines the page keeps (as keepane does). */
const KEPT = 10_000;
/** How often the page asks for new lines while shown. */
const EVERY = 1000;

const LEVELS = ["all", "info", "warn", "error"] as const;
type Least = (typeof LEVELS)[number];
const RANK: Record<string, number> = { trace: 0, debug: 0, info: 1, warn: 2, error: 3 };
const LEVEL_TONE: Record<string, string> = { error: "red", warn: "yellow", info: "blue" };
const INDEX: Record<string, number> = { red: 1, green: 2, yellow: 3, blue: 4, magenta: 5, cyan: 6 };

/** A line's text as HTML: its ANSI colours drawn as a pane's are (ansi.ts,
 *  escaped there), `word` marked where it is in the text (not in a tag, nor
 *  inside an `&…;` the escaping wrote). */
/** A line's text without its escapes: what a word is looked for in. */
const plain = (text: string) => text.replace(/\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "");

export function lineHtml(text: string, term: Pick<Theme, "fg" | "bg" | "palette">, word: string): string {
  const html = ansiToHtml(text, term);
  if (!word) return html;
  const w = new RegExp(esc(word).replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "gi");
  return html
    .split(/(<[^>]*>|&\w+;)/)
    .map((part, i) => (i % 2 ? part : part.replace(w, (m) => `<mark class="rounded-sm bg-warning/40 text-inherit">${m}</mark>`)))
    .join("");
}
export function LogView({ plugin, view, item, filter }: { plugin: string; view: string; item: string | null; filter: string | null }) {
  const visible = useVisible();
  const term = useContext(Term);
  const palette = term.palette;
  const [log, setLog] = useState<{ id: number; title?: string | null; sources?: string[] | null } | null>(null);
  const [lines, setLines] = useState<LogLine[]>([]);
  const [dropped, setDropped] = useState(false);
  const [ended, setEnded] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [least, setLeast] = useState<Least>("all");
  const [word, setWord] = useState("");
  const [only, setOnly] = useState(false);
  const [time, setTime] = useState(true);
  const [wrap, setWrap] = useState(false);
  const [follow, setFollow] = useState(true);
  const [since, setSince] = useState(0);
  const [opened, setOpened] = useState(0);
  const after = useRef(0);
  const box = useRef<HTMLDivElement>(null);

  // Opened (again: a new one after it ended, or after keepane closed it).
  useEffect(() => {
    let stop = false;
    setLines([]);
    setEnded(null);
    setDropped(false);
    after.current = 0;
    openLog(plugin, view, item, filter)
      .then((l) => {
        if (stop) return;
        setLog({ id: l.log, title: l.title, sources: l.sources });
        setError(null);
      })
      .catch((e) => !stop && setError((e as Error).message));
    return () => {
      stop = true;
    };
  }, [plugin, view, item, filter, opened]);

  // Its new lines, every second while shown.
  useEffect(() => {
    if (!log || !visible) return;
    let stop = false;
    const tick = async () => {
      try {
        const r = await readLog(log.id, after.current);
        if (stop) return;
        if (!r) {
          // Closed by keepane (no page read it for a while): opened again.
          setOpened((n) => n + 1);
          return;
        }
        if (r.lines.length) {
          after.current = r.next;
          setLines((was) => {
            const all = was.concat(r.lines);
            return all.length > KEPT ? all.slice(all.length - KEPT) : all;
          });
          if (!follow) setSince((n) => n + r.lines.length);
        }
        if (r.dropped) setDropped(true);
        setEnded(r.ended);
      } catch (e) {
        if (!stop) setError((e as Error).message);
      }
    };
    void tick();
    const h = setInterval(tick, EVERY);
    return () => {
      stop = true;
      clearInterval(h);
    };
  }, [log, visible, follow]);

  const shown = useMemo(() => {
    const rank = least === "all" ? -1 : RANK[least];
    const w = word.toLowerCase();
    return lines.filter((l) => (rank < 0 || (RANK[l[2] ?? ""] ?? 1) >= rank) && (!only || !w || plain(l[4]).toLowerCase().includes(w)));
  }, [lines, least, word, only]);

  // Following: kept at the bottom as lines come in.
  useEffect(() => {
    if (follow && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [shown, follow]);

  const onScroll = () => {
    const b = box.current;
    if (!b) return;
    const atEnd = b.scrollHeight - b.scrollTop - b.clientHeight < 8;
    if (atEnd && !follow) {
      setFollow(true);
      setSince(0);
    } else if (!atEnd && follow) setFollow(false);
  };

  const sourceColour = (s: string | null) => {
    const i = s ? (log?.sources ?? []).indexOf(s) : -1;
    return i >= 0 ? palette[[6, 5, 2, 3, 4, 1][i % 6]] : undefined;
  };
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col" data-testid="plugin-log">
      <div className="flex flex-wrap items-center gap-2 px-3 py-2 text-sm">
        {log?.title ? <span className="font-medium">{log.title}</span> : null}
        <div role="radiogroup" aria-label={t("Least level", "最低级别")} className="flex overflow-hidden rounded-lg border border-separator">
          {LEVELS.map((l) => (
            <button
              key={l}
              type="button"
              role="radio"
              aria-checked={least === l}
              onClick={() => setLeast(l)}
              className={"px-2 py-1 text-xs " + (least === l ? "bg-accent-soft text-accent" : "text-muted hover:bg-surface")}
            >
              {{ all: t("All", "全部"), info: t("Info+", "信息以上"), warn: t("Warn+", "警告以上"), error: t("Errors", "错误") }[l]}
            </button>
          ))}
        </div>
        <input
          type="search"
          aria-label={t("Find in the log", "在日志里找")}
          placeholder={t("Find", "查找")}
          value={word}
          onChange={(e) => setWord(e.currentTarget.value)}
          className="h-8 w-40 rounded-lg border border-separator bg-surface px-2.5 text-sm outline-none focus-visible:ring-2 focus-visible:ring-focus"
        />
        <label className="flex items-center gap-1 text-xs">
          <input type="checkbox" checked={only} onChange={(e) => setOnly(e.currentTarget.checked)} />
          {t("Only these lines", "只看有它的行")}
        </label>
        <label className="flex items-center gap-1 text-xs">
          <input type="checkbox" checked={time} onChange={(e) => setTime(e.currentTarget.checked)} />
          {t("Time", "时间")}
        </label>
        <label className="flex items-center gap-1 text-xs">
          <input type="checkbox" checked={wrap} onChange={(e) => setWrap(e.currentTarget.checked)} />
          {t("Wrap", "折行")}
        </label>
      </div>
      {error ? <p className="mx-3 mb-2 rounded-lg bg-danger-soft p-2 text-sm text-danger-soft-foreground">{error}</p> : null}
      <div className="relative flex min-h-0 flex-1 flex-col">
        {/* On the terminal's paper in its colours, as a pane's screen is in
            every page colour and style: its ANSI colours are chosen for it. */}
        <div
          ref={box}
          onScroll={onScroll}
          className="thin-scroll min-h-0 flex-1 overflow-auto px-3 py-2 font-term text-xs leading-5"
          style={{ background: term.bg, color: term.fg, ["--term-fg" as string]: term.fg, ["--term-bg" as string]: term.bg }}
        >
          {dropped ? <div className="log-faint">{t("(earlier lines were dropped)", "（更早的行已丢弃）")}</div> : null}
          {shown.map((l) => (
            <div key={l[0]} data-line={l[0]} className={wrap ? "whitespace-pre-wrap [overflow-wrap:anywhere]" : "whitespace-pre"}>
              {time && l[1] ? <span className="log-faint mr-2">{new Date(l[1]).toLocaleTimeString()}</span> : null}
              {l[3] ? (
                <span className="mr-2" style={{ color: sourceColour(l[3]) }}>
                  {l[3]}
                </span>
              ) : null}
              <span
                style={l[2] && LEVEL_TONE[l[2]] ? { color: palette[INDEX[LEVEL_TONE[l[2]]]] } : l[2] === "debug" || l[2] === "trace" ? { opacity: 0.6 } : undefined}
                dangerouslySetInnerHTML={{ __html: lineHtml(l[4], term, word) }}
              />
            </div>
          ))}
          {ended ? (
            <div className="log-faint mt-2 flex items-center gap-2">
              <span>{t(`Ended: ${ended}`, `已结束：${ended}`)}</span>
              <Button size="sm" variant="secondary" onPress={() => setOpened((n) => n + 1)}>
                <RotateCcw className="size-3.5" />
                {t("Open again", "重新打开")}
              </Button>
            </div>
          ) : null}
        </div>
        {!follow ? (
          <Button
            size="sm"
            variant="primary"
            className="absolute right-4 bottom-3 shadow-lg"
            onPress={() => {
              setFollow(true);
              setSince(0);
            }}
          >
            <ArrowDown className="size-3.5" />
            {since ? t(`Latest (${since} new)`, `回到最新（新来 ${since} 行）`) : t("Latest", "回到最新")}
          </Button>
        ) : null}
      </div>
    </div>
  );
}
