import { toast } from "@heroui/react";
import { Check, ChevronRight, Moon, Play, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { answersOf, type Answer } from "../answers";
import { getJson, post, q, type DoneItem, type Pane, type Screen } from "../api";
import { bounced, headOf, inBackground, quietFor, where } from "../format";
import { useTick, useVisible } from "../hooks";
import { t } from "../i18n";
import { StateMark } from "./PaneList";

/** How often a waiting pane's screen is read again for its answers, in ms. */
const ANSWERS_EVERY = 3000;
/** How many of the panes done lately are shown. */
const DONE_SHOWN = 8;
/** How long an answered wait stays out of sight while the pane still waits. */
const BACK_AFTER_MS = 8000;

export const waits = (p: Pane) => p.waiting != null && !p.dead;
/** Working: a turn runs, or what its agent began in the background does
 *  (a CI it waits on), its turn over. */
export const works = (p: Pane) => !p.dead && !waits(p) && (p.state === "busy" || inBackground(p) > 0);

const hhmm = (at?: string) => {
  const d = at ? new Date(at) : null;
  return d && !isNaN(d.getTime()) ? `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}` : "";
};
const today = (at?: string) => !!at && new Date(at).toDateString() === new Date().toDateString();

/** Sends answer `a` to pane `id` as typed (Enter after it when its
 *  question reads a line). */
export async function answer(id: string, a: Answer) {
  const said = a.label;
  try {
    await post(`/api/send?pane=${q(id)}`, a.key);
    if (a.enter) await post(`/api/send?pane=${q(id)}&key=Enter`);
    toast.success(t(`Answered: ${said}`, `已回答「${said}」`), { timeout: 2000 });
    return true;
  } catch (e) {
    toast.danger((e as Error).message);
    return false;
  }
}

/** The answers a waiting pane's screen offers, read again every few
 *  seconds while shown. */
function useAnswers(id: string, on: boolean): Answer[] {
  const visible = useVisible();
  const [found, setFound] = useState<Answer[]>([]);
  useEffect(() => {
    if (!on || !visible) return;
    let stop = false;
    let timer: number | undefined;
    const loop = async () => {
      try {
        const s = await getJson<Screen>(`/api/screen?pane=${q(id)}`);
        if (!stop) setFound(answersOf(s.text.split("\n"), t("Yes", "是"), t("No", "否")));
      } catch {
        if (!stop) setFound([]);
      }
      if (!stop) timer = window.setTimeout(loop, ANSWERS_EVERY);
    };
    loop();
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [id, on, visible]);
  return found;
}

/** The buttons for an agent's answers; tapped, the key goes to the pane. */
export function Answers({ id, answers, readOnly, onAnswered }: { id: string; answers: Answer[]; readOnly: boolean; onAnswered: () => void }) {
  // The answer on its way: none pressable until it is sent (or failed),
  // however often the screen is read again meanwhile.
  const [hit, setHit] = useState<string | null>(null);
  if (!answers.length || readOnly) return null;
  return (
    <div className="flex flex-wrap gap-1.5" data-answers={id}>
      {answers.map((a, i) => (
        <button
          key={a.key}
          type="button"
          data-answer={a.key}
          disabled={hit !== null}
          onClick={async () => {
            if (bounced("answer " + id)) return;
            setHit(a.key);
            const sent = await answer(id, a);
            setHit(null);
            if (sent) onAnswered();
          }}
          className={
            "answer-btn flex h-9 max-w-full items-center gap-2 rounded-[10px] border px-3 text-sm outline-none pointer-coarse:h-11 " +
            "focus-visible:ring-2 focus-visible:ring-focus disabled:opacity-60 " +
            (i === 0 ? "border-warning/60 bg-warning-soft text-foreground " : "border-border bg-surface text-foreground hover:bg-surface-hover ") +
            (hit === a.key ? "scale-95" : "")
          }
        >
          <kbd className="font-data text-[11px] text-muted">{a.key}</kbd>
          <span className="truncate">{a.label}</span>
        </button>
      ))}
    </div>
  );
}

function WaitBand({ p, since, readOnly, onOpen, onAnswered }: { p: Pane; since: number; readOnly: boolean; onOpen: () => void; onAnswered: () => void }) {
  const answers = useAnswers(p.id, !readOnly);
  const [leaving, setLeaving] = useState(false);
  // A new wait (its time started again) after one answered: shown again.
  const was = useRef(p.waited ?? 0);
  useEffect(() => {
    if ((p.waited ?? 0) < was.current) setLeaving(false);
    was.current = p.waited ?? 0;
  }, [p.waited]);
  // Answered, and still waiting a while later (the agent asks on in its
  // pane, or nothing ends this wait): shown again, as the count says.
  useEffect(() => {
    if (!leaving) return;
    const timer = window.setTimeout(() => setLeaving(false), BACK_AFTER_MS);
    return () => clearTimeout(timer);
  }, [leaving]);
  return (
    <div
      data-wait={p.id}
      className={"wait-band arrive border-l-2 border-warning bg-warning-soft px-4 py-3.5 " + (leaving ? "leaving" : "")}
    >
      <div className="flex items-center gap-2">
        <StateMark p={p} />
        <span className="font-medium">{headOf(p)}</span>
        <span className="truncate font-data text-xs text-muted">{where(p)}</span>
        <span className="ml-auto shrink-0 font-data text-xs text-warning tabular-nums">{quietFor((p.waited ?? 0) + since)}</span>
      </div>
      <p className="mt-1.5 text-[15px] leading-snug font-medium [overflow-wrap:anywhere]">{p.waiting}</p>
      <div className="mt-2.5 flex items-end gap-2">
        <div className="min-w-0 flex-1">
          <Answers
            id={p.id}
            answers={answers}
            readOnly={readOnly}
            onAnswered={() => {
              setLeaving(true);
              window.setTimeout(onAnswered, 280);
            }}
          />
        </div>
        <button type="button" data-open={p.id} onClick={onOpen} className="flex h-9 shrink-0 items-center gap-0.5 rounded-lg px-2 text-sm text-muted outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-focus">
          {t("Open", "打开")}
          <ChevronRight className="size-4" />
        </button>
      </div>
    </div>
  );
}

type Props = {
  panes: Pane[];
  log: DoneItem[];
  readOnly: boolean;
  current: string | null;
  onOpen: (id: string) => void;
  onAll: () => void;
  reload: () => void;
  /** At the end of the heading: what the page puts there (a phone's settings). */
  head?: React.ReactNode;
};

/** What happens now, first: who waits on the person (answered right here),
 *  who works (counting up), what was done lately. */
export function NowView({ panes, log, readOnly, current, onOpen, onAll, reload, head }: Props) {
  const waiting = panes.filter(waits).sort((a, b) => (b.waited ?? 0) - (a.waited ?? 0));
  const working = panes.filter(works);
  // Counted up between two lists: the seconds since this one came.
  const came = useMemo(() => Date.now(), [panes]);
  const now = useTick(working.length > 0 || waiting.length > 0);
  const since = Math.max(0, Math.floor((now - came) / 1000));
  const doneToday = log.filter((d) => today(d.at) && d.kind !== "wait").length;
  const done = log.filter((d) => d.kind !== "wait").slice(0, DONE_SHOWN);
  return (
    <div className="flex flex-col pb-6" data-now>
      <div className="px-5 pt-[calc(env(safe-area-inset-top)+14px)] pb-3">
        <div className="flex items-center gap-1.5">
          <h2 className="flex-1 text-[26px] leading-tight font-semibold tracking-tight">{t("Now", "现在")}</h2>
          {head}
        </div>
        <p className="mt-1 font-data text-xs text-muted">
          {waiting.length ? <b className="font-semibold text-warning">{t(`${waiting.length} waiting on you`, `${waiting.length} 个在等你`)}</b> : t("nothing waits on you", "没有在等你的")}
          {" · "}
          {t(`${working.length} working`, `${working.length} 个在干活`)}
          {" · "}
          {t(`${doneToday} done today`, `今天做完 ${doneToday} 件`)}
        </p>
      </div>

      {waiting.length ? (
        <section aria-label={t("Waiting on you", "等你")}>
          <h3 className="px-5 pt-2 pb-2 font-data text-xs font-semibold text-warning">{t("Waiting on you", "等你")}</h3>
          <div className="flex flex-col gap-px">
            {waiting.map((p) => (
              <WaitBand key={p.id} p={p} since={since} readOnly={readOnly} onOpen={() => onOpen(p.id)} onAnswered={reload} />
            ))}
          </div>
        </section>
      ) : null}

      {working.length ? (
        <section aria-label={t("Working", "在干活")}>
          <h3 className="px-5 pt-5 pb-1.5 font-data text-xs font-semibold text-muted">{t("Working", "在干活")}</h3>
          {working.map((p) => {
            // Its turn over, only the background left: what runs there and
            // for how long, in place of its last line.
            const bg = p.background;
            const behind = p.state !== "busy" && bg ? bg : null;
            return (
              <button
                key={p.id}
                type="button"
                data-work={p.id}
                data-background={bg ? bg.count : undefined}
                aria-current={p.id === current ? "true" : undefined}
                onClick={() => !bounced("open") && onOpen(p.id)}
                className="row-press flex w-full items-center gap-3 px-5 py-2.5 text-left outline-none hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-focus aria-[current]:bg-accent-soft"
              >
                <StateMark p={p} />
                <span className="min-w-0 flex-1">
                  <span className="flex items-baseline gap-2">
                    <span className="font-medium">{headOf(p)}</span>
                    <span className="truncate font-data text-[11px] text-muted">{where(p)}</span>
                    {bg && !behind ? (
                      <span className="ml-auto shrink-0 font-data text-[11px] text-muted">{t(`+${bg.count} in the background`, `后台 ${bg.count} 个`)}</span>
                    ) : null}
                  </span>
                  {behind ? (
                    <span className="flex items-center gap-1.5 truncate font-term text-xs text-muted">
                      <Play className="size-3 shrink-0 text-accent" aria-hidden />
                      <span className="truncate">
                        {t("in the background: ", "后台：")}
                        {behind.text}
                        {behind.count > 1 ? t(` (+${behind.count - 1} more)`, `（还有 ${behind.count - 1} 个）`) : ""}
                      </span>
                    </span>
                  ) : (
                    <span className="block truncate font-term text-xs text-muted">{p.last || " "}</span>
                  )}
                </span>
                {behind ? (
                  <span className="shrink-0 font-data text-xs text-accent tabular-nums" title={t("running in the background for", "已在后台跑")}>
                    {quietFor(behind.for + since)}
                  </span>
                ) : (
                  <span className="shrink-0 font-data text-xs text-accent tabular-nums" title={t("since it last printed", "距上次输出")}>
                    {quietFor(p.quiet + since)}
                  </span>
                )}
              </button>
            );
          })}
        </section>
      ) : null}

      {!waiting.length && !working.length ? (
        <div className="flex items-center gap-3 px-5 py-6 text-sm text-muted">
          <Moon className="size-4" />
          {t("All quiet: nobody waits, nobody works.", "都很安静：没有在等你的，也没有在干活的。")}
        </div>
      ) : null}

      {done.length ? (
        <section aria-label={t("Just done", "刚做完")}>
          <h3 className="px-5 pt-5 pb-1.5 font-data text-xs font-semibold text-muted">{t("Just done", "刚做完")}</h3>
          {done.map((d, i) => {
            const pane = panes.find((p) => p.id === d.pane);
            const there = !!pane;
            // The latest done of a pane whose agent still runs something in
            // the background: its turn is done, its work is not.
            const latest = done.findIndex((e) => e.pane === d.pane) === i;
            const still = latest && d.kind === "agent" && pane ? inBackground(pane) : 0;
            return (
              <button
                key={d.id ?? i}
                type="button"
                disabled={!there}
                onClick={() => there && onOpen(d.pane)}
                className="row-press flex w-full items-center gap-3 px-5 py-2 text-left text-sm outline-none enabled:hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-focus"
              >
                <span className="w-10 shrink-0 font-data text-xs text-muted tabular-nums">{hhmm(d.at)}</span>
                {d.ok === false ? (
                  <X className="size-3.5 shrink-0 text-danger" />
                ) : still ? (
                  <Play className="size-3.5 shrink-0 text-accent" aria-label={t("still running in the background", "后台还在跑")} />
                ) : (
                  <Check className="size-3.5 shrink-0 text-success" />
                )}
                <span className="min-w-0 flex-1 truncate">{d.text}</span>
                {still ? (
                  <span data-still={d.pane} className="shrink-0 font-data text-[11px] text-accent">
                    {t("background still running", "后台还在跑")}
                  </span>
                ) : null}
              </button>
            );
          })}
        </section>
      ) : null}

      <button
        type="button"
        id="now-all"
        onClick={onAll}
        className="mx-4 mt-5 flex h-10 items-center justify-center gap-1 rounded-xl border border-border text-sm text-muted outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-focus"
      >
        {t(`All ${panes.length} panes`, `全部 ${panes.length} 个 pane`)}
        <ChevronRight className="size-4" />
      </button>
    </div>
  );
}
