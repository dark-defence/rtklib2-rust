//! The scale of a time slider: which place from 0 to 1 a time of the shown layers has, and
//! back. The times that the layers cover are pieces; long empty time between two pieces is
//! drawn short, so that two layers of different days stay usable. It has no drawing code.

use rtklib2_core::time::Time;

use crate::compare;

#[cfg(test)]
mod tests;

/// The least drawn length of a piece, as a share of the sum of the lengths of all pieces.
/// The value is not tested with users.
const PIECE_SHARE_MIN: f64 = 0.01;

/// The most drawn length of the empty time between two pieces, as a share of the sum of
/// the lengths of all pieces. The value is not tested with users.
const GAP_SHARE_MAX: f64 = 0.02;

/// An empty time is drawn at least this long when the share gives less, in s. The value is
/// not tested with users.
const GAP_MAX_LEAST_S: f64 = 1.0;

/// Times without a break, and the places on the slider where they start and end.
pub(crate) struct Piece {
    pub(crate) span: [Time; 2],
    pub(crate) places: [f64; 2],
    /// The empty time before the piece is drawn shorter than it is.
    pub(crate) cut_before: bool,
}

/// The scale of the slider.
pub(crate) struct TimeScale {
    pieces: Vec<Piece>,
}

impl TimeScale {
    /// The scale for the times of layers, each given by its first and last time. `None`
    /// when there is nothing to slide: no layer, or one moment only.
    pub(crate) fn new(spans: &[[Time; 2]]) -> Option<Self> {
        let joined = joined(spans);
        let total: f64 = joined.iter().map(length).sum();
        let gap_most = (GAP_SHARE_MAX * total).max(GAP_MAX_LEAST_S);
        let mut drawn = 0.0;
        let mut pieces: Vec<Piece> = Vec::with_capacity(joined.len());
        for span in joined {
            let mut cut_before = false;
            if let Some(before) = pieces.last() {
                let gap = span[0] - before.span[1];
                cut_before = gap > gap_most;
                drawn += gap.min(gap_most);
            }
            let end = drawn + length(&span).max(PIECE_SHARE_MIN * total);
            pieces.push(Piece {
                span,
                places: [drawn, end],
                cut_before,
            });
            drawn = end;
        }
        if drawn <= 0.0 {
            return None;
        }
        for piece in &mut pieces {
            piece.places = piece.places.map(|at| at / drawn);
        }
        Some(Self { pieces })
    }

    /// The pieces in rising order of time.
    pub(crate) fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// The place of `time`, from 0 to 1. A time before the first piece is at 0 and one
    /// after the last piece at 1.
    pub(crate) fn place(&self, time: Time) -> f64 {
        let next = self.pieces.partition_point(|p| p.span[1] - time < 0.0);
        let Some(piece) = self.pieces.get(next) else {
            return 1.0;
        };
        if time - piece.span[0] >= 0.0 {
            let share = share(time - piece.span[0], length(&piece.span));
            return between(piece.places, share);
        }
        let Some(before) = next.checked_sub(1).map(|i| &self.pieces[i]) else {
            return 0.0;
        };
        let share = share(time - before.span[1], piece.span[0] - before.span[1]);
        between([before.places[1], piece.places[0]], share)
    }

    /// The time at `place`; a place outside 0 to 1 is at the nearer end.
    pub(crate) fn time(&self, place: f64) -> Time {
        let place = place.clamp(0.0, 1.0);
        let next = self.pieces.partition_point(|p| p.places[1] < place);
        let next = next.min(self.pieces.len() - 1);
        let piece = &self.pieces[next];
        let [start, end] = piece.places;
        if place >= start {
            return piece.span[0] + share(place - start, end - start) * length(&piece.span);
        }
        let Some(before) = next.checked_sub(1).map(|i| &self.pieces[i]) else {
            return piece.span[0];
        };
        let share = share(place - before.places[1], start - before.places[1]);
        before.span[1] + share * (piece.span[0] - before.span[1])
    }
}

/// The spans in rising order of time, joined where they touch.
fn joined(spans: &[[Time; 2]]) -> Vec<[Time; 2]> {
    let mut spans: Vec<[Time; 2]> = spans
        .iter()
        .map(|&[a, b]| if b - a < 0.0 { [b, a] } else { [a, b] })
        .collect();
    spans.sort_by(|a, b| (a[0] - b[0]).total_cmp(&0.0));
    let slack = compare::longest_apart(None, None, 0.0);
    let mut joined: Vec<[Time; 2]> = Vec::with_capacity(spans.len());
    for [first, last] in spans {
        match joined.last_mut() {
            Some(piece) if first - piece[1] <= slack => {
                if last - piece[1] > 0.0 {
                    piece[1] = last;
                }
            }
            _ => joined.push([first, last]),
        }
    }
    joined
}

/// The length of a span, in s.
fn length(span: &[Time; 2]) -> f64 {
    span[1] - span[0]
}

/// `part` of `whole`; 0 for a whole of no length.
fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part / whole } else { 0.0 }
}

/// The value at `share` of the way from `from` to `to`.
fn between([from, to]: [f64; 2], share: f64) -> f64 {
    from + share * (to - from)
}
