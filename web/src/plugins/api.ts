// The page's requests for UnifyTerm's plugins (src/web/plugins.rs).
import { getJson, key, post } from "../api";
import type { Answer, LogRead, Plugins, RpcError } from "./types";

/** serve's code for an action that must be confirmed first. */
export const MUST_CONFIRM = -32005;

export class PluginError extends Error {
  code: number;
  data?: unknown;
  constructor(e: RpcError) {
    super(e.message);
    this.code = e.code;
    this.data = e.data;
  }
}

const json = (v: unknown) => JSON.stringify(v);

async function answer<T>(r: Response): Promise<T> {
  const a = (await r.json()) as Answer<T>;
  if ("error" in a) throw new PluginError(a.error);
  return a.result;
}

export const listPlugins = () => getJson<Plugins>("/api/ut/plugins");

/** Whether there are plugins to show at all (the page's places). */
export const peekPlugins = async () => (await getJson<{ available: boolean }>("/api/ut/plugins?peek=1")).available;

export const startPlugin = async (plugin: string) => answer<unknown>(await post("/api/ut/plugins/start", json({ plugin })));

/** A plugin asked `method` (`items/list`, `rows/list`, `action/run`…). */
export async function call<T>(plugin: string, method: string, params: Record<string, unknown>): Promise<T> {
  return answer<T>(await post("/api/ut/plugins/call", json({ plugin, method, params })));
}

export async function openLog(plugin: string, view: string, item: string | null, filter: string | null) {
  return answer<{ log: number; title?: string | null; sources?: string[] | null }>(
    await post("/api/ut/plugins/log/open", json({ plugin, view, item, filter })),
  );
}

/** A log's lines after number `after`; null: it was closed (open it again). */
export async function readLog(log: number, after: number): Promise<LogRead | null> {
  const r = await fetch(`/api/ut/plugins/log?log=${log}&after=${after}`, { cache: "no-store", headers: { "X-Keepane-Key": key } });
  if (r.status === 404) return null;
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  return (await r.json()) as LogRead;
}

/** Where the page gets the file a token stands for (`view`: to show it). */
export const fileUrl = (token: string, view = true) =>
  `/api/ut/plugins/file?t=${encodeURIComponent(token)}${view ? "&view=1" : ""}`;

/** A token's file name (keepane's tokens end with it). */
export const tokenName = (token: string) => token.slice(token.indexOf("/") + 1);

export const runTab = async (t: string) => (await post("/api/ut/plugins/tab", json({ t }))).text();
