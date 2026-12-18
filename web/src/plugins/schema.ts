// Made by `npm run schema` from schema.json (UnifyTerm 0.41.0): do not edit.

/**
 * What UnifyTerm asks for before the action runs: `"compose"`, or `{"form": {...}}`. One this
 * version does not know is read, and the action left out.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Input".
 */
export type Input = unknown;
/**
 * What an action acts on.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Scope".
 */
export type Scope = "view" | "item" | "thread" | "message";
/**
 * What the plugin asked to open, as the web page is given it.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "BridgeOpened".
 */
export type BridgeOpened =
  | {
      local: boolean;
      url: string;
    }
  | {
      folder: boolean;
      path: string;
    };
/**
 * What a form's field was given: text, or the people of a `people` field.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "FormValue".
 */
export type FormValue = string | string[];
/**
 * An answer to an invitation: the person's, or one of the people's.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Answer".
 */
export type Answer = ("accepted" | "tentative" | "declined" | "unknown") | "invited";
/**
 * The person's answer.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ConfirmAnswer".
 */
export type ConfirmAnswer = ("yes" | "no") | "cannot";
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ChartKind".
 */
export type ChartKind = "line" | "area" | "bar" | "scatter" | "unknown";
/**
 * One of the theme's colors, by name: UnifyTerm draws it as the theme in use has it, so a
 * plugin looks right in every theme, dark or light. A name this version does not know is no color.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Color".
 */
export type Color = "red" | "green" | "yellow" | "blue" | "magenta" | "cyan" | "unknown";
/**
 * What a column's cells are, and so how they are shown and sorted.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ColumnKind".
 */
export type ColumnKind = "text" | "number" | "time" | "bytes" | "share" | "tag" | "trend" | "unknown";
/**
 * A part a view is made of (0.21). A type this version does not know is read, and the view drawn
 * as its kind.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Component".
 */
export type Component =
  | {
      type: "list";
    }
  | {
      type: "detail";
    }
  | {
      type: "composer";
    }
  | {
      /**
       * Its rows as a tree, each under the row its `parent` names (0.25).
       */
      tree?: boolean | string;
      type: "table";
    }
  | {
      /**
       * What the numbers are of: the whole view, or the row at the cursor of its table.
       */
      follows?: ("view" | "unknown") | "row";
      type: "stats";
    }
  | {
      /**
       * The fields that may be changed; none: an entry is removed and added again.
       */
      editable?: string[];
      fields: Field[];
      /**
       * Agents may propose entries, which the person takes or not (0.22).
       */
      proposals?: boolean;
      type: "sources";
    }
  | {
      /**
       * What the chart is of: the whole view, or the row at the cursor of the table above it.
       */
      follows?: ("view" | "unknown") | "row";
      type: "chart";
    }
  | {
      type: "log";
      /**
       * Over the lines, how many came in each stretch of time, by level (0.26).
       */
      volume?: boolean;
    }
  | {
      /**
       * The rule whose states color the segments.
       */
      states?: string | null;
      type: "timeline";
    }
  | {
      type: "calendar";
    }
  | {
      type: "unknown";
    };
/**
 * What a field takes.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "FieldKind".
 */
export type FieldKind = "unknown" | "text" | "secret" | "multiline" | "people" | "choice" | "date" | "time";
/**
 * A word on a row ("urgent", a group's name), in one of the theme's colors when given.
 * A plain string is a tag without a color.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Tag".
 */
export type Tag =
  | string
  | {
      color?: Color | null;
      text: string;
    };
/**
 * What a chart under a table is of (0.23), or a line of numbers (0.25). A word this version does
 * not know is the whole view, and said.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Follows".
 */
export type Follows = ("view" | "unknown") | "row";
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Waiting".
 */
export type Waiting = "you" | "them";
/**
 * How much a log line matters.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Level".
 */
export type Level = ("trace" | "debug" | "info" | "warn" | "error") | "unknown";
/**
 * How a whole row is marked: faint (stopped, done), or its first cell in one of the theme's colors.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "RowTone".
 */
export type RowTone = string;
/**
 * What UnifyTerm starts a plugin for.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "StartedFor".
 */
export type StartedFor = "window" | "check" | "tools" | "web";
/**
 * How a plugin is, as the web page is told.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "State".
 */
export type State = "running" | "stopped" | "starting" | "failed" | "outdated";
/**
 * How a view is reached. A way this version does not know is read as directly, and said.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Opened".
 */
export type Opened = ("directly" | "unknown") | "from-item";
/**
 * Where a view may be shown.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Place".
 */
export type Place = "main" | "side";
/**
 * A field of a source, as UnifyTerm and the plugin pass it (0.21): words, or the name of one of
 * the plugin's secrets (a field of kind `secret`; UnifyTerm keeps its value, the plugin reads it
 * with `secret/get`).
 * A number or a yes/no the plugin gives is read as its words: one such field does not make the
 * whole list unreadable.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceValue".
 */
export type SourceValue =
  | {
      secret: string;
    }
  | string
  | number
  | boolean;
/**
 * Where a source comes from: the settings (read only here), or added here.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceFrom".
 */
export type SourceFrom = ("settings" | "here") | "unknown";
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Tone".
 */
export type Tone = "fine" | "waiting" | "wrong";
/**
 * Whether a table's rows are a tree (0.25), and how it opens: written `true` (a tree), `"flat"` (a
 * tree, shown flat first: the busiest rows of the whole table first) or `false`. Another word is a
 * tree, and said.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Tree".
 */
export type Tree = boolean | string;
/**
 * Whether agents may read a view. A word this version does not know is nothing, and said.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ViewAgents".
 */
export type ViewAgents = "none" | "read" | "unknown";
/**
 * How UnifyTerm draws a view. A kind this version does not know is read, and the view left out.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ViewKind".
 */
export type ViewKind = "inbox" | "agenda" | "table" | "log" | "chart" | "timeline" | "sources" | "unknown";
/**
 * What a chart's x is.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "XKind".
 */
export type XKind = ("number" | "unknown") | "time" | "category";
/**
 * What a chart's y is, and so how its values are written.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "YKind".
 */
export type YKind = ("number" | "unknown") | "bytes" | "share" | "duration";

export interface UnifyTermPluginProtocolAndUtPluginServe {
  [k: string]: unknown;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Action".
 */
export interface Action {
  /**
   * The question asked before it runs; `y` runs it.
   */
  confirm?: string | null;
  id: string;
  input?: Input | null;
  /**
   * A key that runs it, in the part `on` names. Once checked, the first of [`Action::keys`].
   */
  key?: string | null;
  /**
   * Keys that run it (0.41), each as `key`: `["-", "h"]`. Once checked, every key of the action,
   * `key` first, each once; an older UnifyTerm reads `key` only.
   */
  keys?: string[];
  /**
   * In a table, it acts on every row marked at once (`action/run`'s `items`); without it, on
   * the row at the cursor only.
   */
  many?: boolean;
  on: Scope;
  /**
   * It sends something (a message, an answer): then it must ask first.
   */
  sends?: boolean;
  title: string;
  /**
   * The views it is for; none: every view of the plugin.
   */
  views?: string[];
}
/**
 * `action/run`'s answer through the bridge: the plugin's, with what it opened meanwhile.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ActionAnswer".
 */
export interface ActionAnswer {
  /**
   * Words to copy (0.41): UnifyTerm puts them on its side's clipboard (the window: this
   * machine's; keepane's web page: the phone's), so the plugin need not write a clipboard that
   * may not be the person's.
   */
  copy?: string | null;
  /**
   * A line to show: what came of it.
   */
  note?: string | null;
  /**
   * An item to show now (a chat just started; a container's log).
   */
  open?: ItemRef | null;
  opens?: BridgeOpened[];
  /**
   * A file on this machine to show whole in place of the view (0.40), by its full path:
   * UnifyTerm reads it, draws it and turns its pages (a PDF's pages, a picture, a video played,
   * Markdown, JSON or other text); `h` or Esc goes back. An older UnifyTerm does not read this.
   */
  preview?: string | null;
  /**
   * A command to run in a new tab (a shell in a container): UnifyTerm asks first.
   */
  tab?: TabOpen | null;
}
/**
 * Where an action's answer takes the person: a view, and in it a row to choose (`item`), or whose
 * rows to show (`of`, 0.41: a search's hits, a job's runs; asked for with every list of the view
 * until another `open` changes it). For a log, a chart or a timeline, `item` is what it is of, as
 * before. A plugin gives `of` without `item` to a UnifyTerm 0.41 or later only: an older one
 * needs `item`.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ItemRef".
 */
export interface ItemRef {
  item?: string | null;
  of?: string | null;
  view: string;
}
/**
 * A command to run in a new tab, shown in full in the question asked before it runs.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "TabOpen".
 */
export interface TabOpen {
  /**
   * The program and its arguments; empty (or none given): no tab, the rest of the answer kept.
   */
  command?: string[];
  /**
   * After the plugin's name in the tab's title.
   */
  title?: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ActionDone".
 */
export interface ActionDone {
  /**
   * Words to copy (0.41): UnifyTerm puts them on its side's clipboard (the window: this
   * machine's; keepane's web page: the phone's), so the plugin need not write a clipboard that
   * may not be the person's.
   */
  copy?: string | null;
  /**
   * A line to show: what came of it.
   */
  note?: string | null;
  /**
   * An item to show now (a chat just started; a container's log).
   */
  open?: ItemRef | null;
  /**
   * A file on this machine to show whole in place of the view (0.40), by its full path:
   * UnifyTerm reads it, draws it and turns its pages (a PDF's pages, a picture, a video played,
   * Markdown, JSON or other text); `h` or Esc goes back. An older UnifyTerm does not read this.
   */
  preview?: string | null;
  /**
   * A command to run in a new tab (a shell in a container): UnifyTerm asks first.
   */
  tab?: TabOpen | null;
}
/**
 * `action/run`: an action the person chose (and confirmed, when it asks).
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ActionRunParams".
 */
export interface ActionRunParams {
  action: string;
  /**
   * What was written, for an action whose input is `compose`.
   */
  compose?: Compose | null;
  /**
   * What the form's fields were given, by field id, for an action whose input is a form.
   */
  form?: {
    [k: string]: FormValue;
  } | null;
  item?: string | null;
  /**
   * The rows marked in a table, for an action that acts on many (`many`); `item` is still the
   * row at the cursor.
   */
  items?: string[] | null;
  message?: string | null;
  view: string;
  minItems?: 0;
}
/**
 * What the person wrote: the people it goes to, and the words.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Compose".
 */
export interface Compose {
  body: string;
  cc?: string[];
  subject?: string | null;
  to?: string[];
}
/**
 * What the plugin is given back.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Answered".
 */
export interface Answered {
  answer: ConfirmAnswer;
}
/**
 * What the plugin asks with.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Asked".
 */
export interface Asked {
  message: string;
}
/**
 * `badge`: the number by the plugin in the row of tabs.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Badge".
 */
export interface Badge {
  count: number;
  view: string;
}
/**
 * `plugin/call`: a method of the plugin protocol, asked of the plugin `plugin`; `params` and the
 * answer are the protocol's (`x-methods`), `action/run`'s answer is [`ActionAnswer`].
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Called".
 */
export interface Called {
  method: string;
  params?: unknown;
  plugin: string;
}
/**
 * What a chart view draws: its type, its axes, whether its series stack, the time ranges the
 * person may choose between.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Chart".
 */
export interface Chart {
  /**
   * The ranges of a time axis (`15m`, `1h`, `7d`), the first shown first; none: what the plugin gives.
   */
  ranges?: string[];
  /**
   * Each series on the ones before it (an area, a bar).
   */
  stacked?: boolean;
  type: ChartKind;
  x?: XAxis;
  y?: YAxis;
}
export interface XAxis {
  /**
   * What a chart's x is.
   */
  kind?: ("number" | "unknown") | "time" | "category";
  title?: string;
}
export interface YAxis {
  /**
   * What a chart's y is, and so how its values are written.
   */
  kind?: ("number" | "unknown") | "bytes" | "share" | "duration";
  max?: number | null;
  min?: number | null;
  /**
   * The rule drawn as lines and bands across the chart (0.26).
   */
  rule?: string | null;
  title?: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ChartMark".
 */
export interface ChartMark {
  color?: Color | null;
  text?: string;
  x: number;
}
/**
 * `chart/points`: new points of a chart's series, to go after the ones it has.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ChartPoints".
 */
export interface ChartPoints {
  series?: SeriesPoints[];
  view: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SeriesPoints".
 */
export interface SeriesPoints {
  id: string;
  points?: [number, number][];
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Client".
 */
export interface Client {
  name: string;
  version?: string;
}
/**
 * A column of a table.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Column".
 */
export interface Column {
  /**
   * It takes the width left over (none says so: the first does).
   */
  grow?: boolean;
  /**
   * Its name in each row's cells.
   */
  id: string;
  /**
   * What a column's cells are, and so how they are shown and sorted.
   */
  kind?: "text" | "number" | "time" | "bytes" | "share" | "tag" | "trend" | "unknown";
  /**
   * The rule coloring a number, a share, a size or a trend (0.26).
   */
  rule?: string | null;
  title: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Field".
 */
export interface Field {
  /**
   * The choices of a `choice` field.
   */
  choices?: string[];
  /**
   * Shown in it while it is empty.
   */
  hint?: string;
  /**
   * Its name in what the plugin gets.
   */
  id: string;
  kind: FieldKind;
  label: string;
  /**
   * It must be given something before the form goes.
   */
  required?: boolean;
  /**
   * What it holds at first.
   */
  value?: FormValue | null;
}
/**
 * The `data` of the error [`NOT_CONFIRMED`]: the question to show the person.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Confirming".
 */
export interface Confirming {
  confirm: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "DetailField".
 */
export interface DetailField {
  label: string;
  value: string;
}
/**
 * An event of a calendar. Its actions (accept, decline) are the plugin's, on `item`: the event's id.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Event".
 */
export interface Event {
  /**
   * It takes whole days: drawn above the hours, on each day it covers.
   */
  allDay?: boolean;
  /**
   * Its calendar, in one of the theme's colors.
   */
  calendar?: Tag | null;
  /**
   * After `start`; an event that gives an end before its start is drawn as lasting no time.
   */
  end: number;
  id: string;
  people?: Person[];
  start: number;
  /**
   * An answer to an invitation: the person's, or one of the people's.
   */
  status?: ("accepted" | "tentative" | "declined" | "unknown") | "invited";
  /**
   * Plain text, shown as it is.
   */
  text?: string;
  title: string;
  where?: string;
}
/**
 * Someone: of an event, or offered by `people/suggest`.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Person".
 */
export interface Person {
  /**
   * How the plugin reaches them (a mail address, an account id); given back in a form as it is.
   */
  address?: string;
  /**
   * Their answer, at an event.
   */
  answer?: Answer | null;
  name: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "EventsList".
 */
export interface EventsList {
  events: Event[];
}
/**
 * `events/list`: an agenda view's events between two times.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "EventsListParams".
 */
export interface EventsListParams {
  /**
   * One of the view's filters (its calendars); none: everything.
   */
  filter?: string | null;
  /**
   * The first moment asked for, and the moment after the last.
   */
  from: number;
  to: number;
  view: string;
}
/**
 * `file/get`: a message's file, written by the plugin into its own folder.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "FileGetParams".
 */
export interface FileGetParams {
  index: number;
  item: string;
  message: string;
  view: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "FileGot".
 */
export interface FileGot {
  path: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "FileInfo".
 */
export interface FileInfo {
  bytes: number;
  name: string;
}
/**
 * `hello`'s answer: the bridge, UnifyTerm's version, the plugin protocol's.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Greeted".
 */
export interface Greeted {
  bridge: number;
  protocol: number;
  ut: string;
}
/**
 * `hello`: the first request, with the bridge the other side speaks.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Hello".
 */
export interface Hello {
  bridge: number;
  /**
   * Who speaks (for the log).
   */
  client?: Client | null;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "HostInfo".
 */
export interface HostInfo {
  name: string;
  /**
   * Whether the font the window draws text in (`font.family`, or one of `font.fallbacks`) has
   * Nerd Font icons: the window looks for the glyphs, not at the font's name (0.36). Told by
   * the window only; a plugin started by `ut mcp` or `ut plugin check`, and older hosts, are
   * not told: read that as no. Another font in the settings starts the plugins again.
   */
  nerdFont?: boolean | null;
  /**
   * `windows`, `macos` or `linux`.
   */
  os: string;
  /**
   * The settings UnifyTerm tells its plugins (0.39), by name (`markdown.theme`, `font.size`,
   * `language.shown`, `theme.name`, `font.family`): each as the settings file has it, its
   * default when the file does not say, null when it is not set (the window then chooses).
   * Told by the window and `ut mcp`, not to a check; in the window another value starts the
   * plugins again. Which ones: the list
   * `TO_PLUGINS` in `unifyterm-config`.
   */
  settings?: {
    [k: string]: unknown;
  };
  version: string;
}
/**
 * `host/open`, shortly after the person ran one of the plugin's actions: exactly one of an
 * address for the system's browser (a sign-in page) and, since 0.35, a file or folder for the
 * program the system opens it with (UnifyTerm starts it, so it stays when the plugin stops).
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "HostOpen".
 */
export interface HostOpen {
  path?: string | null;
  url?: string | null;
}
/**
 * UnifyTerm's first message: who it is, and what the plugin has to work with.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "InitializeParams".
 */
export interface InitializeParams {
  /**
   * The folder that is the plugin's own: what it keeps, the files it hands over.
   */
  dataDir: string;
  host: HostInfo;
  /**
   * The person's language, as `zh-CN`: `language.shown`, or the system's.
   */
  locale: string;
  protocol: number;
  /**
   * The proxy the settings name (`socks5://…`, `http://…`), if one.
   */
  proxy?: string | null;
  /**
   * `[plugins.NAME.settings]`, as the settings file has it.
   */
  settings?: unknown;
  /**
   * What it is started for: a plugin started for agents' tools need not listen for news.
   */
  startedFor?: "window" | "check" | "tools" | "web";
}
/**
 * A row of a list: a chat, a notification, a ticket.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Item".
 */
export interface Item {
  id: string;
  subtitle?: string;
  tags?: Tag[];
  time: number;
  title: string;
  unread?: boolean;
  /**
   * Whose turn it is, when the plugin knows.
   */
  waiting?: Waiting | null;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ItemsList".
 */
export interface ItemsList {
  items: Item[];
  /**
   * There is more: pass this as `cursor` for it.
   */
  next?: string | null;
  minItems?: 0;
}
/**
 * `items/list`: a page of a view's list.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ItemsListParams".
 */
export interface ItemsListParams {
  /**
   * Where the page before ended (`next` of its answer); none: from the start.
   */
  cursor?: string | null;
  /**
   * One of the view's filters; none: everything.
   */
  filter?: string | null;
  /**
   * Whose rows these are (0.41): the `of` of the action's `open` that brought the person to
   * this view (a search's hits, a job's runs), until another `open` changes it; none when the
   * view was opened as it is.
   */
  of?: string | null;
  /**
   * What the person searches for.
   */
  query?: string | null;
  view: string;
}
/**
 * `plugins/list`'s answer: every plugin of the settings, started or not.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Listed".
 */
export interface Listed {
  plugins: Shown[];
}
/**
 * A plugin as `plugins/list`, `plugin/start` and `plugin/state` give it.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Shown".
 */
export interface Shown {
  /**
   * When it is started again, in milliseconds since 1970 (UTC), when it failed.
   */
  again?: number | null;
  /**
   * What of its manifest was left out, and why, one line each.
   */
  leftOut?: string[];
  /**
   * What it offers, as checked, while it runs.
   */
  manifest?: Manifest | null;
  name: string;
  state: State;
  why?: string | null;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Manifest".
 */
export interface Manifest {
  /**
   * Its color, one of the theme's: the mark and what is chosen in its views.
   */
  accent?: Color | null;
  actions?: Action[];
  /**
   * Its mark in the row of tabs: one or two characters. None (or too long): the title's first.
   */
  icon?: string;
  /**
   * Small letters, digits and `-`: `[plugins.NAME]`, the secrets' part, the tools' prefix.
   */
  name: string;
  protocol: number;
  /**
   * Rules of colors by name (0.26): a table's columns, a chart's y, the line of numbers and a
   * timeline name one.
   */
  rules?: {
    [k: string]: Rule;
  };
  /**
   * What it was started for, said back (0.41): only `web` is read, and a plugin started for the
   * web that does not say it is not used there (it would run as if checked: no rows, and the
   * window's files written).
   */
  startedFor?: StartedFor | null;
  /**
   * As shown: "Feishu".
   */
  title: string;
  tools?: Tool[];
  version: string;
  views?: View[];
}
/**
 * A rule of colors (0.26): a value's color by the step it reaches, or a state's by its word.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Rule".
 */
export interface Rule {
  /**
   * Below the first step; none: the plain ink.
   */
  base?: RowTone | null;
  /**
   * Words of a state and their colors, from the least pressing to the most (a timeline's).
   */
  states?: StateColor[];
  /**
   * From each step's `from` up, its color: kept in the order of `from`.
   */
  steps?: Step[];
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "StateColor".
 */
export interface StateColor {
  color: RowTone;
  state: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Step".
 */
export interface Step {
  color: RowTone;
  from: number;
}
/**
 * A tool for agents, given through `ut mcp` as `<plugin>_<name>`.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Tool".
 */
export interface Tool {
  /**
   * It writes a draft, which the person sends (or not).
   */
  draft?: boolean;
  inputSchema?: unknown;
  name: string;
  /**
   * It only reads.
   */
  readOnly?: boolean;
  /**
   * It sends something: given to agents only where the person allows it (`agents = "send"`).
   */
  sends?: boolean;
  title: string;
  /**
   * How long a call of it may take, in seconds, from 1 to [`TOOL_WAIT_MOST`]; not said:
   * [`crate::client::CALL_WAIT`] (0.30).
   */
  waitSeconds?: number | null;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "View".
 */
export interface View {
  /**
   * What agents may do with it (0.22): read it through the made `<plugin>_read`, or nothing.
   */
  agents?: "none" | "read" | "unknown";
  /**
   * A chart: what it draws and how its axes read.
   */
  chart?: Chart | null;
  /**
   * A table's columns, in order: what each row's cells are read as.
   */
  columns?: Column[];
  /**
   * What it is made of (0.21): drawn as one of the layouts [`Manifest::check`] knows, else as its
   * kind. None: as its kind, as before.
   */
  components?: Component[];
  /**
   * A table: the row chosen is shown beside it (`row/get`).
   */
  details?: boolean;
  /**
   * A table with details (0.40): the share of the room beside the table they take,
   * [`DETAILS_SHARE_LEAST`] to [`DETAILS_SHARE_MOST`] (0.5: half), for details that are the
   * thing itself (a picture, a page); none: 300 px at most, at most half, as before. The person
   * moves the line between them (`<` `>`, or by dragging it), and that is kept for the view.
   */
  detailsShare?: number | null;
  /**
   * The filters, in order ("All", "Unread", "@me"); the first is shown first. None: no row of filters.
   */
  filters?: string[];
  id: string;
  /**
   * Each row begins with a circle holding its title's first character (people, chats).
   */
  initials?: boolean;
  /**
   * The keys that open it, as the plugin would have them (`ctrl-alt-f`): only Ctrl-Alt with a
   * letter or digit, or F1 to F12, at most [`VIEW_KEYS_MOST`]; the settings may change them
   * (`[plugins.NAME.view_keys]`), and one another command has is not given.
   */
  keys?: string[];
  /**
   * How it is drawn. May be left out where `components` is given (0.21); an older UnifyTerm
   * needs it, so a plugin for them writes it all the same.
   */
  kind?: "inbox" | "agenda" | "table" | "log" | "chart" | "timeline" | "sources" | "unknown";
  /**
   * How it is reached: directly (the plugins' panel, its keys, the list of views), or only from
   * a row by an action's `open`, for a view of one item (a container's log, its CPU).
   */
  opened?: ("directly" | "unknown") | "from-item";
  /**
   * Where it may be shown: in place of the terminal only, or also in the narrow column at its
   * right while the terminal is used.
   */
  place?: "main" | "side";
  /**
   * A table: read again each so many seconds while it shows ([`REFRESH_LEAST`] to
   * [`REFRESH_MOST`]); none: when the plugin says it changed.
   */
  refresh?: number | null;
  title: string;
}
/**
 * `host/log`: a line for UnifyTerm's log.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Log".
 */
export interface Log {
  text: string;
}
/**
 * `log/close`: the stream is no longer shown.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "LogCloseParams".
 */
export interface LogCloseParams {
  stream: string;
}
/**
 * `log/ended`: the stream has ended (the container stopped), and why.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "LogEnded".
 */
export interface LogEnded {
  stream: string;
  why?: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "LogLine".
 */
export interface LogLine {
  level?: Level | null;
  /**
   * Which of the stream's sources it came from.
   */
  source?: string | null;
  /**
   * Plain text; its ANSI colors are drawn in the theme's, every other control sequence left out.
   */
  text: string;
  time?: number;
}
/**
 * `log/lines`: lines of an open stream, oldest first.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "LogLines".
 */
export interface LogLines {
  lines: LogLine[];
  stream: string;
}
/**
 * `log/open`: a log view's stream begins (again).
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "LogOpenParams".
 */
export interface LogOpenParams {
  filter?: string | null;
  /**
   * What it is the log of (a table's row, through an action's `open`); none: the plugin's own choice.
   */
  item?: string | null;
  /**
   * The time of the last line already shown: the lines after it, none twice.
   */
  since?: number | null;
  view: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "LogOpened".
 */
export interface LogOpened {
  /**
   * Its sources, when there are several: each line names one.
   */
  sources?: string[];
  /**
   * What its `log/lines` and `log/ended` name.
   */
  stream: string;
  title?: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Message".
 */
export interface Message {
  author: string;
  /**
   * An `http` or `https` address that completes relative links and images in `text`: an
   * article's own address.
   */
  base?: string | null;
  files?: FileInfo[];
  /**
   * How `text` is read: `text` (when not given), `markdown` or `html`. A word this version does
   * not know is read as `text`.
   */
  format?: string | null;
  id: string;
  /**
   * The person's own message.
   */
  mine?: boolean;
  /**
   * What it quotes, folded under it.
   */
  quoted?: string | null;
  /**
   * Its words, read as `format` says: nothing in them is run, and images are fetched only as
   * the settings' `[images]` say.
   */
  text: string;
  time: number;
}
/**
 * `plugin/start` and `plugin/stop`: the plugin named.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Named".
 */
export interface Named {
  plugin: string;
}
/**
 * `notify`: something new, said at the window's foot (and to `on_new`).
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Notify".
 */
export interface Notify {
  body?: string;
  item?: string | null;
  title: string;
  view: string;
}
/**
 * `people/suggest`: the people whose name or address has `query` in it, as a `people` field is typed.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "PeopleSuggestParams".
 */
export interface PeopleSuggestParams {
  query: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "PeopleSuggested".
 */
export interface PeopleSuggested {
  people: Person[];
}
/**
 * `plugin/notice`: what a plugin said, as it said it (`method` and `params` are the protocol's),
 * or `host/open` that came after its action was answered.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "PluginNotice".
 */
export interface PluginNotice {
  method: string;
  params: unknown;
  plugin: string;
}
/**
 * An entry an agent proposed: its fields (no secret), and the agent, as it named itself.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Proposal".
 */
export interface Proposal {
  by?: string;
  fields?: {
    [k: string]: SourceValue;
  };
  id: string;
}
/**
 * A row of a table: its cells by column id, read as the column's kind says.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Row".
 */
export interface Row {
  cells?: {
    [k: string]: unknown;
  };
  id: string;
  /**
   * The row it is under, in a table drawn as a tree (0.25): its id.
   */
  parent?: string | null;
  tone?: RowTone | null;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "RowDetails".
 */
export interface RowDetails {
  fields?: DetailField[];
  /**
   * A file on this machine that UnifyTerm shows itself in place of `text` when it can (0.38): a
   * picture (PNG, JPEG, GIF, WebP, BMP), a PDF's first page, or (0.40) a video's first frame (by its
   * name, as `ut view` tells a video; ffmpeg reads it); a full path, read up to 64 MB.
   * `text` is shown when the file cannot be shown, and by an older UnifyTerm, which does not
   * read this.
   */
  file?: string | null;
  /**
   * How `text` is read (0.38): `text` (none: the same), `markdown`, `html`, `diff` or `json`,
   * as a message's `format`, drawn as messages are; a word this version does not know is text.
   */
  format?: string | null;
  /**
   * Plain text, shown as it is in a fixed-width font (`kubectl describe`); or (0.38) read as
   * `format` says.
   */
  text?: string;
  title?: string;
}
/**
 * `row/get`: one row of a table, shown beside it.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "RowGetParams".
 */
export interface RowGetParams {
  id: string;
  view: string;
}
/**
 * `rows/list`'s answer: a page of a table.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "RowsList".
 */
export interface RowsList {
  /**
   * How many rows each of the view's filters keeps, by the filter's name (0.32), given with a
   * first page. The plugin counts, as it filters. An entry that is not a whole number of 0 or
   * more is let go alone: the rows are read all the same.
   */
  counts?: {
    [k: string]: number;
  };
  /**
   * There is more: pass this as `cursor` for it.
   */
  next?: string | null;
  rows: Row[];
}
/**
 * `secret/get`'s answer: the secret, none when none is kept.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SecretGot".
 */
export interface SecretGot {
  value?: string | null;
}
/**
 * `secret/get`, `secret/delete`: one of the plugin's own secrets, by its name.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SecretName".
 */
export interface SecretName {
  name: string;
}
/**
 * `secret/set`: keeps `value` as the plugin's secret `name` (sealed, apart from other plugins').
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SecretSet".
 */
export interface SecretSet {
  name: string;
  value: string;
}
/**
 * A stretch of time in one state; no end: it goes on now.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Segment".
 */
export interface Segment {
  end?: number | null;
  start: number;
  state?: string;
}
/**
 * A series: its points as `[x, y]`, in the order of x.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Series".
 */
export interface Series {
  color?: Color | null;
  id: string;
  points?: [number, number][];
  title?: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SeriesList".
 */
export interface SeriesList {
  /**
   * The names of the x places, when the chart's x is a category.
   */
  categories?: string[];
  /**
   * Lines drawn at an x, with a word: a deploy, a restart.
   */
  marks?: ChartMark[];
  series?: Series[];
}
/**
 * `series/list`: a chart's series, between `from` and `to` when its x is time and it has ranges.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SeriesListParams".
 */
export interface SeriesListParams {
  filter?: string | null;
  from?: number | null;
  /**
   * What it is the chart of (a table's row, through an action's `open`); none: the plugin's own choice.
   */
  item?: string | null;
  to?: number | null;
  view: string;
}
/**
 * One of the person's own entries: its fields by id, where it comes from, how it is.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Source".
 */
export interface Source {
  /**
   * How many it holds (articles, events).
   */
  count?: number | null;
  fields?: {
    [k: string]: SourceValue;
  };
  /**
   * Where a source comes from: the settings (read only here), or added here.
   */
  from?: ("settings" | "here") | "unknown";
  id: string;
  /**
   * When it was last read, milliseconds since 1970.
   */
  read?: number | null;
  state?: Status | null;
}
/**
 * `status`: the line at the view's top ("synced 10:42", "signed out").
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Status".
 */
export interface Status {
  text: string;
  tone?: "fine" | "waiting" | "wrong";
}
/**
 * `sources/add`: an entry the person gave, its secret fields already kept by UnifyTerm.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceAddParams".
 */
export interface SourceAddParams {
  fields: {
    [k: string]: SourceValue;
  };
  /**
   * The proposal it takes, if it does: the plugin drops it once the entry is added.
   */
  proposal?: string | null;
  view: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceAdded".
 */
export interface SourceAdded {
  id: string;
  note?: string | null;
}
/**
 * `sources/decline` (0.22): the person did not take the proposal `id`.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceDeclineParams".
 */
export interface SourceDeclineParams {
  id: string;
  view: string;
}
/**
 * What `sources/update` and `sources/remove` answer: a line to show, if any.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceDone".
 */
export interface SourceDone {
  note?: string | null;
}
/**
 * `sources/propose` (0.22): an entry an agent proposes; the person takes it or not.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceProposeParams".
 */
export interface SourceProposeParams {
  by: string;
  fields: {
    [k: string]: SourceValue;
  };
  view: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceProposed".
 */
export interface SourceProposed {
  id: string;
}
/**
 * `sources/remove`.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceRemoveParams".
 */
export interface SourceRemoveParams {
  id: string;
  view: string;
}
/**
 * `sources/update`: the fields that may be changed, as the person left them.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourceUpdateParams".
 */
export interface SourceUpdateParams {
  fields: {
    [k: string]: SourceValue;
  };
  id: string;
  view: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourcesList".
 */
export interface SourcesList {
  /**
   * Entries agents proposed, waiting for the person (0.22).
   */
  proposals?: Proposal[];
  sources?: Source[];
}
/**
 * `sources/list` (0.21): the entries of a sources view.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SourcesListParams".
 */
export interface SourcesListParams {
  view: string;
}
/**
 * A row of a timeline: its segments of states, and the row it is under.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SpanRow".
 */
export interface SpanRow {
  id: string;
  label?: string;
  parent?: string | null;
  /**
   * None for a row under which others are: UnifyTerm draws theirs, the most pressing at each moment.
   */
  segments?: Segment[];
}
/**
 * `spans/list`'s answer.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SpansList".
 */
export interface SpansList {
  rows?: SpanRow[];
}
/**
 * `spans/list` (0.26): a timeline's rows.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "SpansListParams".
 */
export interface SpansListParams {
  filter?: string | null;
  /**
   * What it is the timeline of (a table's row, through an action's `open`); none: the plugin's own choice.
   */
  item?: string | null;
  view: string;
}
/**
 * One number of the line: its label, and its value read as a table's cell of `kind` is.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Stat".
 */
export interface Stat {
  /**
   * What a column's cells are, and so how they are shown and sorted.
   */
  kind?: "text" | "number" | "time" | "bytes" | "share" | "tag" | "trend" | "unknown";
  label: string;
  /**
   * The manifest's rule coloring the value, over `tone` (0.26).
   */
  rule?: string | null;
  /**
   * The value in one of the theme's colors.
   */
  tone?: Color | null;
  /**
   * The values read before drawn after it as a small line, kept by UnifyTerm (0.26).
   */
  trend?: boolean;
  value?: unknown;
}
/**
 * `stats/get` (0.25): the line of numbers over a view, of the whole view or of one row.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "StatsGetParams".
 */
export interface StatsGetParams {
  filter?: string | null;
  /**
   * The row at the cursor, when the numbers follow it.
   */
  item?: string | null;
  /**
   * Whose rows the view shows (0.41), as `rows/list` is given it.
   */
  of?: string | null;
  view: string;
}
/**
 * `stats/get`'s answer.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "StatsList".
 */
export interface StatsList {
  stats?: Stat[];
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "Thread".
 */
export interface Thread {
  /**
   * An answer the plugin (or an agent through it) has written and not sent.
   */
  draft?: string | null;
  id: string;
  messages: Message[];
  people?: string[];
  title: string;
}
/**
 * `thread/get`: one item's messages.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ThreadGetParams".
 */
export interface ThreadGetParams {
  id: string;
  view: string;
}
/**
 * `tool/call`: one of the plugin's tools, called by an agent through `ut mcp`.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ToolCallParams".
 */
export interface ToolCallParams {
  /**
   * As the agent gave them, for the tool's `inputSchema`.
   */
  arguments?: unknown;
  /**
   * As the manifest names it (without the `<plugin>_` agents see).
   */
  name: string;
}
/**
 * `tool/call`'s answer, as an MCP tool's: its text, and whether it failed.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ToolDone".
 */
export interface ToolDone {
  content?: ToolText[];
  isError?: boolean;
  /**
   * With `is_error`, from a tool that sends: it may have sent all the same (it asked, and no
   * answer came that says what happened); counted as sent (0.30).
   */
  maybeSent?: boolean;
}
/**
 * A piece of a tool's answer. Only text is passed on to agents.
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ToolText".
 */
export interface ToolText {
  text?: string;
  type: string;
}
/**
 * `view/changed`: what UnifyTerm shows of a view is old; read it again (only `items`, when given).
 *
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "ViewChanged".
 */
export interface ViewChanged {
  items?: string[] | null;
  view: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "XAxis".
 */
export interface XAxis1 {
  /**
   * What a chart's x is.
   */
  kind?: ("number" | "unknown") | "time" | "category";
  title?: string;
}
/**
 * This interface was referenced by `UnifyTermPluginProtocolAndUtPluginServe`'s JSON-Schema
 * via the `definition` "YAxis".
 */
export interface YAxis1 {
  /**
   * What a chart's y is, and so how its values are written.
   */
  kind?: ("number" | "unknown") | "bytes" | "share" | "duration";
  max?: number | null;
  min?: number | null;
  /**
   * The rule drawn as lines and bands across the chart (0.26).
   */
  rule?: string | null;
  title?: string;
}
