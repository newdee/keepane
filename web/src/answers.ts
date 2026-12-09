import { plain } from "./copy";

/** One way to answer what an agent asks: the key it takes, what it says;
 *  `enter`: the question reads a line, so Enter goes after the key. */
export type Answer = { key: string; label: string; enter?: boolean };

// A numbered choice the way agents draw them: `❯ 1. Yes`, `  2) No`; the
// pointer (group 1) marks the one picked.
const CHOICE = /^\s*(?:[│|]\s*)?([❯›>▶➜→●◉]\s*)?(\d)[.)]\s+(.+?)\s*(?:[│|]\s*)?$/;
// A yes-or-no question: `[y/n]`, `(y/N)`.
const YES_NO = /[[(]\s*y\s*\/\s*n\s*[\])]/i;
/** How far up from the bottom a menu is looked for, in lines. */
const LOOK = 30;

/** The answers the bottom of a pane's screen offers while its agent waits
 *  on the person: the last menu of numbered choices (1, 2, … in order, two
 *  at least, one of them pointed at: a list in the agent's text is not a
 *  menu), else y and n for a `[y/n]` question on the last line written
 *  (one asked before and answered is not); none when neither is there (the
 *  person answers in the pane itself). `lines` may carry the terminal's
 *  colours. */
export function answersOf(lines: string[], yes: string, no: string): Answer[] {
  const tail = lines.slice(-LOOK).map((l) => plain(l));
  const label = (s: string) => s.replace(/\s{2,}.*$/, "");
  let run: Answer[] = [];
  let pointed = false;
  let best: Answer[] = [];
  for (const line of tail) {
    const m = CHOICE.exec(line);
    if (m && Number(m[2]) === run.length + 1) {
      run.push({ key: m[2], label: label(m[3]) });
      pointed ||= !!m[1];
      if (run.length >= 2 && pointed) best = run;
      continue;
    }
    if (m && m[2] === "1") {
      run = [{ key: "1", label: label(m[3]) }];
      pointed = !!m[1];
      continue;
    }
    // A choice may wrap onto the next line: that keeps the run going.
    if (!m && run.length && /^\s{3,}\S/.test(line)) continue;
    run = [];
    pointed = false;
  }
  if (best.length) return best;
  const last = [...tail].reverse().find((l) => l.trim() !== "") ?? "";
  return YES_NO.test(last) ? [{ key: "y", label: yes, enter: true }, { key: "n", label: no, enter: true }] : [];
}
