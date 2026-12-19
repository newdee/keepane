use crate::term::BufWrite as _;

/// A row of cells, `width` wide. (keepane) A row of the scrollback may keep
/// fewer cells than that (`pack`): the cells past those it keeps were never
/// written to, and read as `cell::BLANK`. A row that is changed gets them
/// back first (`unpack`).
#[derive(Clone, Debug)]
pub struct Row {
    cells: Vec<crate::Cell>,
    width: u16,
    wrapped: bool,
}

impl Row {
    pub fn new(cols: u16) -> Self {
        Self {
            cells: vec![crate::Cell::new(); usize::from(cols)],
            width: cols,
            wrapped: false,
        }
    }

    fn cols(&self) -> u16 {
        self.width
    }

    /// (keepane) Cell `i`, a blank one past the cells kept.
    fn at(&self, i: usize) -> &crate::Cell {
        self.cells.get(i).unwrap_or(&crate::cell::BLANK)
    }

    /// (keepane) The cells never written to at the end let go: a row going
    /// into the scrollback, where it is only read. A wide character is never
    /// cut (its second half is no blank cell).
    pub(crate) fn pack(&mut self) {
        let keep = self.cells.iter().rposition(|c| *c != crate::cell::BLANK).map_or(0, |i| i + 1);
        self.cells.truncate(keep);
        self.cells.shrink_to_fit();
    }

    /// (keepane) How many cells the row keeps.
    pub(crate) fn kept(&self) -> usize {
        self.cells.len()
    }

    /// (keepane) Every cell kept again, before the row is changed.
    fn unpack(&mut self) {
        if self.cells.len() < usize::from(self.width) {
            self.cells.resize(usize::from(self.width), crate::Cell::new());
        }
    }

    pub fn clear(&mut self, attrs: crate::attrs::Attrs) {
        self.unpack();
        for cell in &mut self.cells {
            cell.clear(attrs);
        }
        self.wrapped = false;
    }

    fn cells(&self) -> impl Iterator<Item = &crate::Cell> {
        (0..usize::from(self.width)).map(|i| self.at(i))
    }

    pub fn get(&self, col: u16) -> Option<&crate::Cell> {
        (col < self.width).then(|| self.at(usize::from(col)))
    }

    pub fn get_mut(&mut self, col: u16) -> Option<&mut crate::Cell> {
        self.unpack();
        self.cells.get_mut(usize::from(col))
    }

    pub fn insert(&mut self, i: u16, cell: crate::Cell) {
        self.unpack();
        self.cells.insert(usize::from(i), cell);
        self.width = self.cells.len().try_into().unwrap();
        self.wrapped = false;
    }

    pub fn remove(&mut self, i: u16) {
        self.unpack();
        self.clear_wide(i);
        self.cells.remove(usize::from(i));
        self.width = self.cells.len().try_into().unwrap();
        self.wrapped = false;
    }

    pub fn erase(&mut self, i: u16, attrs: crate::attrs::Attrs) {
        self.unpack();
        let wide = self.cells[usize::from(i)].is_wide();
        self.clear_wide(i);
        self.cells[usize::from(i)].clear(attrs);
        if i == self.cols() - if wide { 2 } else { 1 } {
            self.wrapped = false;
        }
    }

    pub fn truncate(&mut self, len: u16) {
        self.unpack();
        self.cells.truncate(usize::from(len));
        self.width = self.cells.len().try_into().unwrap();
        self.wrapped = false;
        let last_cell = &mut self.cells[usize::from(len) - 1];
        if last_cell.is_wide() {
            last_cell.clear(*last_cell.attrs());
        }
    }

    pub fn resize(&mut self, len: u16, cell: crate::Cell) {
        self.unpack();
        self.cells.resize(usize::from(len), cell);
        self.width = len;
        self.wrapped = false;
        // keepane patch: shrinking may cut a wide character in half, leaving
        // its first cell in the last column with no continuation cell after
        // it. Clear it like `truncate` does, or `clear_wide` will index past
        // the row later.
        if let Some(last) = self.cells.last_mut() {
            if last.is_wide() {
                last.clear(*last.attrs());
            }
        }
    }

    pub fn wrap(&mut self, wrap: bool) {
        self.wrapped = wrap;
    }

    pub fn wrapped(&self) -> bool {
        self.wrapped
    }

    pub fn clear_wide(&mut self, col: u16) {
        self.unpack();
        let cell = &self.cells[usize::from(col)];
        // keepane patch: bounds-check the neighbour instead of indexing blindly.
        let other = if cell.is_wide() {
            self.cells.get_mut(usize::from(col) + 1)
        } else if cell.is_wide_continuation() {
            usize::from(col).checked_sub(1).and_then(|i| self.cells.get_mut(i))
        } else {
            return;
        };
        if let Some(other) = other {
            other.clear(*other.attrs());
        }
    }

    pub fn write_contents(
        &self,
        contents: &mut String,
        start: u16,
        width: u16,
        wrapping: bool,
    ) {
        let mut prev_was_wide = false;

        let mut prev_col = start;
        for (col, cell) in self
            .cells()
            .enumerate()
            .skip(usize::from(start))
            .take(usize::from(width))
        {
            if prev_was_wide {
                prev_was_wide = false;
                continue;
            }
            prev_was_wide = cell.is_wide();

            // we limit the number of cols to a u16 (see Size)
            let col: u16 = col.try_into().unwrap();
            // keepane: a cell of a picture (kitty's placeholder) is no text;
            // as plain text it reads as a blank.
            if cell.has_contents() && !cell.is_image() {
                for _ in 0..(col - prev_col) {
                    contents.push(' ');
                }
                prev_col += col - prev_col;

                contents.push_str(cell.contents());
                prev_col += if cell.is_wide() { 2 } else { 1 };
            }
        }
        if prev_col == start && wrapping {
            contents.push('\n');
        }
    }

    pub fn write_contents_formatted(
        &self,
        contents: &mut Vec<u8>,
        start: u16,
        width: u16,
        row: u16,
        wrapping: bool,
        prev_pos: Option<crate::grid::Pos>,
        prev_attrs: Option<crate::attrs::Attrs>,
    ) -> (crate::grid::Pos, crate::attrs::Attrs) {
        let mut prev_was_wide = false;
        let default_cell = crate::Cell::new();

        let mut prev_pos = prev_pos.unwrap_or_else(|| {
            if wrapping {
                crate::grid::Pos {
                    row: row - 1,
                    col: self.cols(),
                }
            } else {
                crate::grid::Pos { row, col: start }
            }
        });
        let mut prev_attrs = prev_attrs.unwrap_or_default();

        let first_cell = self.at(usize::from(start));
        if wrapping && first_cell == &default_cell {
            let default_attrs = default_cell.attrs();
            if &prev_attrs != default_attrs {
                default_attrs.write_escape_code_diff(contents, &prev_attrs);
                prev_attrs = *default_attrs;
            }
            contents.push(b' ');
            crate::term::Backspace.write_buf(contents);
            crate::term::EraseChar::new(1).write_buf(contents);
            prev_pos = crate::grid::Pos { row, col: 0 };
        }

        let mut erase: Option<(u16, &crate::attrs::Attrs)> = None;
        for (col, cell) in self
            .cells()
            .enumerate()
            .skip(usize::from(start))
            .take(usize::from(width))
        {
            if prev_was_wide {
                prev_was_wide = false;
                continue;
            }
            prev_was_wide = cell.is_wide();

            // we limit the number of cols to a u16 (see Size)
            let col: u16 = col.try_into().unwrap();
            let pos = crate::grid::Pos { row, col };

            if let Some((prev_col, attrs)) = erase {
                if cell.has_contents() || cell.attrs() != attrs {
                    let new_pos = crate::grid::Pos { row, col: prev_col };
                    if wrapping
                        && prev_pos.row + 1 == new_pos.row
                        && prev_pos.col >= self.cols()
                    {
                        if new_pos.col > 0 {
                            contents.extend(
                                " ".repeat(usize::from(new_pos.col))
                                    .as_bytes(),
                            );
                        } else {
                            contents.extend(b" ");
                            crate::term::Backspace.write_buf(contents);
                        }
                    } else {
                        crate::term::MoveFromTo::new(prev_pos, new_pos)
                            .write_buf(contents);
                    }
                    prev_pos = new_pos;
                    if &prev_attrs != attrs {
                        attrs.write_escape_code_diff(contents, &prev_attrs);
                        prev_attrs = *attrs;
                    }
                    crate::term::EraseChar::new(pos.col - prev_col)
                        .write_buf(contents);
                    erase = None;
                }
            }

            if cell != &default_cell {
                let attrs = cell.attrs();
                if cell.has_contents() {
                    if pos != prev_pos {
                        if !wrapping
                            || prev_pos.row + 1 != pos.row
                            || prev_pos.col
                                < self.cols() - u16::from(cell.is_wide())
                            || pos.col != 0
                        {
                            crate::term::MoveFromTo::new(prev_pos, pos)
                                .write_buf(contents);
                        }
                        prev_pos = pos;
                    }

                    if &prev_attrs != attrs {
                        attrs.write_escape_code_diff(contents, &prev_attrs);
                        prev_attrs = *attrs;
                    }

                    prev_pos.col += if cell.is_wide() { 2 } else { 1 };
                    let cell_contents = cell.contents();
                    contents.extend(cell_contents.as_bytes());
                } else if erase.is_none() {
                    erase = Some((pos.col, attrs));
                }
            }
        }
        if let Some((prev_col, attrs)) = erase {
            let new_pos = crate::grid::Pos { row, col: prev_col };
            if wrapping
                && prev_pos.row + 1 == new_pos.row
                && prev_pos.col >= self.cols()
            {
                if new_pos.col > 0 {
                    contents.extend(
                        " ".repeat(usize::from(new_pos.col)).as_bytes(),
                    );
                } else {
                    contents.extend(b" ");
                    crate::term::Backspace.write_buf(contents);
                }
            } else {
                crate::term::MoveFromTo::new(prev_pos, new_pos)
                    .write_buf(contents);
            }
            prev_pos = new_pos;
            if &prev_attrs != attrs {
                attrs.write_escape_code_diff(contents, &prev_attrs);
                prev_attrs = *attrs;
            }
            crate::term::ClearRowForward.write_buf(contents);
        }

        (prev_pos, prev_attrs)
    }

    // while it's true that most of the logic in this is identical to
    // write_contents_formatted, i can't figure out how to break out the
    // common parts without making things noticeably slower.
    pub fn write_contents_diff(
        &self,
        contents: &mut Vec<u8>,
        prev: &Self,
        start: u16,
        width: u16,
        row: u16,
        wrapping: bool,
        prev_wrapping: bool,
        mut prev_pos: crate::grid::Pos,
        mut prev_attrs: crate::attrs::Attrs,
    ) -> (crate::grid::Pos, crate::attrs::Attrs) {
        let mut prev_was_wide = false;

        let first_cell = self.at(usize::from(start));
        let prev_first_cell = prev.at(usize::from(start));
        if wrapping
            && !prev_wrapping
            && first_cell == prev_first_cell
            && prev_pos.row + 1 == row
            && prev_pos.col
                >= self.cols() - u16::from(prev_first_cell.is_wide())
        {
            let first_cell_attrs = first_cell.attrs();
            if &prev_attrs != first_cell_attrs {
                first_cell_attrs
                    .write_escape_code_diff(contents, &prev_attrs);
                prev_attrs = *first_cell_attrs;
            }
            let mut cell_contents = prev_first_cell.contents();
            let need_erase = if cell_contents.is_empty() {
                cell_contents = " ";
                true
            } else {
                false
            };
            contents.extend(cell_contents.as_bytes());
            crate::term::Backspace.write_buf(contents);
            if prev_first_cell.is_wide() {
                crate::term::Backspace.write_buf(contents);
            }
            if need_erase {
                crate::term::EraseChar::new(1).write_buf(contents);
            }
            prev_pos = crate::grid::Pos { row, col: 0 };
        }

        let mut erase: Option<(u16, &crate::attrs::Attrs)> = None;
        for (col, (cell, prev_cell)) in self
            .cells()
            .zip(prev.cells())
            .enumerate()
            .skip(usize::from(start))
            .take(usize::from(width))
        {
            if prev_was_wide {
                prev_was_wide = false;
                continue;
            }
            prev_was_wide = cell.is_wide();

            // we limit the number of cols to a u16 (see Size)
            let col: u16 = col.try_into().unwrap();
            let pos = crate::grid::Pos { row, col };

            if let Some((prev_col, attrs)) = erase {
                if cell.has_contents() || cell.attrs() != attrs {
                    let new_pos = crate::grid::Pos { row, col: prev_col };
                    if wrapping
                        && prev_pos.row + 1 == new_pos.row
                        && prev_pos.col >= self.cols()
                    {
                        if new_pos.col > 0 {
                            contents.extend(
                                " ".repeat(usize::from(new_pos.col))
                                    .as_bytes(),
                            );
                        } else {
                            contents.extend(b" ");
                            crate::term::Backspace.write_buf(contents);
                        }
                    } else {
                        crate::term::MoveFromTo::new(prev_pos, new_pos)
                            .write_buf(contents);
                    }
                    prev_pos = new_pos;
                    if &prev_attrs != attrs {
                        attrs.write_escape_code_diff(contents, &prev_attrs);
                        prev_attrs = *attrs;
                    }
                    crate::term::EraseChar::new(pos.col - prev_col)
                        .write_buf(contents);
                    erase = None;
                }
            }

            if cell != prev_cell {
                let attrs = cell.attrs();
                if cell.has_contents() {
                    if pos != prev_pos {
                        if !wrapping
                            || prev_pos.row + 1 != pos.row
                            || prev_pos.col
                                < self.cols() - u16::from(cell.is_wide())
                            || pos.col != 0
                        {
                            crate::term::MoveFromTo::new(prev_pos, pos)
                                .write_buf(contents);
                        }
                        prev_pos = pos;
                    }

                    if &prev_attrs != attrs {
                        attrs.write_escape_code_diff(contents, &prev_attrs);
                        prev_attrs = *attrs;
                    }

                    prev_pos.col += if cell.is_wide() { 2 } else { 1 };
                    contents.extend(cell.contents().as_bytes());
                } else if erase.is_none() {
                    erase = Some((pos.col, attrs));
                }
            }
        }
        if let Some((prev_col, attrs)) = erase {
            let new_pos = crate::grid::Pos { row, col: prev_col };
            if wrapping
                && prev_pos.row + 1 == new_pos.row
                && prev_pos.col >= self.cols()
            {
                if new_pos.col > 0 {
                    contents.extend(
                        " ".repeat(usize::from(new_pos.col)).as_bytes(),
                    );
                } else {
                    contents.extend(b" ");
                    crate::term::Backspace.write_buf(contents);
                }
            } else {
                crate::term::MoveFromTo::new(prev_pos, new_pos)
                    .write_buf(contents);
            }
            prev_pos = new_pos;
            if &prev_attrs != attrs {
                attrs.write_escape_code_diff(contents, &prev_attrs);
                prev_attrs = *attrs;
            }
            crate::term::ClearRowForward.write_buf(contents);
        }

        // if this row is going from wrapped to not wrapped, we need to erase
        // and redraw the last character to break wrapping. if this row is
        // wrapped, we need to redraw the last character without erasing it to
        // position the cursor after the end of the line correctly so that
        // drawing the next line can just start writing and be wrapped.
        if (!self.wrapped && prev.wrapped) || (!prev.wrapped && self.wrapped)
        {
            let end_pos = if self.at(usize::from(self.cols() - 1))
                .is_wide_continuation()
            {
                crate::grid::Pos {
                    row,
                    col: self.cols() - 2,
                }
            } else {
                crate::grid::Pos {
                    row,
                    col: self.cols() - 1,
                }
            };
            crate::term::MoveFromTo::new(prev_pos, end_pos)
                .write_buf(contents);
            prev_pos = end_pos;
            if !self.wrapped {
                crate::term::EraseChar::new(1).write_buf(contents);
            }
            let end_cell = self.at(usize::from(end_pos.col));
            if end_cell.has_contents() {
                let attrs = end_cell.attrs();
                if &prev_attrs != attrs {
                    attrs.write_escape_code_diff(contents, &prev_attrs);
                    prev_attrs = *attrs;
                }
                contents.extend(end_cell.contents().as_bytes());
                prev_pos.col += if end_cell.is_wide() { 2 } else { 1 };
            }
        }

        (prev_pos, prev_attrs)
    }
}

/// (keepane) `snapshot`: a cell whose attributes follow it (they differ
/// from the cell before), as a flag in its length byte, which never uses
/// this bit.
const SNAP_ATTRS: u8 = 0b0010_0000;
/// (keepane) `snapshot`: the cell before, again, `u16` more times: a length
/// byte no cell has (31 bytes, more than a cell holds).
const SNAP_REPEAT: u8 = 0b0001_1111;

// (keepane) `snapshot`: a row as bytes, runs of the same cell once.
impl Row {
    pub(crate) fn write_snap(&self, w: &mut crate::snapshot::Writer) {
        w.u16(self.cols());
        w.u8(u8::from(self.wrapped));
        let mut attrs = crate::attrs::Attrs::default();
        // Every cell, those a packed row lets go too: a snapshot reads the
        // same whatever the row keeps.
        let width = usize::from(self.width);
        let mut i = 0;
        while i < width {
            let cell = self.at(i);
            let (len, bytes, a) = cell.snap_parts();
            let differ = *a != attrs;
            w.u8(len | if differ { SNAP_ATTRS } else { 0 });
            w.bytes(bytes);
            if differ {
                a.write_snap(w);
                attrs = *a;
            }
            let same = (i + 1..width).map(|j| self.at(j)).take(usize::from(u16::MAX)).take_while(|c| *c == cell).count();
            if same > 0 {
                w.u8(SNAP_REPEAT);
                // at most u16::MAX, taken above
                w.u16(u16::try_from(same).unwrap());
            }
            i += 1 + same;
        }
    }

    /// `cols`: the width a row on screen has. A row of the scrollback
    /// (`None`) has the width it had when it scrolled off: a screen resized
    /// since leaves it as it was (`Grid::set_size`).
    pub(crate) fn read_snap(r: &mut crate::snapshot::Reader, cols: Option<u16>) -> Option<Self> {
        let width = r.u16()?;
        if cols.is_some_and(|c| c != width) || width == 0 {
            return None;
        }
        // A row of the scrollback is only read: packed, as it was kept.
        let scrollback = cols.is_none();
        let cols = width;
        let wrapped = match r.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let mut cells: Vec<crate::Cell> = Vec::with_capacity(usize::from(cols));
        let mut attrs = crate::attrs::Attrs::default();
        while cells.len() < usize::from(cols) {
            let h = r.u8()?;
            if h == SNAP_REPEAT {
                let n = usize::from(r.u16()?);
                let last = cells.last()?.clone();
                if cells.len() + n > usize::from(cols) {
                    return None;
                }
                cells.extend(std::iter::repeat_n(last, n));
                continue;
            }
            let len = h & !SNAP_ATTRS;
            let bytes = r.take(usize::from(len & 0b0001_1111))?.to_vec();
            if h & SNAP_ATTRS != 0 {
                attrs = crate::attrs::Attrs::read_snap(r)?;
            }
            cells.push(crate::Cell::from_snap_parts(len, &bytes, attrs)?);
        }
        let mut row = Self { cells, width: cols, wrapped };
        if scrollback {
            row.pack();
        }
        Some(row)
    }
}
