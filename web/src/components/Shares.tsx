import { AlertDialog, Button, Chip, Dropdown, Label, Modal, Tooltip, toast } from "@heroui/react";
import { Clock, Copy, ExternalLink, Eye, FileText, Folder, Link2, QrCode, RotateCcw, Square, X } from "lucide-react";
import { Fragment, type ReactNode, useCallback, useEffect, useState } from "react";
import { api, getJson, post, q } from "../api";
import { copyText } from "../copy";
import { useVisible } from "../hooks";
import { t } from "../i18n";
import { Preview, sizeText } from "./Files";
import { useFocusInside } from "./Sheets";

// What this machine shares (`keepane share`, docs/design/share.md), as the
// page shows it: each share's state, time left, downloads and link; a file
// shown, a share stopped, given more time or shared again, its link as a QR
// code. A table on a wide page (one row each: file, state, time left,
// downloads, where from, what to do), a card each on a phone. The terminal's
// board has the same on its shares page.

/** A share, as `share -l -J` gives it. */
type Share = {
  id: number;
  state: "active" | "missing" | "stopped" | "expired" | "used";
  kind: "file" | "folder";
  name: string;
  path: string;
  /** When it ends (Unix milliseconds); null: no end. */
  until: number | null;
  once: boolean;
  /** Times all of it went. */
  sent: number;
  links: string[];
  ended: number | null;
  /** When it was shared (Unix milliseconds). */
  created?: number;
  /** What keepane shared it for: `group file #chan #185`. */
  origin?: string | null;
  /** The pane it was shared from (`%12`), and that pane's name while it is there. */
  from?: string | null;
  from_name?: string | null;
  /** A file's bytes now, a folder's entries (its top); null: not there. */
  size?: number | null;
  items?: number | null;
};

const LIVE = new Set(["active", "missing"]);

/** An ended one: all but what can be done with it (its last part) faded. */
const OVER = "[&>*:not(:last-child)]:opacity-55";

/** Newest first, by when it was shared (its number where an older server says no time). */
const newestFirst = (a: Share, b: Share) => (b.created ?? b.id) - (a.created ?? a.id);

/** A picture by its name, small enough to be drawn in its row. */
const PICTURE = /\.(png|jpe?g|gif|webp|avif|bmp|svg)$/i;
const THUMB_MOST = 4 << 20;

/** Its link as this page reaches the machine: the one on this page's host when it has one. */
function linkHere(s: Share): string | undefined {
  return s.links.find((l) => {
    try {
      return new URL(l).hostname === location.hostname;
    } catch {
      return false;
    }
  }) ?? s.links[0];
}

/** A span of time as people read it: `45m`, `3h`, `2d`. */
function span(ms: number): string {
  const m = Math.max(0, Math.round(ms / 60_000));
  return m < 60 ? `${m}m` : m < 48 * 60 ? `${Math.round(m / 60)}h` : `${Math.round(m / 1440)}d`;
}

/** Time left, as people read it: `45m left`, `3h left`, `2d left`. */
function left(until: number | null): string {
  if (until === null) return t("no end", "不限时");
  const said = span(until - Date.now());
  return t(`${said} left`, `剩 ${said}`);
}

/** The part of its time still left (0..1); null when it has no end. */
function leftPart(s: Share): number | null {
  if (s.until === null || !s.created || s.until <= s.created) return null;
  return Math.min(1, Math.max(0, (s.until - Date.now()) / (s.until - s.created)));
}

/** What it is and how big: `PDF · 1.2 MB`, `folder · 7 items`. */
function whatText(s: Share): string {
  if (s.kind === "folder") return s.items == null ? t("folder", "文件夹") : t(`folder · ${s.items} items`, `文件夹 · ${s.items} 项`);
  const ext = extOf(s.name);
  const size = s.size == null ? "" : sizeText(s.size);
  return [ext || t("file", "文件"), size].filter(Boolean).join(" · ");
}

/** Its extension in a few capitals (`MD`, `PDF`), or none. */
const extOf = (name: string) => name.match(/\.([a-z0-9]{1,4})$/i)?.[1].toUpperCase() ?? "";

/** Where it was shared from: its pane (`%12 build`), what keepane shared it for, or none. */
function fromText(s: Share): string {
  if (s.from) return s.from_name ? `${s.from} ${s.from_name}` : s.from;
  if (s.origin) return t(`for ${s.origin}`, `用于 ${s.origin}`);
  return "";
}

const STATE: Record<Share["state"], { en: string; zh: string; color: "success" | "warning" | "default" }> = {
  active: { en: "active", zh: "分享中", color: "success" },
  missing: { en: "file missing", zh: "文件不在", color: "warning" },
  stopped: { en: "stopped", zh: "已停止", color: "default" },
  expired: { en: "expired", zh: "已到期", color: "default" },
  used: { en: "used", zh: "已用过", color: "default" },
};

/** The table's columns on a wide page: file, state, time left, downloads, where from, what to do. */
const COLUMNS = "grid-cols-[minmax(0,2.4fr)_minmax(0,0.9fr)_minmax(0,1.1fr)_minmax(0,0.6fr)_minmax(0,1.1fr)_auto]";

export function SharesView({ wide, readOnly, onClose }: { wide: boolean; readOnly: boolean; onClose?: () => void }) {
  const visible = useVisible();
  const [shares, setShares] = useState<Share[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [ended, setEnded] = useState(false);
  const [open, setOpen] = useState<Share | null>(null);
  const [stopping, setStopping] = useState<Share | null>(null);
  // A live share's own page, shown in a window over this one.
  const [framed, setFramed] = useState<{ name: string; link: string } | null>(null);
  // A live share's link as a QR code.
  const [coded, setCoded] = useState<Share | null>(null);
  const load = useCallback(async () => {
    try {
      setShares((await getJson<{ shares: Share[] }>("/api/shares")).shares);
      setError(null);
    } catch (e) {
      setError((e as Error).message);
    }
  }, []);
  // Read every three seconds while shown: downloads and time left move.
  useEffect(() => {
    if (!visible) return;
    let stop = false;
    let timer: number | undefined;
    const loop = async () => {
      await load();
      if (!stop) timer = window.setTimeout(loop, 3000);
    };
    loop();
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  }, [visible, load]);
  const act = async (path: string, done: string) => {
    try {
      await post(path);
      toast.success(done);
    } catch (e) {
      toast.danger((e as Error).message);
    }
    load();
  };
  // Grouped by state, live ones first (the ended ones when asked for), each
  // newest first.
  const live = (shares || []).filter((s) => LIVE.has(s.state)).sort(newestFirst);
  const over = (shares || []).filter((s) => !LIVE.has(s.state)).sort(newestFirst);
  const shown = ended ? [...live, ...over] : live;
  const endedCount = over.length;
  const copy = async (link: string) =>
    (await copyText(link)) ? toast.success(t("Link copied", "链接已复制")) : toast.danger(t("Could not copy", "复制失败"));

  // What can be done with one: the same on both layouts, its look aside.
  const actions = (s: Share, link: string | undefined) => {
    const isLive = LIVE.has(s.state);
    return (
      <>
        {link ? (
          <Button size="sm" variant="secondary" aria-label={t(`Copy the link of #${s.id}`, `复制 #${s.id} 的链接`)} onPress={() => copy(link)}>
            <Copy className="size-4" />
            {wide ? t("Copy link", "复制链接") : null}
          </Button>
        ) : null}
        {link && !s.once ? (
          // Its own page, as whoever has the link sees it (rendered, a
          // folder's files listed, the download offered there), in a window
          // over this one.
          <Act label={t(`Show ${s.name}`, `查看 ${s.name}`)} tip={t("Show", "查看")} onPress={() => setFramed({ name: s.name, link })}>
            <Eye className="size-4" />
          </Act>
        ) : s.kind === "file" ? (
          // For once (its page would end it) and ended: shown here.
          <Act label={t(`Show ${s.name}`, `查看 ${s.name}`)} tip={t("Show", "查看")} onPress={() => setOpen(s)}>
            <Eye className="size-4" />
          </Act>
        ) : null}
        {link ? (
          <Act label={t(`QR code of #${s.id}`, `#${s.id} 的二维码`)} tip={t("QR code", "二维码")} onPress={() => setCoded(s)}>
            <QrCode className="size-4" />
          </Act>
        ) : null}
        {!readOnly && (isLive || s.state === "expired") ? (
          <Dropdown>
            <Button isIconOnly size="sm" variant="ghost" aria-label={t(`More time for #${s.id}`, `延长 #${s.id}`)} className="pointer-coarse:size-11">
              <Clock className="size-4" />
            </Button>
            <Dropdown.Popover>
              <Dropdown.Menu aria-label={t("How long", "延长多久")} onAction={(k) => act(`/api/share/extend?id=${s.id}&for=${String(k)}`, t(`#${s.id} extended`, `#${s.id} 已延长`))}>
                {(["1h", "24h", "7d", "0"] as const).map((d) => (
                  <Dropdown.Item key={d} id={d} textValue={d}>
                    {/* `share extend` ends it this long from now (not added to what is left). */}
                    <Label>{d === "0" ? t("No end", "不限时") : t(`Ends ${d} from now`, `从现在起 ${d}`)}</Label>
                  </Dropdown.Item>
                ))}
              </Dropdown.Menu>
            </Dropdown.Popover>
          </Dropdown>
        ) : null}
        {!readOnly && isLive ? (
          <Act label={t(`Stop #${s.id}`, `停止 #${s.id}`)} tip={t("Stop", "停止")} danger onPress={() => setStopping(s)}>
            <Square className="size-4" />
          </Act>
        ) : null}
        {!readOnly && !isLive ? (
          // A new link for it, as long as it had: `share again`.
          <Button
            size="sm"
            variant="secondary"
            aria-label={t(`Share #${s.id} again`, `再分享 #${s.id}`)}
            onPress={() => act(`/api/share/again?id=${s.id}`, t(`${s.name}: shared again on a new link`, `${s.name}：已用新链接再分享`))}
          >
            <RotateCcw className="size-4" />
            {t("Share again", "再分享")}
          </Button>
        ) : null}
      </>
    );
  };

  return (
    <section className="thin-scroll flex min-h-0 flex-1 flex-col overflow-y-auto" aria-label={t("Shares", "分享")}>
      <div className={"flex w-full items-center gap-2 px-4 pt-3 pb-2 " + (wide ? "mx-auto max-w-6xl" : "")}>
        <Link2 className="size-4.5 text-muted" />
        <h2 className="text-[15px] font-semibold">{t("Shares", "分享")}</h2>
        <span className="flex-1 truncate text-xs text-muted">
          {shares ? t(`${live.length} live · ${endedCount} ended`, `${live.length} 个分享中 · ${endedCount} 个已结束`) : ""}
        </span>
        {endedCount > 0 ? (
          <Button variant={ended ? "secondary" : "ghost"} size="sm" aria-pressed={ended} onPress={() => setEnded(!ended)}>
            {t(`Ended (${endedCount})`, `已结束（${endedCount}）`)}
          </Button>
        ) : null}
        {onClose ? (
          <Button isIconOnly variant="ghost" size="sm" aria-label={t("Back to the panes", "回到 pane 列表")} onPress={onClose}>
            <X className="size-4.5" />
          </Button>
        ) : null}
      </div>
      <div className={"w-full px-2 pb-4 " + (wide ? "mx-auto max-w-6xl" : "")}>
        {error ? <p className="mx-2 rounded-xl bg-danger-soft p-3 text-sm text-danger-soft-foreground">{error}</p> : null}
        {shares && shown.length === 0 ? (
          <p className="px-2 py-6 text-sm text-muted">{t("Nothing shared now (keepane share PATH).", "现在没有分享（keepane share 路径）。")}</p>
        ) : null}
        <ul className={wide ? `grid ${COLUMNS} gap-x-4` : "flex flex-col gap-1.5"}>
          {wide && shown.length > 0 ? (
            <li aria-hidden className="col-span-full grid grid-cols-subgrid border-b border-separator px-3 pb-1.5 text-xs font-medium text-muted">
              <span>{t("File", "文件")}</span>
              <span>{t("State", "状态")}</span>
              <span>{t("Time left", "剩余")}</span>
              <span>{t("Downloads", "下载")}</span>
              <span>{t("From", "来自")}</span>
              <span className="text-right">{t("Actions", "操作")}</span>
            </li>
          ) : null}
          {shown.map((s, i) => {
            const isLive = LIVE.has(s.state);
            const link = isLive ? linkHere(s) : undefined;
            // Each group's heading, when both are shown: before the first
            // live one, and before the first ended one.
            const heading = ended && live.length > 0 && over.length > 0 && (i === 0 || (!isLive && LIVE.has(shown[i - 1].state)));
            const st = STATE[s.state] || { en: s.state, zh: s.state, color: "default" as const };
            const part = isLive ? leftPart(s) : null;
            const chips = (
              <>
                <Chip size="sm" variant="soft" color={st.color}>
                  {t(st.en, st.zh)}
                </Chip>
                {s.once && isLive ? (
                  <Chip size="sm" variant="soft" color="warning">
                    {t("once", "一次性")}
                  </Chip>
                ) : null}
              </>
            );
            const time = isLive ? (
              <div className="flex min-w-0 flex-col gap-1">
                <span className="truncate text-xs">
                  {left(s.until)}
                  {part !== null && s.created && s.until ? <span className="text-muted">{t(` of ${span(s.until - s.created)}`, ` · 共 ${span(s.until - s.created)}`)}</span> : null}
                </span>
                {part !== null ? <Meter part={part} /> : null}
              </div>
            ) : (
              <span className="truncate text-xs text-muted">{s.ended ? t(`ended ${span(Date.now() - s.ended)} ago`, `${span(Date.now() - s.ended)} 前结束`) : ""}</span>
            );
            const from = fromText(s);
            return (
              <Fragment key={s.id}>
                {heading ? (
                  <li aria-hidden className={"col-span-full px-2 text-xs font-medium text-muted " + (i > 0 ? "pt-4" : "pt-1")}>
                    {isLive ? t(`Live (${live.length})`, `分享中（${live.length}）`) : t(`Ended (${over.length})`, `已结束（${over.length}）`)}
                  </li>
                ) : null}
                {wide ? (
                  <li
                    className={"col-span-full grid grid-cols-subgrid items-center rounded-xl px-3 py-2 hover:bg-surface " + (isLive ? "" : OVER)}
                    aria-label={`#${s.id} ${s.name}`}
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <Thumb s={s} />
                      <div className="min-w-0">
                        <div className="truncate text-sm font-medium" title={s.path}>
                          {s.name}
                        </div>
                        <div className="truncate text-xs text-muted">
                          #{s.id} · {whatText(s)}
                        </div>
                      </div>
                    </div>
                    <div className="flex flex-wrap gap-1">{chips}</div>
                    {time}
                    <span className="text-sm tabular-nums">{s.sent}</span>
                    <span className="truncate font-mono text-xs text-muted" title={from}>
                      {from || "—"}
                    </span>
                    <div className="flex items-center justify-end gap-0.5">{actions(s, link)}</div>
                  </li>
                ) : (
                  <li className={"rounded-2xl border border-separator px-3 py-2.5 " + (isLive ? "" : OVER)} aria-label={`#${s.id} ${s.name}`}>
                    <div className="flex items-center gap-2.5">
                      <Thumb s={s} />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-sm font-medium">{s.name}</div>
                        <div className="truncate text-xs text-muted">
                          #{s.id} · {whatText(s)}
                        </div>
                      </div>
                      <div className="flex shrink-0 gap-1">{chips}</div>
                    </div>
                    <div className="mt-2 flex items-center gap-3 text-xs text-muted">
                      <div className="min-w-0 flex-1">{time}</div>
                      <span className="shrink-0">{t(`${s.sent}× down`, `下载 ${s.sent} 次`)}</span>
                      {from ? <span className="max-w-[40%] shrink truncate font-mono">{from}</span> : null}
                    </div>
                    {link ? <div className="mt-1.5 truncate font-mono text-xs text-muted select-text">{link}</div> : null}
                    <div className="mt-1.5 flex flex-wrap items-center gap-1">{actions(s, link)}</div>
                  </li>
                )}
              </Fragment>
            );
          })}
        </ul>
      </div>
      <Preview name={open?.name || ""} view={open ? `/api/share/file?id=${open.id}` : null} onClose={() => setOpen(null)} />
      <SharePage shown={framed} onClose={() => setFramed(null)} />
      <QrWindow share={coded} onClose={() => setCoded(null)} onCopy={copy} />
      <AlertDialog.Backdrop isOpen={!!stopping} onOpenChange={(o) => !o && setStopping(null)} isKeyboardDismissDisabled={false}>
        <AlertDialog.Container size="sm">
          <AlertDialog.Dialog>
            <AlertDialog.Header>
              <AlertDialog.Icon status="danger" />
              <AlertDialog.Heading>{t(`Stop sharing ${stopping?.name}?`, `停止分享 ${stopping?.name}？`)}</AlertDialog.Heading>
            </AlertDialog.Header>
            <AlertDialog.Body>
              <p>{t("Its link stops working at once.", "它的链接立刻失效。")}</p>
            </AlertDialog.Body>
            <AlertDialog.Footer>
              <Button variant="secondary" onPress={() => setStopping(null)}>
                {t("Cancel", "取消")}
              </Button>
              <Button
                variant="danger"
                onPress={() => {
                  const s = stopping;
                  setStopping(null);
                  if (s) act(`/api/share/stop?id=${s.id}`, t(`#${s.id} stopped`, `#${s.id} 已停止`));
                }}
              >
                {t("Stop", "停止")}
              </Button>
            </AlertDialog.Footer>
          </AlertDialog.Dialog>
        </AlertDialog.Container>
      </AlertDialog.Backdrop>
    </section>
  );
}

/** An icon button with its name in a tooltip. */
function Act({ label, tip, danger, onPress, children }: { label: string; tip: string; danger?: boolean; onPress: () => void; children: ReactNode }) {
  return (
    <Tooltip delay={500}>
      <Button isIconOnly size="sm" variant="ghost" aria-label={label} onPress={onPress} className={(danger ? "text-danger " : "") + "pointer-coarse:size-11"}>
        {children}
      </Button>
      <Tooltip.Content>{tip}</Tooltip.Content>
    </Tooltip>
  );
}

/** How much of its time is left, as a bar (amber in its last sixth). */
function Meter({ part }: { part: number }) {
  return (
    <div aria-hidden className="h-1 w-full max-w-40 overflow-hidden rounded-full bg-default">
      <div className={"h-full rounded-full " + (part < 1 / 6 ? "bg-warning" : "bg-accent")} style={{ width: `${part * 100}%` }} />
    </div>
  );
}

/** A share's mark in its row: a live picture drawn small, else what it is
 *  (`PDF`, a folder). The picture comes with the key, as a blob. */
function Thumb({ s }: { s: Share }) {
  const pic = s.kind === "file" && s.state === "active" && PICTURE.test(s.name) && s.size != null && s.size <= THUMB_MOST;
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    if (!pic) return;
    let made = "";
    let stop = false;
    (async () => {
      try {
        const r = await api(`/api/share/file?id=${s.id}`);
        if (!(r.headers.get("Content-Type") || "").startsWith("image/")) return;
        const blob = await r.blob();
        if (stop) return;
        made = URL.createObjectURL(blob);
        setUrl(made);
      } catch {
        // Not drawn (gone, refused): its mark stands in for it.
      }
    })();
    return () => {
      stop = true;
      if (made) URL.revokeObjectURL(made);
      setUrl(null);
    };
  }, [pic, s.id]);
  if (url) return <img src={url} alt="" className="size-9 shrink-0 rounded-lg border border-separator object-cover" />;
  const ext = extOf(s.name);
  return (
    <span aria-hidden className="grid size-9 shrink-0 place-items-center rounded-lg border border-separator bg-surface text-[10px] font-semibold tracking-wide text-muted">
      {s.kind === "folder" ? <Folder className="size-4.5" /> : ext || <FileText className="size-4.5" />}
    </span>
  );
}

/** A live share's link as a QR code, for a phone to read off this screen:
 *  each of its links (one per address the page is on), the one this page is
 *  on first. */
function QrWindow({ share, onClose, onCopy }: { share: Share | null; onClose: () => void; onCopy: (link: string) => void }) {
  const inside = useFocusInside(!!share);
  const links = share ? [...new Set([linkHere(share), ...share.links].filter((l): l is string => !!l))] : [];
  const [picked, setPicked] = useState(0);
  const link = links[Math.min(picked, links.length - 1)];
  const [svg, setSvg] = useState<string | null>(null);
  const [why, setWhy] = useState<string | null>(null);
  useEffect(() => setPicked(0), [share?.id]);
  useEffect(() => {
    if (!share || !link) return;
    let made = "";
    let stop = false;
    setSvg(null);
    setWhy(null);
    (async () => {
      try {
        const blob = await (await api(`/api/share/qr?id=${share.id}&link=${q(link)}`)).blob();
        if (stop) return;
        made = URL.createObjectURL(blob);
        setSvg(made);
      } catch (e) {
        if (!stop) setWhy((e as Error).message);
      }
    })();
    return () => {
      stop = true;
      if (made) URL.revokeObjectURL(made);
    };
  }, [share, link]);
  const host = (l: string) => {
    try {
      return new URL(l).host;
    } catch {
      return l;
    }
  };
  return (
    <Modal.Backdrop isOpen={!!share} onOpenChange={(o) => !o && onClose()} isKeyboardDismissDisabled={false}>
      <Modal.Container size="sm">
        <Modal.Dialog aria-label={t(`QR code of ${share?.name ?? ""}`, `${share?.name ?? ""} 的二维码`)}>
          <Modal.Header>
            <Modal.Heading className="truncate">{share?.name}</Modal.Heading>
          </Modal.Header>
          <Modal.Body>
            <div ref={inside} className="flex flex-col items-center gap-3">
              {links.length > 1 ? (
                <div className="flex flex-wrap justify-center gap-1" role="group" aria-label={t("Which address", "哪个地址")}>
                  {links.map((l, i) => (
                    <Button key={l} size="sm" variant={l === link ? "secondary" : "ghost"} aria-pressed={l === link} onPress={() => setPicked(i)}>
                      {host(l)}
                    </Button>
                  ))}
                </div>
              ) : null}
              <div className="grid size-60 place-items-center rounded-xl bg-white p-2">
                {svg ? <img src={svg} alt={t(`QR code of ${link}`, `${link} 的二维码`)} data-share-qr className="size-full" /> : null}
                {why ? <p className="p-3 text-center text-sm text-danger">{why}</p> : null}
              </div>
              <p className="w-full truncate text-center font-mono text-xs text-muted select-text">{link}</p>
            </div>
          </Modal.Body>
          <Modal.Footer>
            {link ? (
              <Button variant="secondary" onPress={() => onCopy(link)}>
                <Copy className="size-4" />
                {t("Copy link", "复制链接")}
              </Button>
            ) : null}
            <Button onPress={onClose}>{t("Close", "关闭")}</Button>
          </Modal.Footer>
        </Modal.Dialog>
      </Modal.Container>
    </Modal.Backdrop>
  );
}

/** A share's link as this page reaches it: its path on this page's own
 *  origin (an http link in an https page would not load in it). */
export const onThisOrigin = (link: string) => {
  try {
    const u = new URL(link);
    return location.origin + u.pathname + u.search;
  } catch {
    return link;
  }
};

/** A share's own page in a window over this one. Framed in a sandbox with
 *  no access to this page (it holds the key): its own origin is opaque.
 *  As wide as the window's margins let it be, up to 1600 px (a page made
 *  for a computer needs the room; the share's page fits it to what is left). */
function SharePage({ shown, onClose }: { shown: { name: string; link: string } | null; onClose: () => void }) {
  const inside = useFocusInside(!!shown);
  const src = shown ? onThisOrigin(shown.link) : "";
  return (
    <Modal.Backdrop isOpen={!!shown} onOpenChange={(o) => !o && onClose()} isKeyboardDismissDisabled={false}>
      <Modal.Container size="lg">
        <Modal.Dialog aria-label={t(`${shown?.name ?? ""}, as its link shows it`, `${shown?.name ?? ""}（链接里看到的样子）`)} className="sm:max-w-[1600px]">
          <Modal.Header>
            <Modal.Heading className="truncate">{shown?.name}</Modal.Heading>
          </Modal.Header>
          <Modal.Body>
            <div ref={inside}>
              {shown ? (
                <iframe
                  src={src}
                  title={shown.name}
                  data-share-frame
                  sandbox="allow-scripts allow-downloads allow-popups allow-popups-to-escape-sandbox"
                  className="h-[75dvh] w-full rounded-xl border border-separator bg-white"
                />
              ) : null}
            </div>
          </Modal.Body>
          <Modal.Footer>
            <Button variant="secondary" onPress={() => window.open(src, "_blank", "noopener")}>
              <ExternalLink className="size-4" />
              {t("Open in a tab", "在新标签页打开")}
            </Button>
            <Button onPress={onClose}>{t("Close", "关闭")}</Button>
          </Modal.Footer>
        </Modal.Dialog>
      </Modal.Container>
    </Modal.Backdrop>
  );
}
