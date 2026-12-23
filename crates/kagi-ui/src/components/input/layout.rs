/*!
 * Shaped text of an input and the mapping between byte offsets and pixel
 * positions. Positions are relative to the text origin (top-left of the
 * first line, before scrolling).
 *
 * The shaped text may differ from the content: masked inputs shape one
 * mask character per grapheme. Offsets in and out of this type are always
 * content offsets.
 */

use gpui::{Pixels, Point, WrappedLine, point, px};
use smallvec::SmallVec;

/// Character shown for each grapheme of a masked input.
pub const MASK_CHAR: char = '•';

pub struct TextLayout {
    lines: SmallVec<[WrappedLine; 1]>,
    /// Shaped-text offset where each hard line starts.
    starts: Vec<usize>,
    tops: Vec<Pixels>,
    line_height: Pixels,
    /// For masked text: the content's grapheme stops (see `text::grapheme_stops`).
    mask_stops: Option<Vec<usize>>,
}

impl TextLayout {
    pub fn new(
        lines: SmallVec<[WrappedLine; 1]>,
        line_height: Pixels,
        mask_stops: Option<Vec<usize>>,
    ) -> Self {
        let mut starts = Vec::with_capacity(lines.len());
        let mut tops = Vec::with_capacity(lines.len());
        let (mut start, mut top) = (0, Pixels::ZERO);
        for line in &lines {
            starts.push(start);
            tops.push(top);
            start += line.len() + 1;
            top += line.size(line_height).height;
        }
        Self {
            lines,
            starts,
            tops,
            line_height,
            mask_stops,
        }
    }

    pub fn lines(&self) -> impl Iterator<Item = (Pixels, &WrappedLine)> {
        self.tops.iter().copied().zip(&self.lines)
    }

    pub fn line_height(&self) -> Pixels {
        self.line_height
    }

    /// Widest row.
    pub fn width(&self) -> Pixels {
        self.lines
            .iter()
            .map(|line| line.width())
            .fold(Pixels::ZERO, Pixels::max)
    }

    /// Height of all rows.
    pub fn height(&self) -> Pixels {
        match (self.tops.last(), self.lines.last()) {
            (Some(&top), Some(line)) => top + line.size(self.line_height).height,
            _ => self.line_height,
        }
    }

    fn content_to_shaped(&self, offset: usize) -> usize {
        match &self.mask_stops {
            None => offset,
            Some(stops) => {
                let (Ok(ix) | Err(ix)) = stops.binary_search(&offset);
                ix * MASK_CHAR.len_utf8()
            }
        }
    }

    fn shaped_to_content(&self, shaped: usize) -> usize {
        match &self.mask_stops {
            None => shaped,
            Some(stops) => stops[(shaped / MASK_CHAR.len_utf8()).min(stops.len() - 1)],
        }
    }

    /// Top-left of the caret at `offset`.
    pub fn position_for_offset(&self, offset: usize) -> Point<Pixels> {
        let shaped = self.content_to_shaped(offset);
        let ix = self
            .starts
            .partition_point(|&start| start <= shaped)
            .saturating_sub(1);
        let Some(line) = self.lines.get(ix) else {
            return Point::default();
        };
        let local = line
            .position_for_index(shaped - self.starts[ix], self.line_height)
            .unwrap_or_default();
        point(local.x, self.tops[ix] + local.y)
    }

    /**
     * The closest caret offset to `position`; points outside the text
     * clamp to the nearest row and column.
     */
    pub fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        self.hit(position, true).unwrap_or(0)
    }

    /// The offset of the character under `position`, if there is one.
    pub fn exact_offset_for_position(&self, position: Point<Pixels>) -> Option<usize> {
        self.hit(position, false)
    }

    fn hit(&self, position: Point<Pixels>, closest: bool) -> Option<usize> {
        let ix = self
            .tops
            .partition_point(|&top| top <= position.y)
            .saturating_sub(1);
        let line = self.lines.get(ix)?;
        let height = line.size(self.line_height).height;
        let local = point(
            position.x.max(Pixels::ZERO),
            (position.y - self.tops[ix]).clamp(Pixels::ZERO, height - px(1.)),
        );
        let index = if closest {
            let (Ok(index) | Err(index)) = line.closest_index_for_position(local, self.line_height);
            index
        } else {
            line.index_for_position(local, self.line_height).ok()?
        };
        Some(self.shaped_to_content(self.starts[ix] + index))
    }
}
