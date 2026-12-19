# vt100 0.16.2 with a keepane patch

Copied verbatim from crates.io (`vt100 = "0.16.2"`, MIT licence, see LICENSE)
and wired in through `[patch.crates-io]` in the workspace `Cargo.toml`.

One change, in `src/row.rs`:

- `Row::resize` clears a wide character whose first half ends up in the new
  last column after a shrink (mirrors what `Row::truncate` already does).
- `Row::clear_wide` bounds-checks the neighbouring cell.

Without it, shrinking a pane (any split or window resize) through a CJK
character and then erasing near the right edge panics with
`index out of bounds: the len is N but the index is N` (`row.rs:89`).
Regression test: `server::pane::tests::shrink_through_wide_char_then_erase_does_not_panic`.

Two more fixes of the same kind (upstream counted on a screen being big
enough), each marked `(keepane)`:

- `Grid::new` / `Grid::set_size` take a size of 0 as 1 (`Size::at_least_one`):
  every `rows - 1` and `cols - 1` counts on it, and a size can come from
  another machine. `Screen::text` leaves out a wide character on a screen
  one column wide (it fits in no row), and
  `Grid::col_wrap` marks no row as wrapped when the row it wrapped scrolled
  off a screen one row high. Before, each underflowed and panicked.
  Regression tests: `server::pane::tests::a_narrow_or_low_screen_takes_wide_characters_without_panicking`,
  `server::pane::tests::a_screen_is_one_by_one_at_least`.

- `Screen::lf`: a line feed sent ends the line of the row it leaves (its
  wrapped flag cleared), as the Windows console that ConPTY renders from and
  Windows Terminal do; upstream (and tmux) keep the flag. A row wrapped by
  text later overwritten with spaces (PSReadLine clearing its grey
  prediction) was otherwise joined to the command's output in
  `capture-pane -J` and the web page's copies. Regression test:
  `server::pane::tests::a_line_feed_sent_ends_a_wrapped_row`.

keepane also adds, beside those fixes (each marked `(keepane)` in the source):

- `Grid::scrollback_rows` / `Screen::scrollback_rows`: the scrollback's
  length without moving through it.
- `Grid::set_size` scrolls rows a shrink can no longer show into the
  scrollback instead of dropping them.
- `Grid::scrolled` / `Screen::scrolled_total`: how many rows have ever left
  the top of the screen, so `scrolled_total() + row` names a line for good.
  The command marks of `pane-timestamps` and `list-marks` hang on it.
- `Screen::rows_wrapped`: `rows` with each row's wrapped flag, in one walk;
  `rows` plus `row_wrapped` per row starts from the top of the scrollback
  every time, which the history log (a screenful at a time) cannot afford.
- `Grid::scroll_up` keeps a row that leaves the top of the screen in the
  scrollback (and counts it in `scrolled`) when the scroll region starts at
  the top row but ends above the bottom, as xterm does. Upstream keeps rows
  only when no region is set, so an inline interface that pushes its output
  up past a fixed box at the bottom (Codex CLI) left no history at all.
  Regression test: `server::pane::tests::a_region_from_the_top_row_keeps_what_scrolls_off`.
- `Screen::snapshot` / `Screen::restore` (`src/snapshot.rs`, with a
  `write_snap` / `read_snap` pair in each of `attrs`, `cell`, `row`,
  `grid`, `screen`): the whole state as versioned bytes and back (both
  grids, the scrollback, the cursor saved, the scroll region, the modes),
  so a copy of a pane on another machine restores exactly what the
  original has and, fed the same bytes after, stays the same. Test:
  `server::journal::tests::a_copy_restored_from_a_screen_snapshot_stays_the_same`.

- `Row::pack`: a row that goes into the scrollback lets go of the cells
  at its end never written to (`cell::BLANK`); `Row` keeps its width
  apart (`width`) and reads the cells past those kept as blank. A row
  changed gets them back first (`unpack`). A short line in a wide pane
  held every column before: 20 000 lines of history 200 columns wide took
  133 MB, now 13.5 MB. Snapshots read the same either way.
  `Screen::scrollback_cells` counts the cells kept. Test:
  `server::pane::tests::a_row_reads_from_the_scrollback_as_it_did_on_screen`.

Drop this directory and the `[patch]` entry once upstream has all of it,
which, for the last seven, it will not: they are keepane's own.
