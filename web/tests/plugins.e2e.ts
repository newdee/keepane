// UnifyTerm's plugins on the page (docs/design/ut-plugins-web.md), against
// the stand-in `ut` the test server starts (e2e/fake-ut.mjs): its plugins and
// their data come from e2e/ut-fixture.json, and what the page asked to be done
// is read back from the file it writes (UT_ASKED), never from the page.
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { expect } from "e2e";
import { dialog, test } from "../e2e/fixtures.ts";
import { STYLES } from "../src/pageStyles.ts";
import { UT_ASKED, kp, page, portOf, token } from "../e2e/keepane.ts";

type Row = { id: string; parent?: string; cells: { name: string; pid: number } };
const fixture = createRequire(import.meta.url)("../e2e/ut-fixture.json") as {
  plugins: { name: string; manifest?: { actions?: { id: string; title: string; confirm?: string }[] }; rows?: { all: Row[] }; [k: string]: unknown }[];
};
const plugin = (name: string) => fixture.plugins.find((p) => p.name === name)!;
const procs = plugin("procs");
const rows = procs.rows!.all;
const action = (p: string, id: string) => plugin(p).manifest!.actions!.find((a) => a.id === id)!;

type Asked = { plugin: string; method: string; params: Record<string, unknown> };
/** What the page asked the stand-in `ut` to do, oldest first. */
const asked = (): Asked[] => {
  try {
    return readFileSync(UT_ASKED, "utf8")
      .split("\n")
      .filter(Boolean)
      .map((l) => JSON.parse(l) as Asked);
  } catch {
    return [];
  }
};
const runs = (id: string) => asked().filter((a) => a.method === "action/run" && a.params.action === id);

/** Each element's text against what is behind it (its own fill, else the
 *  nearest one under it): WCAG ratio, 2 places. For text with no fill. */
const onPaper = (browser: { evaluate: <T, A>(f: (a: A) => T, a: A) => Promise<T> }, css: string) =>
  browser.evaluate((sel: string) => {
    const ink = document.createElement("canvas").getContext("2d", { willReadFrequently: true })!;
    const rgba = (c: string): number[] => {
      ink.clearRect(0, 0, 1, 1);
      ink.fillStyle = c;
      ink.fillRect(0, 0, 1, 1);
      return [...ink.getImageData(0, 0, 1, 1).data];
    };
    const lum = (c: number[]) => {
      const [r, g, b] = c.slice(0, 3).map((v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const behind = (el: Element | null): number[] => {
      for (let e = el; e; e = e.parentElement) {
        const c = rgba(getComputedStyle(e).backgroundColor);
        if (c[3] === 255) return c;
      }
      return rgba(getComputedStyle(document.body).backgroundColor);
    };
    return [...document.querySelectorAll<HTMLElement>(sel)]
      .filter((el) => el.getBoundingClientRect().width > 0)
      .map((el) => {
        const [a, b] = [lum(rgba(getComputedStyle(el).color)), lum(behind(el))].sort((x, y) => y - x);
        return { text: el.textContent ?? "", ratio: Math.round(((a + 0.05) / (b + 0.05)) * 100) / 100 };
      });
  }, css);

const cell = (id: string) => `[data-row="${id}"] [role="cell"]`;
const shownRows = (browser: { evaluate: <T>(f: () => T) => Promise<T> }) =>
  browser.evaluate(() => [...document.querySelectorAll("[data-testid=plugin-table] [data-row]")].map((r) => r.getAttribute("data-row")));

test("a stopped plugin starts when picked; its table sorts, folds, shows a row's details and numbers", async ({ app, browser, screen }) => {
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await expect(browser.locator("#nav-ut")).toBeVisible();
  // Said to be UnifyTerm's: keepane may have plugins of its own one day.
  await expect(browser.locator("#nav-ut")).toContainText("UT");
  await expect(browser.locator("[data-testid=plugins] h2")).toContainText("UnifyTerm");
  await browser.locator('[data-plugin="procs"]').click();
  // Started by the page, as UnifyTerm's window starts it.
  await expect.poll(() => asked().some((a) => a.plugin === "procs" && a.method === "plugin/start")).toBe(true);
  const table = browser.locator("[data-testid=plugin-table]");
  await expect(table).toBeVisible({ timeout: 15_000 });

  // A tree: every row, each under its parent.
  await expect.poll(() => shownRows(browser)).toEqual(["1", "20", "21", "30"]);
  // Folded all: the roots only.
  await screen.getByRole("button", "全部收起").click();
  await expect.poll(() => shownRows(browser)).toEqual(rows.filter((r) => !r.parent).map((r) => r.id));
  await screen.getByRole("button", "全部展开").click();
  await expect.poll(() => shownRows(browser)).toHaveLength(rows.length);

  // As a list, by PID, the highest first.
  await screen.getByRole("button", "平铺显示").click();
  const pid = screen.getByRole("columnheader", "PID");
  await pid.click();
  await pid.click();
  const byPid = [...rows].sort((a, b) => b.cells.pid - a.cells.pid).map((r) => r.id);
  await expect.poll(() => shownRows(browser)).toEqual(byPid);

  // The numbers of the whole view, then of the row picked.
  const stats = browser.locator("[data-testid=plugin-stats]");
  await expect(stats).toContainText("Processes");
  await browser.locator(cell("21")).first().click();
  await expect(stats).toContainText("Threads");
  await expect(stats).toContainText("7");
  // Its details: fields, and its file shown as a picture.
  const details = browser.locator("[data-testid=plugin-details]");
  await expect(details).toContainText("bash");
  await expect(browser.locator("[data-testid=plugin-details] img")).toBeVisible();
  await expect.poll(() => browser.evaluate(() => document.querySelector<HTMLImageElement>("[data-testid=plugin-details] img")?.naturalWidth ?? 0)).toBe(1);

  // The filter asks the plugin for its own rows; its count is the plugin's.
  await browser.locator('[data-filter="mine"]').click();
  await expect.poll(() => shownRows(browser)).toEqual(["21"]);
  await browser.locator('[data-filter="all"]').click();
});

test("an action on rows marked is confirmed in the plugin's words, then sent with them", async ({ app, browser, screen }) => {
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="procs"]').click();
  await expect(browser.locator("[data-testid=plugin-table]")).toBeVisible({ timeout: 15_000 });
  const before = runs("kill").length;
  const kill = action("procs", "kill");
  await screen.getByRole("checkbox", "标记 sshd").check();
  await screen.getByRole("checkbox", "标记 cron").check();
  await browser.locator('[data-action="kill"]').click();
  const ask = screen.getByRole("alertdialog", kill.title);
  await expect(browser.locator("[data-testid=plugin-confirm]")).toHaveText(kill.confirm!);
  await expect(ask).toContainText("sshd");
  await expect(ask).toContainText("cron");
  // Cancelled: nothing sent.
  await ask.getByRole("button", "取消").click();
  await expect(ask).toHaveCount(0);
  expect(runs("kill").length).toBe(before);
  await browser.locator('[data-action="kill"]').click();
  await screen.getByRole("alertdialog", kill.title).getByRole("button", kill.title).click();
  await expect.poll(() => runs("kill").length).toBe(before + 1);
  const sent = runs("kill").at(-1)!.params;
  expect(sent.items).toEqual(["20", "30"]);
  expect(sent.confirmed).toBe(true);
  expect(sent.view).toBe("procs");
});

test("a command a plugin opens runs on the computer only after it is shown and confirmed", async ({ app, browser, screen }) => {
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="procs"]').click();
  await expect(browser.locator("[data-testid=plugin-table]")).toBeVisible({ timeout: 15_000 });
  const windows = () => kp("list-panes", "-a", "-F", "#{pane_id} #{window_name}").split("\n").filter((l) => l.includes(" procs "));
  const had = windows().length;
  await browser.locator(cell("21")).first().click();
  await browser.locator('[data-action="shell"]').click();
  const ask = screen.getByRole("alertdialog", "在电脑上运行这条命令？");
  const shell = procs.shell as { title: string; command: string[] };
  await expect(ask).toContainText(shell.command.join(" "));
  await ask.getByRole("button", "运行").click();
  await expect.poll(() => windows().length).toBe(had + 1);
  const made = windows().at(-1)!;
  expect(made.split(" ").slice(1).join(" ")).toBe(`procs ${shell.title}`);
  kp("kill-pane", "-t", made.split(" ")[0]);
});

test("mail: Markdown and HTML drawn safely, an attachment shown, a reply and a new one sent", async ({ app, browser, screen }) => {
  const t = token();
  const mail = plugin("mail") as unknown as { threads: Record<string, { messages: { id: string }[] }>; attachment: string };
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="mail"]').click();
  await browser.locator('[data-item="t1"]').click();
  const m1 = browser.locator('[data-message="m1"]');
  await expect(browser.locator('[data-message="m1"] strong')).toHaveText("Ready");
  await expect(browser.locator('[data-message="m1"] li')).toHaveCount(2);
  // The attachment: its file, shown over the page.
  await m1.getByRole("button", "notes.txt").click();
  const shown = dialog(screen, "notes.txt 的预览");
  await expect(browser.locator('pre[aria-label="文件内容"]')).toHaveText(mail.attachment.trimEnd());
  await shown.press("Escape");
  await expect(shown).toHaveCount(0);

  // A reply: the box under the conversation.
  const before = runs("reply").length;
  await browser.locator("[data-testid=plugin-thread] textarea").fill(`reply ${t}`);
  await browser.locator("[data-testid=plugin-thread]").getByRole("button", "Reply").click();
  await expect.poll(() => runs("reply").length).toBe(before + 1);
  expect(runs("reply").at(-1)!.params).toMatchObject({ item: "t1", compose: { body: `reply ${t}` } });

  // A new one: from the list.
  await browser.locator('[data-action="write"]').click();
  const box = dialog(screen, "New mail");
  await box.getByRole("textbox").fill(`new ${t}`);
  await box.getByRole("button", "发送").click();
  await expect.poll(() => runs("write").at(-1)?.params.compose).toEqual({ body: `new ${t}` });
  expect(runs("write").at(-1)!.params.item).toBeUndefined();

  // HTML: nothing run, nothing fetched, links only to the web.
  await browser.locator('[data-item="t2"]').click();
  const m2 = browser.locator('[data-message="m2"]');
  await expect(browser.locator('[data-message="m2"] b')).toHaveText("reader");
  await expect(m2).toContainText("[追踪图片]");
  await expect(m2).toContainText("[图片: Banner · img.example.com]");
  expect(await browser.locator('[data-message="m2"] img').count()).toBe(0);
  const more = m2.getByRole("link", "Read more");
  await expect(more).toHaveAttribute("href", "https://news.example.com/read");
  await expect(more).toHaveAttribute("rel", "noopener noreferrer");
  expect(await browser.evaluate(() => [...document.querySelectorAll('[data-message="m2"] a')].filter((a) => a.textContent === "bad").length)).toBe(0);
  expect(await browser.evaluate(() => (window as unknown as { __pwned?: number }).__pwned ?? null)).toBeNull();
});

test("a log's lines come in, by level; a chart's view and an old plugin say where to look", async ({ app, browser, screen }) => {
  const log = (plugin("syslog") as unknown as { log: { lines: { text: string; level: string }[] } }).log;
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="syslog"]').click();
  const lines = () => browser.evaluate(() => [...document.querySelectorAll("[data-testid=plugin-log] [data-line]")].map((l) => l.textContent ?? ""));
  await expect.poll(async () => (await lines()).filter((l) => log.lines.some((x) => l.includes(x.text))).length).toBe(log.lines.length);
  await screen.getByRole("radio", "错误").click();
  await expect.poll(lines).toHaveLength(log.lines.filter((l) => l.level === "error").length);
  expect((await lines())[0]).toContain(log.lines.find((l) => l.level === "error")!.text);

  await browser.locator('[data-plugin="charts"]').click();
  await expect(browser.locator("[data-testid=plugin-elsewhere]")).toHaveText("这个视图请在 UnifyTerm 里看。");
  await browser.locator('[data-plugin="old"]').click();
  await expect(browser.locator("[data-testid=plugin-state]")).toContainText("请更新这个插件");
});

test("a read-only page shows the plugins but has nothing to run or write", async ({ app, browser, screen }) => {
  const port = portOf(app.baseUrl);
  kp("web", "stop");
  try {
    kp("web", "-r", "-b", "127.0.0.1", "-p", port);
    await app.open(page(port, undefined, "ut"));
    await browser.locator('[data-plugin="procs"]').click();
    await expect(browser.locator("[data-testid=plugin-table]")).toBeVisible({ timeout: 15_000 });
    await browser.locator(cell("21")).first().click();
    await expect(browser.locator("[data-testid=plugin-details]")).toBeVisible();
    await expect(screen.getByRole("checkbox", "标记 bash")).toHaveCount(0);
    await expect(browser.locator("[data-action]")).toHaveCount(0);
    await browser.locator('[data-plugin="mail"]').click();
    await browser.locator('[data-item="t1"]').click();
    await expect(browser.locator('[data-message="m1"]')).toBeVisible();
    await expect(browser.locator("[data-testid=plugin-thread] textarea")).toHaveCount(0);
    await expect(browser.locator("[data-action]")).toHaveCount(0);
  } finally {
    kp("web", "stop");
    kp("web", "-b", "127.0.0.1", "-p", port);
  }
});

test("what an action opens: a link to tap here, and a file of the computer shown here", async ({ app, browser, screen }) => {
  const dump = procs.dump as { url: string; name: string; text: string };
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="procs"]').click();
  await expect(browser.locator("[data-testid=plugin-table]")).toBeVisible({ timeout: 15_000 });
  await browser.locator('[data-action="dump"]').click();
  const ran = dialog(screen, action("procs", "dump").title);
  const link = ran.getByRole("link", dump.url);
  await expect(link).toHaveAttribute("href", dump.url);
  await expect(link).toHaveAttribute("rel", "noopener noreferrer");
  await expect(ran).toContainText("请在电脑上打开文件夹 ut-files。");
  await ran.getByRole("button", `查看 ${dump.name}`).click();
  await expect(browser.locator('pre[aria-label="文件内容"]')).toHaveText(dump.text.trimEnd());
  expect(runs("dump").length).toBeGreaterThan(0);
});

test("text an action gives to copy goes to this browser's clipboard, or is shown to copy by hand", async ({ app, browser, screen }) => {
  const bash = rows.find((r) => r.id === "21")!.cells.name;
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="procs"]').click();
  await expect(browser.locator("[data-testid=plugin-table]")).toBeVisible({ timeout: 15_000 });
  // A clipboard that takes it: kept where the test reads it.
  await browser.evaluate(() => {
    const w = window as unknown as { __copied?: string };
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async (s: string) => void (w.__copied = s) } });
    return null;
  });
  await browser.locator(cell("21")).first().click();
  await browser.locator('[data-action="copy"]').click();
  await expect.poll(() => browser.evaluate(() => (window as unknown as { __copied?: string }).__copied ?? null)).toBe(bash);
  await expect(screen.getByText("已复制")).toBeVisible();
  // One that refuses (no tap of its own): the text shown, to copy by hand.
  await browser.evaluate(() => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async () => Promise.reject(new Error("no")) } });
    document.execCommand = () => false;
    return null;
  });
  await browser.locator('[data-action="copy"]').click();
  await expect(browser.locator("[data-testid=plugin-copy]")).toHaveText(bash);
  expect(runs("copy").every((r) => r.params.item === "21")).toBe(true);
});

test("a table's next page is read when asked for, added under the rows read", async ({ app, browser, screen }) => {
  const many = (procs.rows as unknown as Record<string, Row[]>).many;
  const size = procs.page as number;
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="procs"]').click();
  await expect(browser.locator("[data-testid=plugin-table]")).toBeVisible({ timeout: 15_000 });
  await browser.locator('[data-filter="many"]').click();
  await expect.poll(() => shownRows(browser)).toEqual(many.slice(0, size).map((r) => r.id));
  await screen.getByRole("button", "更多").click();
  await expect.poll(() => shownRows(browser)).toEqual(many.map((r) => r.id));
  await expect(screen.getByRole("button", "更多")).toHaveCount(0);
  await browser.locator('[data-filter="all"]').click();
});

test("with no plugins to show, there is no Plugins place, and a page left there opens on Now", async ({ app, browser }) => {
  // The server's answer to the page's peek (src/web/plugins.rs, its tests
  // cover when it says so): none here. Everything else as it is.
  await browser.addInitScript(() => {
    const real = window.fetch.bind(window);
    window.fetch = (input: RequestInfo | URL, init?: RequestInit) =>
      String(input instanceof Request ? input.url : input).includes("/api/ut/plugins?peek=1")
        ? Promise.resolve(new Response(JSON.stringify({ available: false }), { headers: { "Content-Type": "application/json" } }))
        : real(input, init);
  });
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await expect(browser.locator("#nav-now")).toHaveAttribute("aria-current", "page");
  await expect(browser.locator("#nav-ut")).toHaveCount(0);
  await expect(browser.locator("[data-testid=plugins]")).toHaveCount(0);
  await expect(browser.locator("#nav-shares")).toBeVisible();
});

test("a view an action opens is read for what it was opened for, until it is picked by hand", async ({ app, browser, screen }) => {
  const children = procs.children as Record<string, Row[]>;
  const items = plugin("mail").items as { id: string; subtitle: string }[];
  const before = asked().length;
  const since = () => asked().slice(before);
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="procs"]').click();
  await expect(browser.locator("[data-testid=plugin-table]")).toBeVisible({ timeout: 15_000 });
  await browser.locator('[data-view="procs"]').click();

  // From init's row: the children view, of init, its rows and its numbers.
  await browser.locator(cell("1")).first().click();
  await browser.locator('[data-action="children"]').click();
  await expect.poll(() => shownRows(browser)).toEqual(children["1"].map((r) => r.id));
  await expect(browser.locator("[data-testid=plugin-stats]")).toContainText("1");
  await expect.poll(() => since().filter((a) => a.params.of === "1").map((a) => a.method).sort()).toEqual(["rows/list", "stats/get"]);

  // Picked by hand: no `of`, the plugin's last one.
  const told = since().length;
  await browser.locator('[data-view="children"]').click();
  await browser.locator('[data-view="procs"]').click();
  await browser.locator('[data-view="children"]').click();
  await expect.poll(() => shownRows(browser)).toEqual(children[""].map((r) => r.id));
  expect(since().length).toBe(told);
  await browser.locator('[data-view="procs"]').click();

  // An inbox the same way: one sender's mail, then all again.
  await browser.locator('[data-plugin="mail"]').click();
  await browser.locator('[data-item="t1"]').click();
  await browser.locator('[data-action="from"]').click();
  const from = items.find((i) => i.id === "t1")!.subtitle;
  const listed = () => browser.evaluate(() => [...document.querySelectorAll("[data-testid=plugin-items] [data-item]")].map((r) => r.getAttribute("data-item")));
  await expect.poll(listed).toEqual(items.filter((i) => i.subtitle === from).map((i) => i.id));
  await expect.poll(() => since().some((a) => a.method === "items/list" && a.params.of === from)).toBe(true);
  await screen.getByRole("tab", "Inbox").click();
  await expect.poll(listed).toEqual(items.map((i) => i.id));
});

test("in the page's light and dark colours, a plugin's colours are the page's and read; a log is on the terminal's paper", async ({ app, browser }) => {
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  // Expected from the server, not the page: the terminal theme it serves.
  const theme = await browser.evaluate(() =>
    fetch("/api/theme", { headers: { "X-Keepane-Key": localStorage.getItem("keepane-key") ?? "" } }).then((r) => r.json() as Promise<{ bg: string }>),
  );
  const rgb = (hex: string) => {
    const h = hex.replace("#", "");
    return `rgb(${[0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)).join(", ")})`;
  };
  try {
    for (const mode of ["light", "dark"]) {
      await browser.evaluate((m) => (localStorage.setItem("keepane-mode", m), null), mode);
      await browser.reload();
      await expect.poll(() => browser.evaluate((m) => document.documentElement.classList.contains(m), mode)).toBe(true);
      await browser.locator('[data-plugin="procs"]').click();
      await browser.locator('[data-view="procs"]').click();
      await expect(browser.locator("[data-testid=plugin-table] .tag")).not.toHaveCount(0);
      // bash's state is red: the page's red, which reads on the page.
      const red = await browser.evaluate(() => {
        const probe = document.createElement("span");
        probe.style.color = "var(--danger)";
        document.body.append(probe);
        const want = getComputedStyle(probe).color;
        probe.remove();
        const tag = [...document.querySelectorAll<HTMLElement>("[data-testid=plugin-table] .tag")].find((x) => x.textContent === "busy")!;
        return { want, got: getComputedStyle(tag).color };
      });
      expect(red.got, mode).toBe(red.want);
      expect((await onPaper(browser, "[data-testid=plugin-table] .tag")).filter((c) => c.ratio < 3), mode).toEqual([]);

      await browser.locator('[data-plugin="syslog"]').click();
      await expect(browser.locator("[data-testid=plugin-log] [data-line]").first()).toBeVisible({ timeout: 10_000 });
      const paper = await browser.evaluate(() => getComputedStyle(document.querySelector("[data-testid=plugin-log] [data-line]")!.parentElement!).backgroundColor);
      expect(paper, mode).toBe(rgb(theme.bg));
    }
  } finally {
    await browser.evaluate(() => (localStorage.removeItem("keepane-mode"), null));
    await browser.reload();
  }
});

test("every page style reaches the plugin page: its bars, bubbles, box to write in, send button, tags and rows", async ({ app, browser }) => {
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  const hooks = [".bar", ".bubble", ".composer", ".send-btn", ".row-press"];
  const count = (css: string) => browser.evaluate((c) => document.querySelectorAll(c).length, css);
  try {
    for (const style of STYLES) {
      await browser.evaluate((s) => (s === "default" ? localStorage.removeItem("keepane-style") : localStorage.setItem("keepane-style", s), null), style);
      await browser.reload();
      await browser.locator('[data-plugin="mail"]').click();
      await browser.locator('[data-item="t1"]').click();
      await expect(browser.locator("[data-testid=plugin-thread] .bubble").first()).toBeVisible();
      for (const h of hooks) expect(await count(`[data-testid=plugins] ${h}`), `${style} ${h}`).toBeGreaterThan(0);
      // The style's own rule reaches it: tui draws a bubble's edge as a line.
      const edge = await browser.evaluate(() => getComputedStyle(document.querySelector("[data-testid=plugin-thread] .bubble")!).borderTopWidth);
      if (style === "default" || style === "tui") expect(edge, style).toBe(style === "tui" ? "1px" : "0px");
      await browser.locator('[data-plugin="procs"]').click();
      await browser.locator('[data-view="procs"]').click();
      await expect.poll(() => count("[data-testid=plugin-table] .tag")).toBeGreaterThan(0);
    }
  } finally {
    await browser.evaluate(() => (localStorage.removeItem("keepane-style"), null));
    await browser.reload();
  }
});

test("a mail's list has its marks, its item actions are by its title; a log opened for a row is named after it; numbers as written", async ({ app, browser }) => {
  await app.open(page(portOf(app.baseUrl), undefined, "ut"));
  await browser.locator('[data-plugin="mail"]').click();
  await browser.locator('[data-item="t1"]').click();
  await expect(browser.locator("[data-testid=plugin-thread] li").first()).toBeVisible();
  expect(await browser.evaluate(() => getComputedStyle(document.querySelector("[data-testid=plugin-thread] li")!).listStyleType)).toBe("disc");
  // Archive, on the conversation: beside its title, none under the list.
  await expect(browser.locator('[data-testid=plugin-thread] [data-action="archive"]')).toBeVisible();
  await expect(browser.locator('[data-testid=plugin-items] [data-action="archive"]')).toHaveCount(0);

  await browser.locator('[data-plugin="procs"]').click();
  await browser.locator('[data-view="procs"]').click();
  await browser.locator(cell("21")).first().click();
  await browser.locator('[data-action="plog"]').click();
  const name = rows.find((r) => r.id === "21")!.cells.name;
  await expect(browser.locator('[role="tab"][aria-selected="true"]').last()).toHaveText(new RegExp(`· ${name}$`));
  await browser.locator('[data-view="procs"]').click();

  const many = (procs.rows as unknown as Record<string, Row[]>).many;
  await browser.locator('[data-filter="many"]').click();
  await expect(browser.locator(cell("w1")).nth(1)).toHaveText(String(many[0].cells.pid));
  // A trend's last number too.
  await expect(browser.locator("[data-testid=plugin-stats]")).toContainText("12345");
  await browser.locator('[data-filter="all"]').click();
});
