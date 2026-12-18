// A plugin's text drawn by its `format` (UnifyTerm's docs/plan-plugins.md,
// parts 18 and 19): plain text as it is; Markdown (made into HTML by
// keepane) and HTML through the same filter, which keeps only the tags and
// attributes part 18.2 lists and runs nothing; a diff coloured by line; JSON
// laid out and coloured as jq does.
import { Fragment, type ReactNode, createElement } from "react";
import { t } from "../i18n";

/** Blocks and nesting drawn at most (part 18.2). */
const MOST_NODES = 4000;
const MOST_DEPTH = 256;
const MOST_TEXT = 1 << 20;

/** Tags kept as they are. */
const KEEP = new Set([
  "p", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "blockquote", "pre", "code",
  "table", "thead", "tbody", "tfoot", "tr", "th", "td", "hr", "br", "strong", "b", "em", "i", "del", "s", "strike",
]);
/** Tags read as inline code. */
const AS_CODE = new Set(["kbd", "samp", "tt"]);
/** Tags dropped with all inside them. */
const DROP = new Set([
  "script", "style", "iframe", "frame", "frameset", "object", "embed", "applet", "form", "input", "button",
  "select", "option", "textarea", "noscript", "svg", "math", "video", "audio", "canvas", "link", "meta",
  "template", "title", "head", "base", "map", "dialog",
]);

/** A link the page may open: http, https or mailto, a relative one made whole by `base`. */
function safeHref(href: string | null, base?: string): string | null {
  if (!href) return null;
  try {
    const u = new URL(href, base && /^https?:\/\//i.test(base) ? base : undefined);
    return ["http:", "https:", "mailto:"].includes(u.protocol) ? u.href : null;
  } catch {
    return null;
  }
}

const domainOf = (href: string) => {
  try {
    return new URL(href).hostname;
  } catch {
    return "";
  }
};

type Walk = { n: number; base?: string };

function children(el: Node, w: Walk, depth: number): ReactNode[] {
  const out: ReactNode[] = [];
  el.childNodes.forEach((c, i) => {
    if (w.n >= MOST_NODES) return;
    const r = node(c, w, depth + 1, i);
    if (r !== null) out.push(r);
  });
  return out;
}

function node(n: Node, w: Walk, depth: number, k: number): ReactNode {
  if (n.nodeType === Node.TEXT_NODE) return n.textContent;
  if (n.nodeType !== Node.ELEMENT_NODE) return null;
  w.n++;
  const el = n as Element;
  const tag = el.tagName.toLowerCase();
  if (depth > MOST_DEPTH) return el.textContent;
  if (tag === "input" && el.getAttribute("type") === "checkbox") return el.hasAttribute("checked") ? "☒ " : "☐ ";
  if (DROP.has(tag)) return null;
  const inner = children(el, w, depth);
  if (tag === "a") {
    const href = safeHref(el.getAttribute("href"), w.base);
    if (!href) return <Fragment key={k}>{inner}</Fragment>;
    const domain = href.startsWith("mailto:") ? "" : domainOf(href);
    return (
      <Fragment key={k}>
        <a href={href} target="_blank" rel="noopener noreferrer" className="text-accent underline">
          {inner}
        </a>
        {domain ? <span className="text-muted"> ({domain})</span> : null}
      </Fragment>
    );
  }
  if (tag === "img") {
    // Not fetched here: said, and opened on a tap.
    const src = safeHref(el.getAttribute("src"), w.base);
    const alt = el.getAttribute("alt") || t("image", "图片");
    const tiny = el.getAttribute("width") === "1" && el.getAttribute("height") === "1";
    if (tiny) return <span key={k} className="text-danger">{t("[tracking image]", "[追踪图片]")}</span>;
    const said = `${t("image", "图片")}: ${alt}${src && !src.startsWith("mailto:") ? " · " + domainOf(src) : ""}`;
    return src && !src.startsWith("mailto:") ? (
      <a key={k} href={src} target="_blank" rel="noopener noreferrer" className="text-muted underline">
        [{said}]
      </a>
    ) : (
      <span key={k} className="text-muted">[{said}]</span>
    );
  }
  if (AS_CODE.has(tag)) return createElement("code", { key: k }, ...inner);
  if (tag === "ol") {
    const start = Number(el.getAttribute("start"));
    return createElement("ol", { key: k, start: Number.isFinite(start) && start > 0 ? start : undefined }, ...inner);
  }
  if (tag === "pre" || tag === "code") {
    const lang = /(?:language|lang)-([\w+-]+)/.exec(el.getAttribute("class") || "")?.[1];
    if (tag === "pre") {
      const code = el.querySelector("code");
      const l = lang || /(?:language|lang)-([\w+-]+)/.exec(code?.getAttribute("class") || "")?.[1];
      if (l === "diff" || l === "patch") return <Diff key={k} text={el.textContent || ""} />;
    }
    return createElement(tag, { key: k, "data-lang": lang }, ...inner);
  }
  if (tag === "br" || tag === "hr") return createElement(tag, { key: k });
  if (KEEP.has(tag)) return createElement(tag, { key: k }, ...inner);
  // A container or a tag not listed: what is inside it only.
  return <Fragment key={k}>{inner}</Fragment>;
}

/** HTML kept to what part 18.2 allows, as React's elements. */
export function SafeHtml({ html, base }: { html: string; base?: string }) {
  const cut = html.length > MOST_TEXT;
  const doc = new DOMParser().parseFromString(cut ? html.slice(0, MOST_TEXT) : html, "text/html");
  const w: Walk = { n: 0, base };
  const out = children(doc.body, w, 0);
  return (
    <div className="plugin-rich">
      {out}
      {cut || w.n >= MOST_NODES ? (
        <p className="text-muted">{t("(The rest is not shown: the message is too long.)", "（后面的没有显示：消息太长。）")}</p>
      ) : null}
    </div>
  );
}

/** A unified diff, coloured by line; line numbers from each `@@`. */
export function Diff({ text }: { text: string }) {
  const lines = text.split("\n");
  let [oldN, newN, left] = [0, 0, 0];
  return (
    <pre className="plugin-diff overflow-x-auto font-term text-xs leading-5">
      {lines.map((l, i) => {
        let cls = "";
        let num = "";
        const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,(\d+))? @@/.exec(l);
        if (hunk) {
          [oldN, newN] = [Number(hunk[1]), Number(hunk[2])];
          left = Infinity;
          cls = "text-accent";
        } else if (left > 0 && l.startsWith("+")) {
          cls = "text-success";
          num = `    ${newN++}`;
        } else if (left > 0 && l.startsWith("-")) {
          cls = "text-danger";
          num = `${oldN++}    `;
        } else if (left > 0 && (l.startsWith(" ") || l === "")) {
          num = `${oldN++} ${newN++}`;
        } else if (/^(diff |index |--- |\+\+\+ |new file|deleted file|similarity |rename )/.test(l)) {
          cls = "font-bold";
          left = 0;
        }
        return (
          <div key={i} className={cls}>
            <span className="inline-block w-[7ch] text-muted select-none">{num}</span>
            {l}
          </div>
        );
      })}
    </pre>
  );
}

/** JSON laid out with its keys in their order, coloured as jq does; as it
 *  is when it cannot be read or grows past 1 MB laid out. */
export function Json({ text }: { text: string }) {
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch {
    return <pre className="font-term text-xs whitespace-pre-wrap">{text}</pre>;
  }
  const laid = JSON.stringify(v, null, 2);
  if (laid.length > MOST_TEXT) return <pre className="font-term text-xs whitespace-pre-wrap">{text}</pre>;
  const parts = laid.split(/("(?:[^"\\]|\\.)*"(?:\s*:)?|\btrue\b|\bfalse\b|\bnull\b|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)/g);
  return (
    <pre className="overflow-x-auto font-term text-xs">
      {parts.map((p, i) => {
        if (i % 2 === 0) return p;
        const cls = p.endsWith(":") ? "text-accent" : p.startsWith('"') ? "text-success" : /^(true|false|null)$/.test(p) ? "text-[var(--plugin-magenta)]" : "text-warning";
        return (
          <span key={i} className={cls}>
            {p}
          </span>
        );
      })}
    </pre>
  );
}

/** Text by its format: `text` (or one not known) plain, `markdown` by its
 *  `html`, `html`, `diff`, `json`. `mono`: plain text in the terminal's font
 *  (a row's details, as `kubectl describe` prints them). */
export function Rich({ text, format, html, base, mono }: { text?: string; format?: string | null; html?: string; base?: string | null; mono?: boolean }) {
  const s = text ?? "";
  const b = base ?? undefined;
  if (format === "markdown" && html != null) return <SafeHtml html={html} base={b} />;
  if (format === "html") return <SafeHtml html={s} base={b} />;
  if (format === "diff") return <Diff text={s} />;
  if (format === "json") return <Json text={s} />;
  return mono ? (
    <pre className="font-term text-xs whitespace-pre-wrap [overflow-wrap:anywhere]">{s}</pre>
  ) : (
    <div className="whitespace-pre-wrap [overflow-wrap:anywhere]">{s}</div>
  );
}
