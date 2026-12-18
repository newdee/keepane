// UnifyTerm's plugin protocol as the page reads it: the types are made from
// UnifyTerm's schema (schema.ts, `npm run schema`); here, only what keepane
// changes on the way (a path made a token, Markdown made HTML) and its own
// API's shapes. docs/design/ut-plugins-web.md says how.
import type * as S from "./schema";

/** A colour by name: the protocol's six, a rule's (`faint` too), or one it
 *  does not know yet, drawn plain. */
export type Tone = S.Color | S.RowTone;

/** A tag: the protocol's (`S.Tag`), or one the page draws itself (`faint`). */
export type Tag = S.Tag | { text: string; color?: Tone | null };
export type Action = S.Action;
export type Column = S.Column;
export type Component = S.Component;
export type View = S.View;
export type Rule = S.Rule;
export type Manifest = S.Manifest;
export type Item = S.Item;
export type Row = S.Row;
export type Rows = S.RowsList;

export type PluginState = S.State;
export type Plugin = S.Shown;

/** `GET /api/ut/plugins`. */
export type Plugins =
  | { available: false; why?: string }
  | {
      available: true;
      ut: string;
      plugins: Plugin[];
      /** `view/changed` heard: by plugin, by view ("" for all of it), how many times. */
      changed: Record<string, Record<string, number>>;
      status: Record<string, S.Status>;
    };

/** A message; Markdown made into HTML by keepane (its own HTML escaped). */
export type Message = S.Message & { html?: string };
export type Thread = Omit<S.Thread, "messages"> & { messages: Message[] };

/** A row's details; `file` a token for a file on the computer (keepane gave
 *  it in place of its path), Markdown made into HTML. */
export type RowDetail = S.RowDetails & { html?: string };

export type Stat = S.Stat;

/** An action's answer, as keepane hands it on: a path (`preview`, `opens`)
 *  is a token; a `tab` is kept by keepane, the page gets its token `t`. */
export type Ran = Omit<S.ActionAnswer, "tab"> & { tab?: (S.TabOpen & { t: string }) | null };

export type RpcError = { code: number; message: string; data?: unknown };
export type Answer<T> = { result: T } | { error: RpcError };

/** A log's lines: [number, time, level, source, text]. */
export type LogLine = [number, number, string | null, string | null, string];
export type LogRead = {
  lines: LogLine[];
  next: number;
  dropped: boolean;
  ended: string | null;
  title?: string | null;
  sources?: string[] | null;
};
