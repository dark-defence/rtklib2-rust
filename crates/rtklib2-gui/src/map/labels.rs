//! The names on the map: which things share one ring, what the ring says, and where each
//! name stands so that none covers another one or the texts of the map. It has no
//! drawing code.

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

/// Small things whose middles are nearer than this to the first one of a group join it
/// (points, start value, `untested`).
const GROUP_POINTS: f32 = 24.0;

/// The most lines of names beside a ring; with more things, the last line counts the
/// rest.
const NAME_LINES_MAX: usize = 4;

/// The space that stays free around a name (points).
const GAP: f32 = 3.0;

/// How often a name moves down and up before it is left out (start value, `untested`).
const STEPS: u32 = 12;

/// What two boxes may lack of the space between them by rounding (points).
const ROUNDING: f32 = 0.01;

/// The groups of the things with these `middles` on the screen, each as their places in
/// the slice. A thing joins the first group whose first middle is near, so a group keeps
/// its place.
pub(crate) fn groups(middles: &[Pos2]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (index, middle) in middles.iter().enumerate() {
        let near = |group: &&mut Vec<usize>| middles[group[0]].distance(*middle) < GROUP_POINTS;
        match groups.iter_mut().find(near) {
            Some(group) => group.push(index),
            None => groups.push(vec![index]),
        }
    }
    groups
}

/// The lines beside a ring, one for each name.
pub(crate) fn ring_text(names: &[&str]) -> String {
    if names.len() <= NAME_LINES_MAX {
        return names.join("\n");
    }
    let shown = NAME_LINES_MAX - 1;
    let rest = names.len() - shown;
    format!("{}\n+ {rest} more", names[..shown].join("\n"))
}

/// A name that wants to stand beside a point.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wish {
    /// The point.
    pub(crate) at: Pos2,
    /// The distance that stays between the point and the box.
    pub(crate) keep: f32,
    /// The size of the box.
    pub(crate) size: Vec2,
}

/// Where a name stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placed {
    /// Its box.
    pub(crate) rect: Rect,
    /// It is not level with its point.
    pub(crate) moved: bool,
}

/// The boxes that a wish tries, in order: right of its point and left of it, then the
/// same two moved down and up by one step, by two, and so on.
fn boxes(wish: Wish) -> impl Iterator<Item = Placed> {
    let step = wish.size.y + GAP;
    let shifts = (0..=STEPS).flat_map(move |count| {
        let down = count as f32 * step;
        let both = [Some(down), (count > 0).then_some(-down)];
        both.into_iter().flatten()
    });
    shifts.flat_map(move |shift| {
        let right = wish.at.x + wish.keep;
        let left = wish.at.x - wish.keep - wish.size.x;
        [right, left].map(|x| {
            let top = pos2(x, wish.at.y + shift - wish.size.y / 2.0);
            Placed {
                rect: Rect::from_min_size(top, wish.size),
                moved: shift != 0.0,
            }
        })
    })
}

/// True when two boxes are nearer than [`GAP`].
pub(crate) fn touch(a: Rect, b: Rect) -> bool {
    let reach = vec2(GAP - ROUNDING, GAP - ROUNDING);
    let low = b.min - reach;
    let high = b.max + reach;
    a.min.x < high.x && a.max.x > low.x && a.min.y < high.y && a.max.y > low.y
}

/// A place for each wish, in their order: the first box that lies whole in `view` and
/// touches no box of `taken` and no box placed before. `None` when there is none.
pub(crate) fn place(view: Rect, taken: &[Rect], wishes: &[Wish]) -> Vec<Option<Placed>> {
    let mut used = taken.to_vec();
    let free = |wish: &Wish| {
        let placed = boxes(*wish).find(|one| {
            view.contains_rect(one.rect) && !used.iter().any(|&other| touch(one.rect, other))
        });
        used.extend(placed.map(|one| one.rect));
        placed
    };
    wishes.iter().map(free).collect()
}
