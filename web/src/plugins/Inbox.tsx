// An `inbox` view (UnifyTerm's docs/plan-plugins.md, part five): the list on
// the left (above, on a phone), a conversation's messages beside it; a box
// to write in under it when the view has an action that writes. Opening a
// conversation is reading it: a plugin may mark it read, as in UnifyTerm.
import { Button, Modal } from "@heroui/react";
import { ArrowLeft, PenLine, Paperclip, Send, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useVisible } from "../hooks";
import { t } from "../i18n";
import { ActionButtons, type Ctx, actionsFor, composeOf } from "./Actions";
import { call } from "./api";
import { TagChip, ago } from "./look";
import { Rich } from "./Rich";
import type { Action, Item, Manifest, Message, Thread, View } from "./types";

type Props = {
  plugin: string;
  view: View;
  manifest: Manifest;
  filter: string | null;
  /** Whose the items are, from the `open` that showed the view. */
  of?: string;
  changed: number;
  readOnly: boolean;
  wide: boolean;
  run: (a: Action, ctx: Ctx, confirmed?: boolean) => Promise<boolean>;
  busy: boolean;
  again: number;
  preview: (token: string) => void;
};

export function InboxView({ plugin, view, manifest, filter, of, changed, readOnly, wide, run, busy, again, preview }: Props) {
  const visible = useVisible();
  const [items, setItems] = useState<Item[] | null>(null);
  const [next, setNext] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [asked, setAsked] = useState("");
  useEffect(() => {
    const h = setTimeout(() => setAsked(query), 400);
    return () => clearTimeout(h);
  }, [query]);

  // Each read numbered: an answer to one asked before another (a filter
  // changed meanwhile) is dropped, and a next page of it is not added.
  const seq = useRef(0);
  const load = async (cursor?: string) => {
    const n = cursor ? seq.current : ++seq.current;
    try {
      const params: Record<string, unknown> = { view: view.id };
      if (filter) params.filter = filter;
      if (of !== undefined) params.of = of;
      if (asked) params.query = asked;
      if (cursor) params.cursor = cursor;
      const r = await call<{ items: Item[]; next?: string | null }>(plugin, "items/list", params);
      if (n !== seq.current) return;
      setItems((was) => (cursor ? [...(was ?? []), ...(r.items ?? [])] : r.items ?? []));
      setNext(r.next ?? null);
      setError(null);
    } catch (e) {
      if (n === seq.current) setError((e as Error).message);
    }
  };
  useEffect(() => {
    void load();
  }, [plugin, view.id, filter, asked, changed, again]);
  // No `refresh` for a list: read again now and then while shown, as the
  // page hears no new messages (the first part: no badges).
  useEffect(() => {
    if (!visible) return;
    const h = setInterval(() => void load(), 30_000);
    return () => clearInterval(h);
  }, [plugin, view.id, filter, asked, visible]);
  useEffect(() => setOpen(null), [plugin, view.id, filter]);

  // Writing a new one (an action that writes, on the view).
  const news = readOnly ? [] : composeOf(manifest.actions, view, ["view"]);
  const [writing, setWriting] = useState<Action | null>(null);
  const [draft, setDraft] = useState("");
  const list = (
    <div className="flex min-h-0 flex-col" data-testid="plugin-items">
      <div className="flex items-center gap-2 px-3 py-2">
        <input
          type="search"
          aria-label={t("Search", "搜索")}
          placeholder={t("Search", "搜索")}
          value={query}
          onChange={(e) => setQuery(e.currentTarget.value)}
          className="h-8 min-w-0 flex-1 rounded-lg border border-separator bg-surface px-2.5 text-sm outline-none focus-visible:ring-2 focus-visible:ring-focus"
        />
        {news.map((a) => (
          <Button key={a.id} size="sm" variant="primary" className="h-8 shrink-0" data-action={a.id} onPress={() => setWriting(a)}>
            <PenLine className="size-3.5" />
            {a.title}
          </Button>
        ))}
      </div>
      {error ? <p className="mx-3 mb-2 rounded-lg bg-danger-soft p-2 text-sm text-danger-soft-foreground">{error}</p> : null}
      <ul className="thin-scroll min-h-0 flex-1 overflow-auto">
        {(items ?? []).map((it) => (
          <li key={it.id}>
            <button
              type="button"
              data-item={it.id}
              aria-current={open === it.id ? "true" : undefined}
              onClick={() => setOpen(it.id)}
              className={"row-press flex w-full flex-col gap-0.5 border-b border-separator/60 px-3 py-2 text-left " + (open === it.id ? "bg-accent-soft" : "hover:bg-surface")}
            >
              <span className="flex items-center gap-2">
                {view.initials ? (
                  <span className="grid size-6 shrink-0 place-items-center rounded-full bg-surface-secondary text-xs">{[...(it.title || "?")][0]}</span>
                ) : null}
                <span className={"min-w-0 flex-1 truncate text-sm " + (it.unread ? "font-semibold" : "")}>{it.title}</span>
                {it.unread ? <span className="size-2 shrink-0 rounded-full bg-accent" aria-label={t("unread", "未读")} /> : null}
                {it.time ? <span className="shrink-0 text-xs text-muted">{ago(it.time)}</span> : null}
              </span>
              {it.subtitle ? <span className="truncate text-xs text-muted">{it.subtitle}</span> : null}
              {it.tags?.length || it.waiting ? (
                <span className="flex flex-wrap items-center gap-1">
                  {it.waiting === "you" ? <TagChip tag={{ text: t("waiting for you", "等你回复"), color: "yellow" }} /> : null}
                  {it.waiting === "them" ? <TagChip tag={{ text: t("waiting for them", "等对方"), color: "faint" }} /> : null}
                  {it.tags?.map((g, i) => <TagChip key={i} tag={g} />)}
                </span>
              ) : null}
            </button>
          </li>
        ))}
        {items && !items.length ? <li className="p-6 text-center text-sm text-muted">{t("Nothing here.", "这里没有内容。")}</li> : null}
        {next ? (
          <li className="flex justify-center p-3">
            <Button size="sm" variant="secondary" onPress={() => void load(next)}>
              {t("More", "更多")}
            </Button>
          </li>
        ) : null}
      </ul>
    </div>
  );

  const thread = open ? (
    <ThreadView
      key={open}
      plugin={plugin}
      view={view}
      manifest={manifest}
      id={open}
      readOnly={readOnly}
      run={run}
      busy={busy}
      changed={changed + again}
      onBack={wide ? undefined : () => setOpen(null)}
      preview={preview}
    />
  ) : null;

  // A new one: written in a box over the page; kept when it is closed
  // unsent (as UnifyTerm keeps a new one), gone once sent.
  const newBox = (
    <Modal.Backdrop isOpen={!!writing} onOpenChange={(o) => !o && setWriting(null)} isKeyboardDismissDisabled={false}>
      <Modal.Container size="md">
        <Modal.Dialog aria-label={writing?.title ?? ""}>
          <Modal.Header>
            <Modal.Heading>{writing?.title}</Modal.Heading>
          </Modal.Header>
          <Modal.Body>
            <textarea
              aria-label={writing?.title}
              value={draft}
              onChange={(e) => setDraft(e.currentTarget.value)}
              rows={8}
              className="w-full resize-y rounded-xl border border-separator bg-surface px-3 py-2 text-sm outline-none focus-visible:ring-2 focus-visible:ring-focus"
            />
          </Modal.Body>
          <Modal.Footer>
            <Button variant="secondary" onPress={() => setWriting(null)}>
              {t("Close", "关闭")}
            </Button>
            <Button
              variant="primary"
              isDisabled={busy || !draft.trim()}
              onPress={async () => {
                const a = writing;
                if (!a) return;
                if (await run(a, { view: view.id, compose: { body: draft } })) {
                  setDraft("");
                  setWriting(null);
                }
              }}
            >
              <Send className="size-4" />
              {t("Send", "发送")}
            </Button>
          </Modal.Footer>
        </Modal.Dialog>
      </Modal.Container>
    </Modal.Backdrop>
  );

  if (!wide)
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        {thread ?? list}
        {newBox}
      </div>
    );
  return (
    <div className="flex min-h-0 flex-1">
      {newBox}
      <div className="flex w-[clamp(240px,32%,360px)] shrink-0 flex-col border-r border-separator">{list}</div>
      <div className="flex min-h-0 min-w-0 flex-1 flex-col">
        {thread ?? <p className="m-auto text-sm text-muted">{t("Pick one on the left.", "在左边选一个。")}</p>}
      </div>
    </div>
  );
}

function ThreadView({
  plugin,
  view,
  manifest,
  id,
  readOnly,
  run,
  busy,
  changed,
  onBack,
  preview,
}: {
  plugin: string;
  view: View;
  manifest: Manifest;
  id: string;
  readOnly: boolean;
  run: Props["run"];
  busy: boolean;
  changed: number;
  onBack?: () => void;
  preview: (token: string) => void;
}) {
  const [th, setTh] = useState<Thread | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [text, setText] = useState("");
  // The message an answer goes to (an action that writes on a message);
  // none: a reply to the conversation.
  const [to, setTo] = useState<{ action: Action; message: Message } | null>(null);
  const [quotes, setQuotes] = useState<Set<string>>(new Set());
  const end = useRef<HTMLDivElement>(null);
  const reply = readOnly ? undefined : composeOf(manifest.actions, view, ["thread", "item"])[0];
  const answers = readOnly ? [] : composeOf(manifest.actions, view, ["message"]);
  const compose = to?.action ?? reply;
  // On this conversation: its own (`thread`) and as one of the list (`item`),
  // beside its title, where it is looked at.
  const threadActions = actionsFor(manifest.actions, view.id, ["thread", "item"]);
  const messageActions = actionsFor(manifest.actions, view.id, ["message"]);

  useEffect(() => {
    let stop = false;
    call<Thread>(plugin, "thread/get", { view: view.id, id })
      .then((r) => {
        if (stop) return;
        setTh(r);
        setError(null);
        setText((x) => x || r.draft || "");
      })
      .catch((e) => !stop && setError((e as Error).message));
    return () => {
      stop = true;
    };
  }, [plugin, view.id, id, changed]);
  // In braces: Chromium's scrollIntoView gives a Promise, which React would
  // take for the effect's clean-up.
  useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, [th?.messages.length]);

  const file = async (m: Message, index: number) => {
    try {
      const r = await call<{ path: string }>(plugin, "file/get", { view: view.id, item: id, message: m.id, index });
      preview(r.path);
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const send = async () => {
    if (!compose || !text.trim()) return;
    const ok = await run(compose, { view: view.id, item: id, message: to?.message.id, compose: { body: text } });
    if (ok) {
      setText("");
      setTo(null);
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-testid="plugin-thread">
      <div className="bar flex items-center gap-2 border-b border-separator px-3 py-2">
        {onBack ? (
          <Button isIconOnly size="sm" variant="ghost" aria-label={t("Back", "返回")} onPress={onBack}>
            <ArrowLeft className="size-4" />
          </Button>
        ) : null}
        <h3 className="min-w-0 flex-1 truncate font-semibold">{th?.title ?? ""}</h3>
        {!readOnly ? <ActionButtons actions={threadActions} onRun={(a) => void run(a, { view: view.id, item: id, label: th?.title })} disabled={busy} small /> : null}
      </div>
      {error ? <p className="m-3 rounded-lg bg-danger-soft p-2 text-sm text-danger-soft-foreground">{error}</p> : null}
      <div className="thin-scroll flex min-h-0 flex-1 flex-col gap-2 overflow-auto p-3">
        {!th && !error ? <p className="text-sm text-muted">{t("Reading…", "读取中…")}</p> : null}
        {th?.messages.map((m) => (
          <div key={m.id} data-message={m.id} className={"flex flex-col " + (m.mine ? "items-end" : "items-start")}>
            <span className="mb-0.5 text-xs text-muted">
              {m.author ?? ""}
              {m.time ? ` · ${new Date(m.time).toLocaleString()}` : ""}
            </span>
            <div className={"bubble max-w-[min(42rem,90%)] rounded-2xl px-3 py-2 text-sm select-text " + (m.mine ? "bubble-mine bg-accent-soft" : "bg-surface")}>
              {m.quoted ? (
                <>
                  <button
                    type="button"
                    aria-expanded={quotes.has(m.id)}
                    className="mb-1 text-xs text-muted underline"
                    onClick={() =>
                      setQuotes((q) => {
                        const n = new Set(q);
                        if (n.has(m.id)) n.delete(m.id);
                        else n.add(m.id);
                        return n;
                      })
                    }
                  >
                    {quotes.has(m.id) ? t("Hide the quote", "收起引用") : t("Show the quote", "展开引用")}
                  </button>
                  {quotes.has(m.id) ? <blockquote className="mb-1 border-l-2 border-separator pl-2 text-xs whitespace-pre-wrap text-muted">{m.quoted}</blockquote> : null}
                </>
              ) : null}
              <Rich text={m.text} format={m.format} html={m.html} base={m.base} />
              {m.files?.length ? (
                <div className="mt-1.5 flex flex-wrap gap-1.5">
                  {m.files.map((f, i) => (
                    <Button key={i} size="sm" variant="secondary" className="h-7 text-xs" onPress={() => void file(m, i)}>
                      <Paperclip className="size-3.5" />
                      {f.name}
                    </Button>
                  ))}
                </div>
              ) : null}
            </div>
            {!readOnly && (messageActions.length || answers.length) ? (
              <div className="mt-1">
                <ActionButtons
                  actions={[...answers, ...messageActions]}
                  onRun={(a) => (a.input === "compose" ? setTo({ action: a, message: m }) : void run(a, { view: view.id, item: id, message: m.id }))}
                  disabled={busy}
                  small
                />
              </div>
            ) : null}
          </div>
        ))}
        <div ref={end} />
      </div>
      {compose ? (
        <div className="bar flex flex-col gap-1 border-t border-separator p-2">
          {to ? (
            <div className="flex items-center gap-2 px-1 text-xs text-muted">
              <span className="min-w-0 flex-1 truncate">
                {to.action.title}
                {to.message.author ? ` · ${to.message.author}` : ""}
              </span>
              <Button isIconOnly size="sm" variant="ghost" className="size-6 min-w-6" aria-label={t("Not to this message", "不回这条消息")} onPress={() => setTo(null)}>
                <X className="size-3.5" />
              </Button>
            </div>
          ) : null}
          <div className="flex items-end gap-2">
          <textarea
            aria-label={compose.title}
            placeholder={compose.title}
            value={text}
            onChange={(e) => setText(e.currentTarget.value)}
            rows={2}
            className="composer min-h-10 flex-1 resize-y rounded-xl border border-separator bg-surface px-3 py-2 text-sm outline-none focus-visible:ring-2 focus-visible:ring-focus"
          />
          <Button className="send-btn" variant="primary" isDisabled={busy || !text.trim()} onPress={send} aria-label={compose.title}>
            <Send className="size-4" />
          </Button>
          </div>
        </div>
      ) : null}
    </div>
  );
}
