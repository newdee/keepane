/** How the page is drawn apart from its colours: its fonts, corners,
 *  spacing, depth, icons and motion (styles.css, `html[data-style]`). The
 *  colours stay the mode's (`usePageMode`), so any style goes with any
 *  colours; a pane's screen is the terminal's whatever the style. A module
 *  of its own so that the tests take the same list. */
export const STYLES = ["default", "clean", "compact", "lively", "glass", "tactile", "sketch", "tui", "soft"] as const;
export type PageStyle = (typeof STYLES)[number];
