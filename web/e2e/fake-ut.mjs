#!/usr/bin/env node
// A stand-in for UnifyTerm's `ut` in the browser tests: `--version` as ut
// says it, and `plugin serve` speaking bridge 1 (UnifyTerm's
// docs/plan-plugin-serve.md) with the plugins in ut-fixture.json. What the
// page asked to be done (`action/run`, `plugin/start`), and each read it sent
// with an `of`, is written, a JSON
// line each, to the file FAKE_UT_ASKED names: the tests read it from there.
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const fixture = JSON.parse(fs.readFileSync(path.join(here, "ut-fixture.json"), "utf8"));

if (process.argv[2] === "--version") {
  console.log(`ut ${fixture.ut} (fake, 99 commands)`);
  process.exit(0);
}
if (process.argv[2] !== "plugin" || process.argv[3] !== "serve") {
  console.error("fake ut: only --version and plugin serve");
  process.exit(2);
}

const asked = process.env.FAKE_UT_ASKED;
const files = path.join(path.dirname(asked || path.join(here, "x")), "ut-files");
fs.mkdirSync(files, { recursive: true });
// A 1×1 PNG: a row's file the page shows as a picture.
const PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

const send = (m) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...m }) + "\n");
const note = (method, params) => send({ method, params });
const record = (what) => asked && fs.appendFileSync(asked, JSON.stringify(what) + "\n");

const states = Object.fromEntries(fixture.plugins.map((p) => [p.name, p.starts]));
const byName = Object.fromEntries(fixture.plugins.map((p) => [p.name, p]));
let streams = 0;

class Refused extends Error {
  constructor(code, message, data) {
    super(message);
    this.code = code;
    this.data = data;
  }
}

function listed(p) {
  const st = states[p.name];
  return { name: p.name, state: st, ...(st === "running" ? { manifest: p.manifest } : {}) };
}

function pluginCall(name, method, params) {
  const p = byName[name];
  if (!p) throw new Refused(-32001, `no plugin ${name}`);
  if (states[name] !== "running") throw new Refused(-32002, `${name} is ${states[name]}`);
  switch (method) {
    case "rows/list": {
      if (params.of !== undefined) record({ plugin: name, method, params });
      // A view opened for something (`of`); with none, the last one's.
      if (params.view === "children") return { rows: p.children[params.of ?? ""] ?? [], next: null };
      const all = p.rows[params.filter || "all"] ?? [];
      const q = (params.query || "").toLowerCase();
      const hit = q ? all.filter((r) => JSON.stringify(r.cells).toLowerCase().includes(q)) : all;
      // Pages of `page` rows; the cursor is where the next one starts.
      const from = Number(params.cursor ?? 0);
      const rows = hit.slice(from, from + p.page);
      const next = from + p.page < hit.length ? String(from + p.page) : null;
      return { rows, next, counts: Object.fromEntries(Object.entries(p.rows).map(([k, v]) => [k, v.length])) };
    }
    case "row/get": {
      const r = p.rows.all.find((x) => x.id === params.id);
      if (!r) throw new Refused(-32602, `no row ${params.id}`);
      const out = { title: r.cells.name, fields: [{ label: "PID", value: r.cells.pid }], text: `details of ${r.cells.name}`, format: "text" };
      if (r.id === "21") {
        const f = path.join(files, "bash.png");
        fs.writeFileSync(f, Buffer.from(PNG, "base64"));
        out.file = f;
      }
      return out;
    }
    case "stats/get":
      if (params.of !== undefined) record({ plugin: name, method, params });
      if (params.view === "children") return { stats: [{ label: "Of", value: params.of ?? "the last" }] };
      return { stats: p.stats[params.item ?? ""] ?? p.stats[""] };
    case "items/list":
      if (params.of !== undefined) record({ plugin: name, method, params });
      return { items: params.of === undefined ? p.items : p.items.filter((i) => i.subtitle === params.of), next: null };
    case "thread/get":
      return p.threads[params.id];
    case "file/get": {
      const f = path.join(files, "notes.txt");
      fs.writeFileSync(f, p.attachment);
      return { path: f };
    }
    case "log/open": {
      const stream = `s${++streams}`;
      setTimeout(() => {
        const t0 = Date.now();
        // A process's log: syslog's lines, as procs has none of its own.
        const lines = (p.log ?? byName.syslog.log).lines.map((l, i) => ({ time: t0 + i, ...l }));
        note("plugin/notice", { plugin: name, method: "log/lines", params: { stream, lines } });
      }, 100);
      return { stream, title: (p.log ?? byName.syslog.log).title, sources: (p.log ?? byName.syslog.log).sources };
    }
    case "log/close":
      return {};
    case "action/run": {
      record({ plugin: name, method, params });
      const a = p.manifest.actions.find((x) => x.id === params.action);
      if (!a) throw new Refused(-32601, `no action ${params.action}`);
      if (a.confirm && params.confirmed !== true) throw new Refused(-32005, "confirm first", { confirm: a.confirm });
      if (a.id === "shell") return { tab: p.shell };
      if (a.id === "snapshot") return { note: "snapshot taken" };
      if (a.id === "dump") {
        const f = path.join(files, p.dump.name);
        fs.writeFileSync(f, p.dump.text);
        return { note: "dumped", opens: [{ url: p.dump.url, local: false }, { path: f }, { path: files, folder: true }] };
      }
      if (a.id === "copy") return { copy: p.rows.all.find((r) => r.id === params.item).cells.name };
      if (a.id === "children") return { open: { view: "children", of: params.item } };
      if (a.id === "plog") return { open: { view: "plog", item: params.item } };
      if (a.id === "from") return { open: { view: "inbox", of: p.items.find((i) => i.id === params.item).subtitle } };
      return {};
    }
    default:
      throw new Refused(-32601, `fake ut: no ${method}`);
  }
}

function answer(method, params) {
  switch (method) {
    case "hello":
      return { bridge: 1, ut: fixture.ut, protocol: 1 };
    case "plugins/list":
      return { plugins: fixture.plugins.map(listed) };
    case "plugin/start": {
      record({ plugin: params.plugin, method });
      if (states[params.plugin] === "stopped") {
        states[params.plugin] = "starting";
        note("plugin/state", { name: params.plugin, state: "starting" });
        setTimeout(() => {
          states[params.plugin] = "running";
          note("plugin/state", { name: params.plugin, state: "running" });
        }, 200);
      }
      return {};
    }
    case "plugin/stop":
      return {};
    case "plugin/call":
      return pluginCall(params.plugin, params.method, params.params ?? {});
    default:
      throw new Refused(-32601, `fake ut: no ${method}`);
  }
}

readline.createInterface({ input: process.stdin }).on("line", (l) => {
  if (!l.trim()) return;
  const m = JSON.parse(l);
  if (m.id === undefined) return;
  try {
    send({ id: m.id, result: answer(m.method, m.params ?? {}) });
  } catch (e) {
    send({ id: m.id, error: { code: e.code ?? -32603, message: e.message, ...(e.data !== undefined ? { data: e.data } : {}) } });
  }
}).on("close", () => process.exit(0));
