import { AlertDialog, Button, Chip, Dropdown, Label, Modal, toast } from "@heroui/react";
import { Clock, Copy, ExternalLink, Eye, FileText, Folder, Link2, Square, X } from "lucide-react";
import { Fragment, useCallback, useEffect, useState } from "react";
import { getJson, post } from "../api";
import { copyText } from "../copy";
import { useVisible } from "../hooks";
import { t } from "../i18n";
import { Preview } from "./Files";
import { useFocusInside } from "./Sheets";

// What this machine shares (`keepane share`, docs/design/share.md), as the
// page shows it: each share's state, time left, downloads and link; a file
// shown, a share stopped or given more time. The terminal's board has the
// same on its shares page.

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
};

const LIVE = new Set(["active", "missing"]);

/** Newest first, by when it was shared (its number where an older server says no time). */
const newestFirst = (a: Share, b: Share) => (b.created ?? b.id) - (a.created ?? a.id);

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

/** Time left, as people read it: `45m left`, `3h left`, `2d left`. */
function left(until: number | null): string {
  if (until === null) return t("no end", "不限时");
  const m = Math.max(0, Math.round((until - Date.now()) / 60_000));
  const said = m < 60 ? `${m}m` : m < 48 * 60 ? `${Math.round(m / 60)}h` : `${Math.round(m / 1440)}d`;
  return t(`${said} left`, `剩 ${said}`);
}

const STATE: Record<Share["state"], { en: string; zh: string; color: "success" | "warning" | "default" }> = {
  active: { en: "active", zh: "分享中", color: "success" },
  missing: { en: "file missing", zh: "文件不在", color: "warning" },
  stopped: { en: "stopped", zh: "已停止", color: "default" },
  expired: { en: "expired", zh: "已到期", color: "default" },
  used: { en: "used", zh: "已用过", color: "default" },
};

export function SharesView({ wide, readOnly, onClose }: { wide: boolean; readOnly: boolean; onClose?: () => void }) {
  const visible = useVisible();
  const [shares, setShares] = useState<Share[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [ended, setEnded] = useState(false);
  const [open, setOpen] = useState<Share | null>(null);
  const [stopping, setStopping] = useState<Share | null>(null);
  // A live share's own page, shown in a window over this one.
  const [framed, setFramed] = useState<{ name: string; link: string } | null>(null);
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
  return (
    <section className="thin-scroll flex min-h-0 flex-1 flex-col overflow-y-auto" aria-label={t("Shares", "分享")}>
      <div className={"flex w-full items-center gap-2 px-4 pt-3 pb-2 " + (wide ? "mx-auto max-w-3xl" : "")}>
        <Link2 className="size-4.5 text-muted" />
        <h2 className="flex-1 text-[15px] font-semibold">{t("Shares", "分享")}</h2>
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
      <div className={"w-full px-2 pb-4 " + (wide ? "mx-auto max-w-3xl" : "")}>
        {error ? <p className="mx-2 rounded-xl bg-danger-soft p-3 text-sm text-danger-soft-foreground">{error}</p> : null}
        {shares && shown.length === 0 ? (
          <p className="px-2 py-6 text-sm text-muted">{t("Nothing shared now (keepane share PATH).", "现在没有分享（keepane share 路径）。")}</p>
        ) : null}
        <ul className="flex flex-col gap-1">
          {shown.map((s, i) => {
            const isLive = LIVE.has(s.state);
            const link = isLive ? linkHere(s) : undefined;
            // Each group's heading, when both are shown: before the first
            // live one, and before the first ended one.
            const heading = ended && live.length > 0 && over.length > 0 && (i === 0 || (!isLive && LIVE.has(shown[i - 1].state)));
            const st = STATE[s.state] || { en: s.state, zh: s.state, color: "default" as const };
            return (
              <Fragment key={s.id}>
              {heading ? (
                <li aria-hidden className={"px-2 text-xs font-medium text-muted " + (i > 0 ? "pt-3" : "")}>
                  {isLive ? t(`Live (${live.length})`, `分享中（${live.length}）`) : t(`Ended (${over.length})`, `已结束（${over.length}）`)}
                </li>
              ) : null}
              <li className={"rounded-2xl border border-separator px-3 py-2.5 " + (isLive ? "" : "opacity-60")} aria-label={`#${s.id} ${s.name}`}>
                <div className="flex items-center gap-2">
                  {s.kind === "folder" ? <Folder className="size-4 shrink-0 text-muted" aria-hidden /> : <FileText className="size-4 shrink-0 text-muted" aria-hidden />}
                  <span className="min-w-0 flex-1 truncate text-sm font-medium">{s.name}</span>
                  <Chip size="sm" variant="soft" color={st.color}>
                    {t(st.en, st.zh)}
                  </Chip>
                </div>
                <div className="mt-1 flex flex-wrap gap-x-3 gap-y-0.5 text-xs text-muted">
                  <span>#{s.id}</span>
                  {isLive ? <span>{left(s.until)}</span> : null}
                  {s.once ? <span>{t("once", "一次性")}</span> : null}
                  <span>{t(`downloaded ${s.sent}×`, `下载 ${s.sent} 次`)}</span>
                  {s.origin ? <span>{t(`for ${s.origin}`, `用于 ${s.origin}`)}</span> : null}
                </div>
                {link ? <div className="mt-1 truncate font-mono text-xs text-muted select-text">{link}</div> : null}
                <div className="mt-1.5 flex flex-wrap gap-1">
                  {link && !s.once ? (
                    // Its own page, as whoever has the link sees it (rendered,
                    // a folder's files listed, the download offered there), in
                    // a window over this one.
                    <Button size="sm" variant="ghost" aria-label={t(`Show ${s.name}`, `查看 ${s.name}`)} onPress={() => setFramed({ name: s.name, link })}>
                      <Eye className="size-4" />
                      {t("Show", "查看")}
                    </Button>
                  ) : s.kind === "file" ? (
                    // For once (its page would end it) and ended: shown here.
                    <Button size="sm" variant="ghost" aria-label={t(`Show ${s.name}`, `查看 ${s.name}`)} onPress={() => setOpen(s)}>
                      <Eye className="size-4" />
                      {t("Show", "查看")}
                    </Button>
                  ) : null}
                  {link ? (
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-label={t(`Copy the link of #${s.id}`, `复制 #${s.id} 的链接`)}
                      onPress={async () => ((await copyText(link)) ? toast.success(t("Link copied", "链接已复制")) : toast.danger(t("Could not copy", "复制失败")))}
                    >
                      <Copy className="size-4" />
                      {t("Copy link", "复制链接")}
                    </Button>
                  ) : null}
                  {!readOnly && (isLive || s.state === "expired") ? (
                    <Dropdown>
                      <Button size="sm" variant="ghost" aria-label={t(`More time for #${s.id}`, `延长 #${s.id}`)}>
                        <Clock className="size-4" />
                        {t("Extend", "延长")}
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
                    <Button size="sm" variant="ghost" className="text-danger" aria-label={t(`Stop #${s.id}`, `停止 #${s.id}`)} onPress={() => setStopping(s)}>
                      <Square className="size-4" />
                      {t("Stop", "停止")}
                    </Button>
                  ) : null}
                </div>
              </li>
              </Fragment>
            );
          })}
        </ul>
      </div>
      <Preview name={open?.name || ""} view={open ? `/api/share/file?id=${open.id}` : null} onClose={() => setOpen(null)} />
      <SharePage shown={framed} onClose={() => setFramed(null)} />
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
 *  no access to this page (it holds the key): its own origin is opaque. */
function SharePage({ shown, onClose }: { shown: { name: string; link: string } | null; onClose: () => void }) {
  const inside = useFocusInside(!!shown);
  const src = shown ? onThisOrigin(shown.link) : "";
  return (
    <Modal.Backdrop isOpen={!!shown} onOpenChange={(o) => !o && onClose()} isKeyboardDismissDisabled={false}>
      <Modal.Container size="lg">
        <Modal.Dialog aria-label={t(`${shown?.name ?? ""}, as its link shows it`, `${shown?.name ?? ""}（链接里看到的样子）`)} className="sm:max-w-4xl">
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
                  className="h-[70dvh] w-full rounded-xl border border-separator bg-white"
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
