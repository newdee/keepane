// A `table` view (UnifyTerm's docs/plan-plugins.md, part five, 19.1 and
// 20.2): rows the plugin lists, columns by their kind; a header tapped to
// sort by it (again: the other way, a third time: the plugin's order); a
// search box; a tree folded and unfolded by tapping; the next page read at
// the bottom; read again on `refresh` and when the plugin says the view
// changed. A row tapped shows its details when the view has them.
import { Button } from "@heroui/react";
import { ChevronDown, ChevronRight, ListTree, Rows3 } from "lucide-react";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { useVisible } from "../hooks";
import { t } from "../i18n";
import { ActionButtons, type Ctx, actionsFor } from "./Actions";
import { call, fileUrl, tokenName } from "./api";
import { Value, sortKey, textOf, useTone } from "./look";
import { Rich } from "./Rich";
import type { Action, Column, Manifest, Row, RowDetail, Rows, View } from "./types";
import { useShown } from "../components/Files";

type Props = {
  plugin: string;
  view: View;
  manifest: Manifest;
  filter: string | null;
  /** Whose the rows are, from the `open` that showed the view. */
  of?: string;
  /** Moves when the plugin says the view changed. */
  changed: number;
  readOnly: boolean;
  wide: boolean;
  /** A row picked: for the numbers that follow it (`stats` of a row). */
  onRow: (id: string | null) => void;
  onCounts: (c: Record<string, number> | undefined) => void;
  run: (a: Action, ctx: Ctx, confirmed?: boolean, titles?: string[]) => Promise<boolean>;
  busy: boolean;
  /** Read again when this moves (an action done). */
  again: number;
};

const treeOf = (v: View) => v.components?.find((c) => c.type === "table")?.tree;
export const hasDetails = (v: View) => !!v.details || !!v.components?.some((c) => c.type === "detail");

export function TableView({ plugin, view, manifest, filter, of, changed, readOnly, wide, onRow, onCounts, run, busy, again }: Props) {
  const visible = useVisible();
  const tone = useTone();
  const columns: Column[] = view.columns ?? [];
  const [rows, setRows] = useState<Row[] | null>(null);
  const [next, setNext] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [asked, setAsked] = useState("");
  const [sort, setSort] = useState<{ col: string; down: boolean } | null>(null);
  const tree = treeOf(view);
  const [asTree, setAsTree] = useState(tree === true);
  const [folded, setFolded] = useState<Set<string>>(new Set());
  const [picked, setPicked] = useState<string | null>(null);
  const [marked, setMarked] = useState<Set<string>>(new Set());
  const [loadingMore, setLoadingMore] = useState(false);
  const seq = useRef(0);

  // The query given to the plugin a moment after typing stops.
  useEffect(() => {
    const h = setTimeout(() => setAsked(query), 400);
    return () => clearTimeout(h);
  }, [query]);

  const load = async () => {
    const n = ++seq.current;
    try {
      const params: Record<string, unknown> = { view: view.id };
      if (filter) params.filter = filter;
      if (of !== undefined) params.of = of;
      if (asked) params.query = asked;
      const r = await call<Rows>(plugin, "rows/list", params);
      if (n !== seq.current) return;
      setRows(r.rows ?? []);
      setNext(r.next ?? null);
      onCounts(r.counts);
      setError(null);
    } catch (e) {
      if (n === seq.current) setError((e as Error).message);
    }
  };

  // Read on opening, on a filter, a query, a change heard, an action done.
  useEffect(() => {
    void load();
  }, [plugin, view.id, filter, asked, changed, again]);
  // And every `refresh` seconds while shown (2 to 600).
  useEffect(() => {
    if (!view.refresh || !visible) return;
    const s = Math.min(600, Math.max(2, view.refresh));
    const h = setInterval(() => void load(), s * 1000);
    return () => clearInterval(h);
  }, [plugin, view.id, filter, asked, view.refresh, visible]);
  // A new view or filter: nothing picked, nothing marked.
  useEffect(() => {
    setPicked(null);
    setMarked(new Set());
    setSort(null);
    setFolded(new Set());
    setAsTree(treeOf(view) === true);
    onRow(null);
  }, [plugin, view.id, filter]);

  const more = async () => {
    if (!next || loadingMore) return;
    // Read again meanwhile (a filter, a query, a refresh): this page is of
    // the rows before, not added.
    const n = seq.current;
    setLoadingMore(true);
    try {
      const params: Record<string, unknown> = { view: view.id, cursor: next };
      if (filter) params.filter = filter;
      if (of !== undefined) params.of = of;
      if (asked) params.query = asked;
      const r = await call<Rows>(plugin, "rows/list", params);
      if (n !== seq.current) return;
      setRows((was) => [...(was ?? []), ...(r.rows ?? [])]);
      setNext(r.next ?? null);
    } catch (e) {
      if (n === seq.current) setError((e as Error).message);
    } finally {
      setLoadingMore(false);
    }
  };

  const kindOf = (id: string) => columns.find((c) => c.id === id)?.kind;
  const ruleOf = (c: Column) => (c.rule ? manifest.rules?.[c.rule] : undefined);

  // Searched here too, in every cell of the rows read; a row's ancestors
  // kept with it in a tree.
  const shown = useMemo(() => {
    const all = rows ?? [];
    const q = query.trim().toLowerCase();
    const byId = new Map(all.map((r) => [r.id, r]));
    let keep = all;
    if (q) {
      const hit = new Set(all.filter((r) => columns.some((c) => textOf(r.cells?.[c.id]).toLowerCase().includes(q))).map((r) => r.id));
      if (tree && asTree)
        for (const id of [...hit]) {
          let p = byId.get(id)?.parent;
          for (let i = 0; p && i < 64 && !hit.has(p); i++) {
            hit.add(p);
            p = byId.get(p)?.parent;
          }
        }
      keep = all.filter((r) => hit.has(r.id));
    }
    const cmp = (a: Row, b: Row) => {
      if (!sort) return 0;
      const k = kindOf(sort.col);
      const [x, y] = [sortKey(a.cells?.[sort.col], k), sortKey(b.cells?.[sort.col], k)];
      const c = x < y ? -1 : x > y ? 1 : 0;
      return sort.down ? -c : c;
    };
    if (!(tree && asTree)) return keep.map((r) => ({ row: r, depth: 0, kids: 0 })).sort((a, b) => cmp(a.row, b.row));
    // A tree: roots are rows without a parent read (a loop broken), each
    // row's children under it, sorted among themselves.
    const ids = new Set(keep.map((r) => r.id));
    const kids = new Map<string, Row[]>();
    const roots: Row[] = [];
    for (const r of keep) {
      let p = r.parent && ids.has(r.parent) ? r.parent : undefined;
      // A parent chain back to itself: a root.
      for (let seen = new Set([r.id]), x = p; x; x = keep.find((k) => k.id === x)?.parent ?? undefined) {
        if (seen.has(x)) {
          p = undefined;
          break;
        }
        seen.add(x);
        if (seen.size > 64) break;
      }
      if (p) kids.set(p, [...(kids.get(p) ?? []), r]);
      else roots.push(r);
    }
    const out: { row: Row; depth: number; kids: number }[] = [];
    const walk = (list: Row[], depth: number) => {
      for (const r of [...list].sort(cmp)) {
        const k = kids.get(r.id) ?? [];
        out.push({ row: r, depth: Math.min(depth, 32), kids: k.length });
        if (k.length && (q || !folded.has(r.id))) walk(k, depth + 1);
      }
    };
    walk(roots, 0);
    return out;
  }, [rows, query, sort, asTree, folded, columns]);

  const itemActions = actionsFor(manifest.actions, view.id, ["item"]);
  const many = itemActions.some((a) => a.many);
  const details = hasDetails(view);
  // The rows that have children read (what "fold all" folds).
  const parents = useMemo(() => {
    const ids = new Set((rows ?? []).map((r) => r.id));
    return new Set((rows ?? []).map((r) => r.parent).filter((p): p is string => !!p && ids.has(p)));
  }, [rows]);
  const titleOf = (id: string) => {
    const r = rows?.find((x) => x.id === id);
    return r ? textOf(r.cells?.[columns[0]?.id ?? ""]) || id : id;
  };

  const onHeader = (id: string) =>
    setSort((s) => (!s || s.col !== id ? { col: id, down: false } : !s.down ? { col: id, down: true } : null));

  const pick = (id: string) => {
    setPicked((p) => (p === id && details ? null : id));
    onRow(id);
  };

  const runItem = (a: Action) => {
    if (!picked && !(a.many && marked.size)) return;
    const items = a.many && marked.size ? [...marked] : undefined;
    const item = picked ?? items?.[0];
    void run(a, { view: view.id, item, label: item ? titleOf(item) : undefined, items }, false, items?.map(titleOf));
  };

  const grid = useMemo(() => {
    const cols = columns.map((c, i) => (c.grow || (i === 0 && !columns.some((x) => x.grow)) ? "minmax(8rem,1fr)" : "max-content"));
    return (many && !readOnly ? "2rem " : "") + cols.join(" ");
  }, [columns, many, readOnly]);

  const table = (
    <div className="thin-scroll min-h-0 flex-1 overflow-auto" data-testid="plugin-table">
      <div role="table" aria-label={view.title} className="grid min-w-full text-sm" style={{ gridTemplateColumns: grid }}>
        <div role="row" className="contents">
          {many && !readOnly ? <span className="sticky top-0 z-[1] bg-background" /> : null}
          {columns.map((c) => (
            <button
              key={c.id}
              type="button"
              role="columnheader"
              aria-sort={sort?.col === c.id ? (sort.down ? "descending" : "ascending") : "none"}
              onClick={() => onHeader(c.id)}
              className={
                "sticky top-0 z-[1] flex items-center gap-1 border-b border-separator bg-background px-2.5 py-2 text-left text-xs font-medium whitespace-nowrap text-muted " +
                (["number", "bytes", "share", "time", "trend"].includes(c.kind ?? "") ? "justify-end" : "")
              }
            >
              {c.title}
              {sort?.col === c.id ? <span aria-hidden>{sort.down ? "↓" : "↑"}</span> : null}
            </button>
          ))}
        </div>
        {shown.map(({ row, depth, kids }) => {
          const on = picked === row.id;
          const rowTone = row.tone === "faint" ? { opacity: 0.55 } : undefined;
          return (
            <div
              key={row.id}
              role="row"
              aria-selected={on}
              data-row={row.id}
              onClick={() => pick(row.id)}
              className={"group contents cursor-pointer"}
            >
              {many && !readOnly ? (
                <span className={"flex items-center border-b border-separator/60 px-1.5 " + (on ? "bg-accent-soft" : "group-hover:bg-surface")} onClick={(e) => e.stopPropagation()}>
                  <input
                    type="checkbox"
                    className="size-4 accent-[var(--accent)]"
                    aria-label={t(`Mark ${titleOf(row.id)}`, `标记 ${titleOf(row.id)}`)}
                    checked={marked.has(row.id)}
                    onChange={(e) => {
                      const sel = e.currentTarget.checked;
                      setMarked((m) => {
                        const n = new Set(m);
                        if (sel) n.add(row.id);
                        else n.delete(row.id);
                        return n;
                      });
                    }}
                  />
                </span>
              ) : null}
              {columns.map((c, i) => (
                <span
                  key={c.id}
                  role="cell"
                  style={{ ...rowTone, ...(i === 0 && row.tone !== "faint" ? tone(row.tone) : undefined) }}
                  className={
                    "flex min-w-0 items-center border-b border-separator/60 px-2.5 py-1.5 whitespace-nowrap " +
                    (on ? "bg-accent-soft " : "group-hover:bg-surface ") +
                    (["number", "bytes", "share", "time", "trend"].includes(c.kind ?? "") ? "justify-end font-data tabular-nums " : "")
                  }
                >
                  {i === 0 && tree && asTree ? (
                    <span className="flex shrink-0 items-center" style={{ paddingLeft: depth * 14 }}>
                      {kids ? (
                        <button
                          type="button"
                          aria-label={folded.has(row.id) ? t("Unfold", "展开") : t("Fold", "折起")}
                          aria-expanded={!folded.has(row.id)}
                          className="mr-0.5 grid size-5 place-items-center rounded text-muted hover:bg-surface-secondary"
                          onClick={(e) => {
                            e.stopPropagation();
                            setFolded((f) => {
                              const n = new Set(f);
                              if (n.has(row.id)) n.delete(row.id);
                              else n.add(row.id);
                              return n;
                            });
                          }}
                        >
                          {folded.has(row.id) ? <ChevronRight className="size-3.5" /> : <ChevronDown className="size-3.5" />}
                        </button>
                      ) : (
                        <span className="mr-0.5 inline-block w-5" />
                      )}
                    </span>
                  ) : null}
                  <span className="min-w-0 truncate">
                    <Value v={row.cells?.[c.id]} kind={c.kind} rule={ruleOf(c)} />
                  </span>
                  {i === 0 && kids && folded.has(row.id) ? <span className="ml-1.5 text-xs text-muted">+{kids}</span> : null}
                </span>
              ))}
            </div>
          );
        })}
      </div>
      {rows && !shown.length ? <p className="p-6 text-center text-sm text-muted">{query ? t("Nothing matches.", "没有匹配的行。") : t("Nothing here.", "这里没有内容。")}</p> : null}
      {next ? (
        <div className="flex justify-center p-3">
          <Button size="sm" variant="secondary" isDisabled={loadingMore} onPress={more}>
            {loadingMore ? t("Reading…", "读取中…") : t("More", "更多")}
          </Button>
        </div>
      ) : null}
    </div>
  );

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 px-3 py-2">
        <input
          type="search"
          aria-label={t("Search the rows", "搜索行")}
          placeholder={t("Search", "搜索")}
          value={query}
          onChange={(e) => setQuery(e.currentTarget.value)}
          className="h-8 w-full max-w-64 rounded-lg border border-separator bg-surface px-2.5 text-sm outline-none focus-visible:ring-2 focus-visible:ring-focus"
        />
        {tree ? (
          <Button size="sm" variant="ghost" onPress={() => setAsTree((x) => !x)} aria-label={asTree ? t("Show as a list", "平铺显示") : t("Show as a tree", "树形显示")}>
            {asTree ? <Rows3 className="size-4" /> : <ListTree className="size-4" />}
            {asTree ? t("List", "平铺") : t("Tree", "树形")}
          </Button>
        ) : null}
        {tree && asTree && parents.size ? (
          folded.size ? (
            <Button size="sm" variant="ghost" onPress={() => setFolded(new Set())}>
              {t("Unfold all", "全部展开")}
            </Button>
          ) : (
            <Button size="sm" variant="ghost" onPress={() => setFolded(new Set(parents))}>
              {t("Fold all", "全部收起")}
            </Button>
          )
        ) : null}
        <span className="text-xs text-muted">
          {rows ? t(`${shown.length} rows`, `${shown.length} 行`) : ""}
          {marked.size ? t(` · ${marked.size} marked`, ` · 已标记 ${marked.size}`) : ""}
        </span>
        <div className="flex-1" />
        {!readOnly && (picked || marked.size) ? <ActionButtons actions={itemActions} onRun={runItem} disabled={busy} small /> : null}
      </div>
      {error ? <p className="mx-3 mb-2 rounded-lg bg-danger-soft p-2 text-sm text-danger-soft-foreground">{error}</p> : null}
      <div className={"flex min-h-0 flex-1 " + (wide ? "flex-row" : "flex-col")}>
        {table}
        {details && picked ? (
          <Details
            plugin={plugin}
            view={view.id}
            id={picked}
            wide={wide}
            changed={changed + again}
            onClose={() => {
              setPicked(null);
              onRow(null);
            }}
          />
        ) : null}
      </div>
    </div>
  );
}

/** A row's details (`row/get`): its fields, its text by its format, its
 *  file shown when it is a picture, a PDF or a video. */
function Details({ plugin, view, id, wide, changed, onClose }: { plugin: string; view: string; id: string; wide: boolean; changed: number; onClose: () => void }) {
  const [d, setD] = useState<RowDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let stop = false;
    setError(null);
    call<RowDetail>(plugin, "row/get", { view, id })
      .then((r) => !stop && setD(r))
      .catch((e) => !stop && setError((e as Error).message));
    return () => {
      stop = true;
    };
  }, [plugin, view, id, changed]);
  return (
    <aside
      aria-label={t("Details", "详情")}
      data-testid="plugin-details"
      className={"thin-scroll flex min-h-0 flex-col overflow-auto border-separator p-3 " + (wide ? "w-[min(45%,520px)] shrink-0 border-l" : "max-h-[50%] border-t")}
    >
      <div className="mb-2 flex items-center gap-2">
        <h3 className="min-w-0 flex-1 truncate font-semibold">{d?.title ?? id}</h3>
        <Button size="sm" variant="ghost" onPress={onClose}>
          {t("Close", "关闭")}
        </Button>
      </div>
      {error ? <p className="rounded-lg bg-danger-soft p-2 text-sm text-danger-soft-foreground">{error}</p> : null}
      {d?.fields?.length ? (
        <dl className="mb-3 grid grid-cols-[max-content_1fr] gap-x-3 gap-y-1 text-sm">
          {d.fields.map((f, i) => (
            <Fragment key={i}>
              <dt className="text-muted">{f.label}</dt>
              <dd className="min-w-0 [overflow-wrap:anywhere]">{textOf(f.value) || (f.value == null ? "" : JSON.stringify(f.value))}</dd>
            </Fragment>
          ))}
        </dl>
      ) : null}
      {d?.file ? <DetailFile token={d.file} fallback={d} /> : d ? <Rich text={d.text} format={d.format} html={d.html} mono /> : null}
    </aside>
  );
}

/** A row's file: shown when it can be, else its text. */
function DetailFile({ token, fallback }: { token: string; fallback: RowDetail }) {
  const shown = useShown(fileUrl(token));
  const name = tokenName(token);
  if (shown.kind === "picture") return <img src={shown.url} alt={name} className="max-w-full rounded-lg" />;
  if (shown.kind === "pdf") return <iframe src={shown.url} title={name} className="h-[60dvh] w-full rounded-lg border border-separator" />;
  if (shown.kind === "video") return <video src={shown.url} controls muted playsInline className="max-w-full rounded-lg bg-black" />;
  if (shown.kind === "loading") return <p className="text-sm text-muted">{t("Loading…", "加载中…")}</p>;
  return (
    <>
      {shown.kind === "none" ? <p className="mb-2 text-xs text-muted">{shown.why}</p> : null}
      <Rich text={fallback.text} format={fallback.format} html={fallback.html} mono />
    </>
  );
}
