// A plugin's actions on the page: one button each, its `title` on it (the
// page has no keys: user 2026-12-18). An action that sends something is
// confirmed first, in the plugin's own words; what it answers is shown: a
// note, links to open, a command to run on the computer (asked first), a
// view to go to, a file to show.
import { AlertDialog, Button, Modal, toast } from "@heroui/react";
import { type ReactNode, useState } from "react";
import { copyText } from "../copy";
import { t } from "../i18n";
import { MUST_CONFIRM, PluginError, call, runTab, tokenName } from "./api";
import type { Action, Ran, View } from "./types";

/** What an action is run on. */
/** What an action runs on; `label`: `item`'s name, for a view it opens for it. */
export type Ctx = { view: string; item?: string; label?: string; items?: string[]; message?: string; compose?: { body: string } };

/** The actions of `on` in view `view` (none written: every view) that are
 *  a button: not one that writes (the box under a conversation), and not
 *  one with a form (not drawn in the first part). */
export const actionsFor = (actions: Action[] | undefined, view: string, on: Action["on"][]) =>
  (actions ?? []).filter((a) => on.includes(a.on ?? "view") && (!a.views?.length || a.views.includes(view)) && a.input === undefined);

/** A view's actions that write (`input: compose`) on `on`: on `view` a new
 *  one, on `thread` a reply, on `message` an answer to one message. None in a
 *  view with components and no `composer` (UnifyTerm's plan-plugins.md). */
export const composeOf = (actions: Action[] | undefined, view: View, on: Action["on"][]) =>
  view.components?.length && !view.components.some((c) => c.type === "composer")
    ? []
    : (actions ?? []).filter((a) => a.input === "compose" && on.includes(a.on ?? "view") && (!a.views?.length || a.views.includes(view.id)));

/** The confirm text serve gives with -32005 (a string, or `{confirm}`). */
function confirmText(data: unknown, fallback?: string): string {
  if (typeof data === "string") return data;
  if (data && typeof data === "object" && typeof (data as { confirm?: unknown }).confirm === "string") return (data as { confirm: string }).confirm;
  return fallback || t("Run it?", "执行吗？");
}

type Asked = { action: Action; ctx: Ctx; text: string; titles?: string[] };

export function useActions(
  plugin: string,
  readOnly: boolean,
  on: {
    /** `label`: the item's name, when the action was run on it. */
    openView: (view: string, item?: string, of?: string, label?: string) => void;
    preview: (token: string) => void;
    done: () => void;
  },
) {
  const [asked, setAsked] = useState<Asked | null>(null);
  const [ran, setRan] = useState<{ title: string; r: Ran } | null>(null);
  const [tab, setTab] = useState<{ title: string; command: string[]; t: string } | null>(null);
  const [busy, setBusy] = useState(false);
  // Text an action gave to copy that the browser would not take without a
  // tap of its own (a phone's page, after the answer came back).
  const [toCopy, setToCopy] = useState<string | null>(null);

  const run = async (action: Action, ctx: Ctx, confirmed = false, titles?: string[]): Promise<boolean> => {
    if (readOnly) return false;
    if (action.confirm && !confirmed) {
      setAsked({ action, ctx, text: action.confirm, titles });
      return false;
    }
    setBusy(true);
    try {
      const params: Record<string, unknown> = { action: action.id, view: ctx.view };
      if (ctx.item !== undefined) params.item = ctx.item;
      if (ctx.items?.length) params.items = ctx.items;
      if (ctx.message !== undefined) params.message = ctx.message;
      if (ctx.compose) params.compose = ctx.compose;
      if (confirmed) params.confirmed = true;
      const r = (await call<Ran>(plugin, "action/run", params)) ?? {};
      if (r.open?.view)
        on.openView(r.open.view, r.open.item ?? undefined, r.open.of ?? undefined, r.open.item != null && r.open.item === ctx.item ? ctx.label : undefined);
      if (r.preview) on.preview(r.preview);
      if (r.tab?.t && r.tab.command?.length) setTab({ title: r.tab.title || action.title, command: r.tab.command, t: r.tab.t });
      if (typeof r.copy === "string") {
        if (await copyText(r.copy)) toast.success(t("Copied", "已复制"));
        else setToCopy(r.copy);
      }
      if (r.opens?.length) setRan({ title: action.title, r });
      else if (r.note) toast.success(r.note);
      else if (!r.open && !r.preview && !r.tab && r.copy == null) toast.success(t(`${action.title}: done`, `${action.title}：完成`));
      on.done();
      return true;
    } catch (e) {
      if (e instanceof PluginError && e.code === MUST_CONFIRM && !confirmed) {
        setAsked({ action, ctx, text: confirmText(e.data, action.confirm ?? undefined), titles });
      } else {
        toast.danger(`${action.title}: ${(e as Error).message}`);
      }
      return false;
    } finally {
      setBusy(false);
    }
  };

  const dialogs: ReactNode = (
    <>
      <AlertDialog.Backdrop isOpen={!!asked} onOpenChange={(o) => !o && setAsked(null)} isKeyboardDismissDisabled={false}>
        <AlertDialog.Container size="sm">
          <AlertDialog.Dialog>
            <AlertDialog.Header>
              <AlertDialog.Icon status={asked?.action.sends ? "warning" : "danger"} />
              <AlertDialog.Heading>{asked?.action.title}</AlertDialog.Heading>
            </AlertDialog.Header>
            <AlertDialog.Body>
              <p className="whitespace-pre-wrap" data-testid="plugin-confirm">{asked?.text}</p>
              {asked?.titles?.length ? (
                <ul className="mt-2 max-h-40 list-disc overflow-auto pl-5 text-sm text-muted">
                  {asked.titles.map((x, i) => (
                    <li key={i}>{x}</li>
                  ))}
                </ul>
              ) : null}
            </AlertDialog.Body>
            <AlertDialog.Footer>
              <Button variant="secondary" onPress={() => setAsked(null)}>
                {t("Cancel", "取消")}
              </Button>
              <Button
                variant={asked?.action.sends ? "primary" : "danger"}
                onPress={() => {
                  const a = asked;
                  setAsked(null);
                  if (a) void run(a.action, a.ctx, true, a.titles);
                }}
              >
                {asked?.action.title ?? t("OK", "确定")}
              </Button>
            </AlertDialog.Footer>
          </AlertDialog.Dialog>
        </AlertDialog.Container>
      </AlertDialog.Backdrop>

      <AlertDialog.Backdrop isOpen={!!tab} onOpenChange={(o) => !o && setTab(null)} isKeyboardDismissDisabled={false}>
        <AlertDialog.Container size="sm">
          <AlertDialog.Dialog>
            <AlertDialog.Header>
              <AlertDialog.Icon status="warning" />
              <AlertDialog.Heading>{t("Run this on the computer?", "在电脑上运行这条命令？")}</AlertDialog.Heading>
            </AlertDialog.Header>
            <AlertDialog.Body>
              <p className="text-sm text-muted">{t(`In a new window, “${plugin} ${tab?.title ?? ""}”:`, `在一个新窗口（“${plugin} ${tab?.title ?? ""}”）里运行：`)}</p>
              <pre className="mt-2 rounded-lg bg-surface p-2 font-term text-xs whitespace-pre-wrap [overflow-wrap:anywhere]">{tab?.command.join(" ")}</pre>
            </AlertDialog.Body>
            <AlertDialog.Footer>
              <Button variant="secondary" onPress={() => setTab(null)}>
                {t("Cancel", "取消")}
              </Button>
              <Button
                variant="primary"
                onPress={async () => {
                  const x = tab;
                  setTab(null);
                  if (!x) return;
                  try {
                    await runTab(x.t);
                    toast.success(t("Opened in a new window on the computer", "已在电脑上的新窗口里运行"));
                  } catch (e) {
                    toast.danger((e as Error).message);
                  }
                }}
              >
                {t("Run", "运行")}
              </Button>
            </AlertDialog.Footer>
          </AlertDialog.Dialog>
        </AlertDialog.Container>
      </AlertDialog.Backdrop>

      <Modal.Backdrop isOpen={toCopy !== null} onOpenChange={(o) => !o && setToCopy(null)} isKeyboardDismissDisabled={false}>
        <Modal.Container size="sm">
          <Modal.Dialog aria-label={t("Copy", "复制")}>
            <Modal.Header>
              <Modal.Heading>{t("Copy", "复制")}</Modal.Heading>
            </Modal.Header>
            <Modal.Body>
              <pre data-testid="plugin-copy" className="rounded-lg bg-surface p-2 font-term text-xs whitespace-pre-wrap select-text [overflow-wrap:anywhere]">{toCopy}</pre>
            </Modal.Body>
            <Modal.Footer>
              <Button variant="secondary" onPress={() => setToCopy(null)}>
                {t("Close", "关闭")}
              </Button>
              <Button
                variant="primary"
                onPress={async () => {
                  const s = toCopy ?? "";
                  if (await copyText(s)) {
                    setToCopy(null);
                    toast.success(t("Copied", "已复制"));
                  } else toast.danger(t("Could not copy: select it and copy it.", "复制失败：请选中后自己复制。"));
                }}
              >
                {t("Copy", "复制")}
              </Button>
            </Modal.Footer>
          </Modal.Dialog>
        </Modal.Container>
      </Modal.Backdrop>

      <Modal.Backdrop isOpen={!!ran} onOpenChange={(o) => !o && setRan(null)} isKeyboardDismissDisabled={false}>
        <Modal.Container size="sm">
          <Modal.Dialog aria-label={ran?.title ?? ""}>
            <Modal.Header>
              <Modal.Heading>{ran?.title}</Modal.Heading>
            </Modal.Header>
            <Modal.Body>
              {ran?.r.note ? <p className="mb-2">{ran.r.note}</p> : null}
              <ul className="flex flex-col gap-2 text-sm">
                {ran?.r.opens?.map((o, i) =>
                  "url" in o && !o.local ? (
                    <li key={i}>
                      <a href={o.url} target="_blank" rel="noopener noreferrer" className="text-accent underline [overflow-wrap:anywhere]">
                        {o.url}
                      </a>
                    </li>
                  ) : "url" in o ? (
                    <li key={i}>
                      <p className="text-muted">{t("Finish this on the computer:", "请在电脑上完成：")}</p>
                      <p className="font-term text-xs [overflow-wrap:anywhere]">{o.url}</p>
                    </li>
                  ) : o.folder ? (
                    <li key={i} className="text-muted">
                      {t(`Open the folder ${tokenName(o.path)} on the computer.`, `请在电脑上打开文件夹 ${tokenName(o.path)}。`)}
                    </li>
                  ) : o.path ? (
                    // A file on the computer: its token, shown here.
                    <li key={i}>
                      <Button
                        size="sm"
                        variant="secondary"
                        onPress={() => {
                          setRan(null);
                          on.preview(o.path);
                        }}
                      >
                        {t(`Show ${tokenName(o.path)}`, `查看 ${tokenName(o.path)}`)}
                      </Button>
                    </li>
                  ) : null,
                )}
              </ul>
            </Modal.Body>
            <Modal.Footer>
              <Button variant="secondary" onPress={() => setRan(null)}>
                {t("Close", "关闭")}
              </Button>
            </Modal.Footer>
          </Modal.Dialog>
        </Modal.Container>
      </Modal.Backdrop>
    </>
  );

  return { run, busy, dialogs };
}

/** A row of action buttons. */
export function ActionButtons({
  actions,
  onRun,
  disabled,
  small,
}: {
  actions: Action[];
  onRun: (a: Action) => void;
  disabled?: boolean;
  small?: boolean;
}) {
  if (!actions.length) return null;
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      {actions.map((a) => (
        <Button key={a.id} size="sm" variant={a.sends ? "primary" : "secondary"} isDisabled={disabled} onPress={() => onRun(a)} className={small ? "h-7 px-2 text-xs" : "pointer-coarse:h-10"} data-action={a.id}>
          {a.title}
        </Button>
      ))}
    </div>
  );
}
