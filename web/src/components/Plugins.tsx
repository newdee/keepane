import { Button, toast } from "@heroui/react";
import { Puzzle, RotateCcw } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import type { Theme } from "../api";
import { useStored, useVisible } from "../hooks";
import { t } from "../i18n";
import { ActionButtons, actionsFor, useActions } from "../plugins/Actions";
import { fileUrl, listPlugins, startPlugin, tokenName, call } from "../plugins/api";
import { InboxView } from "../plugins/Inbox";
import { LogView } from "../plugins/Log";
import { Term, Value, useTone } from "../plugins/look";
import { TableView } from "../plugins/Table";
import type { Manifest, Plugin, Plugins, Stat, View } from "../plugins/types";
import { Preview } from "./Files";

// UnifyTerm's plugins on the page (docs/design/ut-plugins-web.md): the
// plugins down the left (along the top on a phone), the one picked on the
// right: its views and filters in a bar, under them the view itself, as its
// kind draws it: a table, an inbox, a log. Only tapped, no keys. A view the
// first part does not draw (a chart, a calendar, a form) says to look at
// it in UnifyTerm. The page reads them every five seconds while shown.

const EVERY = 5000;

/** How a view is drawn here; null: not in the first part. */
export function drawnAs(v: View): "table" | "inbox" | "log" | null {
  const types = v.components?.map((c) => c.type).filter((x) => x !== "stats");
  if (types?.length) {
    const s = types.join(",");
    if (s === "list,detail" || s === "list,detail,composer") return "inbox";
    // A table with a chart under it: the table alone in the first part.
    if (s === "table" || s === "table,detail" || s === "table,chart" || s === "table,detail,chart") return "table";
    if (s === "log") return "log";
    if (["chart", "calendar", "calendar,detail", "timeline", "sources"].includes(s)) return null;
  }
  return v.kind === "table" || v.kind === "inbox" || v.kind === "log" ? v.kind : null;
}

const statsOf = (v: View) => (v.components?.[0]?.type === "stats" ? v.components[0] : undefined);

export function PluginsView({ wide, readOnly, theme }: { wide: boolean; readOnly: boolean; theme: Theme }) {
  const visible = useVisible();
  const [data, setData] = useState<Plugins | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [picked, setPicked] = useStored<string>("keepane-ut-plugin", "");
  const load = useCallback(async () => {
    try {
      setData(await listPlugins());
      setError(null);
    } catch (e) {
      setError((e as Error).message);
    }
  }, []);
  useEffect(() => {
    if (!visible) return;
    void load();
    const h = setInterval(() => void load(), EVERY);
    return () => clearInterval(h);
  }, [visible, load]);

  const plugins = data?.available ? data.plugins : [];
  const current = plugins.find((p) => p.name === picked) ?? plugins[0];

  return (
    <Term.Provider value={theme}>
      <section aria-label={t("UnifyTerm plugins", "UnifyTerm 插件")} className={"flex min-h-0 min-w-0 flex-1 " + (wide ? "flex-row" : "flex-col")} data-testid="plugins">
        {wide ? (
          <aside className="flex w-52 shrink-0 flex-col gap-1 border-r border-separator p-2">
            <h2 className="px-2 py-1.5 text-sm font-semibold">{t("UnifyTerm plugins", "UnifyTerm 插件")}</h2>
            {plugins.map((p) => (
              <PluginButton key={p.name} p={p} on={p.name === current?.name} onPick={() => setPicked(p.name)} />
            ))}
            {data?.available ? <p className="mt-auto px-2 text-[11px] text-muted">UnifyTerm {data.ut}</p> : null}
          </aside>
        ) : (
          <div className="flex shrink-0 gap-1 overflow-x-auto border-b border-separator px-2 py-1.5" role="tablist" aria-label={t("UnifyTerm plugins", "UnifyTerm 插件")}>
            {plugins.map((p) => (
              <PluginButton key={p.name} p={p} on={p.name === current?.name} onPick={() => setPicked(p.name)} />
            ))}
          </div>
        )}
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          {error ? <p className="m-3 rounded-lg bg-danger-soft p-2 text-sm text-danger-soft-foreground">{error}</p> : null}
          {data && !data.available ? (
            <p className="m-auto max-w-md p-6 text-center text-sm text-muted">
              {t("UnifyTerm's plugins are not to be had on this computer now.", "这台电脑上暂时没有 UnifyTerm 的插件。")}
            </p>
          ) : null}
          {!data ? <p className="m-auto text-sm text-muted">{t("Loading…", "加载中…")}</p> : null}
          {data?.available && current ? (
            <PluginPane
              key={current.name}
              p={current}
              readOnly={readOnly}
              wide={wide}
              changed={data.changed[current.name] ?? {}}
              status={data.status[current.name]}
              reload={load}
            />
          ) : null}
        </div>
      </section>
    </Term.Provider>
  );
}

function PluginButton({ p, on, onPick }: { p: Plugin; on: boolean; onPick: () => void }) {
  const m = p.manifest;
  const icon = m?.icon && [...m.icon].length <= 2 ? m.icon : [...(m?.title || p.name)][0];
  const state = p.state === "running" ? null : stateText(p);
  return (
    <button
      type="button"
      role="tab"
      aria-selected={on}
      data-plugin={p.name}
      onClick={onPick}
      className={"row-press flex shrink-0 items-center gap-2 rounded-lg px-2 py-1.5 text-left text-sm " + (on ? "bg-accent-soft text-accent" : "hover:bg-surface")}
    >
      <span className="grid size-6 shrink-0 place-items-center rounded-md bg-surface-secondary text-xs">{icon}</span>
      <span className="min-w-0 flex-1">
        <span className="block truncate">{m?.title || p.name}</span>
        {state ? <span className="block truncate text-[11px] text-muted">{state}</span> : null}
      </span>
    </button>
  );
}

function stateText(p: Plugin): string {
  switch (p.state) {
    case "stopped":
      return t("not started", "未启动");
    case "starting":
      return t("starting…", "启动中…");
    case "failed":
      return t("stopped with an error", "出错停止");
    case "outdated":
      return t("needs an update", "需要更新");
    default:
      return p.state;
  }
}

function PluginPane({
  p,
  readOnly,
  wide,
  changed,
  status,
  reload,
}: {
  p: Plugin;
  readOnly: boolean;
  wide: boolean;
  changed: Record<string, number>;
  status?: { text?: string; tone?: string };
  reload: () => void;
}) {
  const tone = useTone();
  // A stopped plugin is started on being picked (starting changes nothing).
  useEffect(() => {
    if (p.state === "stopped") startPlugin(p.name).then(reload, () => reload());
  }, [p.name, p.state]);
  if (p.state !== "running" || !p.manifest) {
    return (
      <div className="m-auto flex max-w-md flex-col items-center gap-3 p-6 text-center" data-testid="plugin-state">
        <span className="grid size-12 place-items-center rounded-2xl bg-surface">
          <Puzzle className="size-6" />
        </span>
        <p className="font-medium">{p.manifest?.title || p.name}</p>
        {p.state === "outdated" ? (
          <p className="text-sm">{t("This plugin needs an update to be shown here.", "请更新这个插件，更新后才能在这里看。")}</p>
        ) : p.state === "failed" ? (
          <>
            <p className="text-sm">{t("It stopped with an error:", "它出错停止了：")}</p>
            {p.why ? <p className="font-term text-xs text-muted [overflow-wrap:anywhere]">{p.why}</p> : null}
            {p.again ? <p className="text-xs text-muted">{t(`Tried again at ${new Date(p.again).toLocaleTimeString()}.`, `${new Date(p.again).toLocaleTimeString()} 再试一次。`)}</p> : null}
          </>
        ) : (
          <p className="text-sm text-muted">{stateText(p)}</p>
        )}
        {p.state === "outdated" || p.state === "failed" ? (
          <Button
            size="sm"
            variant="secondary"
            onPress={async () => {
              try {
                await startPlugin(p.name);
              } catch (e) {
                toast.danger((e as Error).message);
              }
              reload();
            }}
          >
            <RotateCcw className="size-3.5" />
            {t("Try again", "再试一次")}
          </Button>
        ) : null}
      </div>
    );
  }
  return <Running p={p} manifest={p.manifest} readOnly={readOnly} wide={wide} changed={changed} status={status} toneOf={tone} />;
}

function Running({
  p,
  manifest,
  readOnly,
  wide,
  changed,
  status,
  toneOf,
}: {
  p: Plugin;
  manifest: Manifest;
  readOnly: boolean;
  wide: boolean;
  changed: Record<string, number>;
  status?: { text?: string; tone?: string };
  toneOf: ReturnType<typeof useTone>;
}) {
  const views = manifest.views ?? [];
  const [viewId, setViewId] = useStored<string>(`keepane-ut-plugin-view-${p.name}`, "");
  // A view opened from a row (`opened: from-item`) and what it was opened for.
  const [fromItem, setFromItem] = useState<{ view: string; item?: string; label?: string } | null>(null);
  // Each view's `of`, from the last `open` to it; none when picked by hand.
  const [ofs, setOfs] = useState<Record<string, string>>({});
  const ofFor = (v: string, of?: string) =>
    setOfs((x) => {
      const { [v]: _, ...rest } = x;
      return of === undefined ? rest : { ...rest, [v]: of };
    });
  const [filters, setFilters] = useState<Record<string, string>>({});
  const [counts, setCounts] = useState<Record<string, number> | undefined>();
  const [row, setRow] = useState<string | null>(null);
  const [again, setAgain] = useState(0);
  const [shown, setShown] = useState<string | null>(null);
  const direct = views.filter((v) => v.opened !== "from-item");
  const view = (fromItem && views.find((v) => v.id === fromItem.view)) || views.find((v) => v.id === viewId && v.opened !== "from-item") || direct[0];
  const filter = view ? (filters[view.id] ?? view.filters?.[0] ?? null) : null;
  const ch = (changed[view?.id ?? ""] ?? 0) + (changed[""] ?? 0);
  // Another view: the numbers by filter were the view before's.
  useEffect(() => setCounts(undefined), [view?.id]);

  const { run, busy, dialogs } = useActions(p.name, readOnly, {
    openView: (v, item, of, label) => {
      const to = views.find((x) => x.id === v);
      if (!to) return;
      ofFor(v, of);
      if (to.opened === "from-item") setFromItem({ view: v, item, label });
      else {
        setFromItem(null);
        setViewId(v);
      }
    },
    preview: setShown,
    done: () => setAgain((n) => n + 1),
  });

  if (!view) return <p className="m-auto text-sm text-muted">{t("This plugin has no views.", "这个插件没有视图。")}</p>;
  const as = drawnAs(view);
  const viewActions = actionsFor(manifest.actions, view.id, ["view"]);
  const stats = statsOf(view);
  const of = ofs[view.id];

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div className="bar flex flex-wrap items-center gap-2 border-b border-separator px-3 py-2">
        <div role="tablist" aria-label={t("Views", "视图")} className="flex flex-wrap gap-1">
          {direct.map((v) => (
            <button
              key={v.id}
              type="button"
              role="tab"
              aria-selected={v.id === view.id}
              data-view={v.id}
              onClick={() => {
                setFromItem(null);
                ofFor(v.id);
                setViewId(v.id);
              }}
              className={"rounded-lg px-2.5 py-1 text-sm " + (v.id === view.id ? "bg-accent-soft text-accent" : "text-muted hover:bg-surface")}
            >
              {v.title}
            </button>
          ))}
          {fromItem ? (
            <span role="tab" aria-selected className="rounded-lg bg-accent-soft px-2.5 py-1 text-sm text-accent">
              {view.title}
              {fromItem.label || fromItem.item ? ` · ${fromItem.label || fromItem.item}` : ""}
            </span>
          ) : null}
        </div>
        {view.filters?.length ? (
          <div role="radiogroup" aria-label={t("Filter", "筛选")} className="flex flex-wrap overflow-hidden rounded-lg border border-separator">
            {view.filters.map((f) => (
              <button
                key={f}
                type="button"
                role="radio"
                aria-checked={f === filter}
                data-filter={f}
                onClick={() => setFilters((x) => ({ ...x, [view.id]: f }))}
                className={"px-2 py-1 text-xs " + (f === filter ? "bg-accent-soft text-accent" : "text-muted hover:bg-surface")}
              >
                {f}
                {counts && typeof counts[f] === "number" && Number.isInteger(counts[f]) && counts[f] >= 0 ? <span className="ml-1 opacity-70">{counts[f]}</span> : null}
              </button>
            ))}
          </div>
        ) : null}
        <div className="flex-1" />
        {status?.text ? (
          <span className="text-xs" style={toneOf(status.tone)}>
            {status.text}
          </span>
        ) : null}
        {!readOnly ? <ActionButtons actions={viewActions} onRun={(a) => void run(a, { view: view.id, item: row ?? undefined })} disabled={busy} small /> : null}
      </div>
      {stats && as ? <StatsLine plugin={p.name} view={view} manifest={manifest} filter={filter} of={of} item={stats.follows === "row" && as === "table" ? row : null} changed={ch + again} /> : null}
      {as === "table" ? (
        <TableView
          key={`${view.id}:${of ?? ""}`}
          plugin={p.name}
          view={view}
          of={of}
          manifest={manifest}
          filter={filter}
          changed={ch}
          readOnly={readOnly}
          wide={wide}
          onRow={setRow}
          onCounts={setCounts}
          run={run}
          busy={busy}
          again={again}
        />
      ) : as === "inbox" ? (
        <InboxView key={`${view.id}:${of ?? ""}`} plugin={p.name} view={view} of={of} manifest={manifest} filter={filter} changed={ch} readOnly={readOnly} wide={wide} run={run} busy={busy} again={again} preview={setShown} />
      ) : as === "log" ? (
        <LogView key={`${view.id}:${fromItem?.item ?? ""}`} plugin={p.name} view={view.id} item={fromItem?.item ?? null} filter={filter} />
      ) : (
        <p className="m-auto max-w-md p-6 text-center text-sm text-muted" data-testid="plugin-elsewhere">
          {t("This view is shown in UnifyTerm: look at it there.", "这个视图请在 UnifyTerm 里看。")}
        </p>
      )}
      {dialogs}
      <Preview name={shown ? tokenName(shown) : ""} view={shown ? fileUrl(shown) : null} save={shown ? fileUrl(shown, false) : undefined} onClose={() => setShown(null)} />
    </div>
  );
}

/** A view's line of numbers (`stats/get`), the whole view's or a row's. */
function StatsLine({ plugin, view, manifest, filter, of, item, changed }: { plugin: string; view: View; manifest: Manifest; filter: string | null; of?: string; item: string | null; changed: number }) {
  const visible = useVisible();
  const tone = useTone();
  const [stats, setStats] = useState<Stat[] | null>(null);
  const [error, setError] = useState(false);
  const read = useCallback(async () => {
    try {
      const params: Record<string, unknown> = { view: view.id };
      if (filter) params.filter = filter;
      if (of !== undefined) params.of = of;
      if (item) params.item = item;
      const r = await call<{ stats: Stat[] }>(plugin, "stats/get", params);
      setStats((r.stats ?? []).slice(0, 12));
      setError(false);
    } catch {
      setError(true);
    }
  }, [plugin, view.id, filter, of, item]);
  useEffect(() => void read(), [read, changed]);
  useEffect(() => {
    if (!view.refresh || !visible) return;
    const h = setInterval(() => void read(), Math.min(600, Math.max(2, view.refresh)) * 1000);
    return () => clearInterval(h);
  }, [read, view.refresh, visible]);
  const rules = useMemo(() => manifest.rules ?? {}, [manifest.rules]);
  if (error || !stats?.length) return null;
  return (
    <div className="flex flex-wrap gap-x-4 gap-y-1 border-b border-separator px-3 py-1.5 text-sm" data-testid="plugin-stats">
      {stats.map((s, i) => (
        <span key={i} className="flex items-baseline gap-1.5">
          <span className="text-xs text-muted">{s.label}</span>
          <span className="font-data tabular-nums" style={s.rule ? undefined : tone(s.tone)}>
            <Value v={s.value} kind={s.kind} rule={s.rule ? rules[s.rule] : undefined} />
          </span>
        </span>
      ))}
    </div>
  );
}
