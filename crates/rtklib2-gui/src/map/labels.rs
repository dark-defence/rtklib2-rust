//! The names on the map: which things share one ring, what the ring says, and where each
//! name stands so that none covers another one or the texts of the map. It has no
//! drawing code.

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

use crate::position::{BASE_TEXT, PositionState, before_text, with_age};

/// Small things whose middles are nearer than this to the first one of a group join it
/// (points, start value, `untested`).
const GROUP_POINTS: f32 = 24.0;

/// The two positions of a receiver get their own names when their marks are farther
/// apart than this (points, start value, `untested`).
const APART_POINTS: f32 = 40.0;

/// The most lines of names beside a ring; with more things, the last line counts the
/// rest.
const NAME_LINES_MAX: usize = 4;

/// The space that stays free around a name (points).
pub(crate) const GAP: f32 = 3.0;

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
    first_free(view, taken, wishes, usize::MAX)
}

/// As [`place`], but a box stands right of its point or left of it and is never moved.
pub(crate) fn level(view: Rect, taken: &[Rect], wishes: &[Wish]) -> Vec<Option<Placed>> {
    // The first two boxes of [`boxes`] are the ones that are level with the point.
    first_free(view, taken, wishes, 2)
}

/// A place for each wish among the first `tries` of its [`boxes`].
fn first_free(view: Rect, taken: &[Rect], wishes: &[Wish], tries: usize) -> Vec<Option<Placed>> {
    let mut used = taken.to_vec();
    let free = |wish: &Wish| {
        let placed = boxes(*wish).take(tries).find(|one| {
            view.contains_rect(one.rect) && !used.iter().any(|&other| touch(one.rect, other))
        });
        used.extend(placed.map(|one| one.rect));
        placed
    };
    wishes.iter().map(free).collect()
}

/// The first box of `size` right, left, above or below of the point `at`, `keep` away
/// from it, that lies whole in `view` and touches no box of `taken`. A box is never
/// moved farther off.
pub(crate) fn beside(view: Rect, taken: &[Rect], at: Pos2, keep: f32, size: Vec2) -> Option<Rect> {
    let level = at.y - size.y / 2.0;
    let middle = at.x - size.x / 2.0;
    let corners = [
        pos2(at.x + keep, level),
        pos2(at.x - keep - size.x, level),
        pos2(middle, at.y - keep - size.y),
        pos2(middle, at.y + keep),
    ];
    let mut boxes = corners.iter().map(|&min| Rect::from_min_size(min, size));
    boxes.find(|one| view.contains_rect(*one) && !taken.iter().any(|&other| touch(*one, other)))
}

/// The newest point of a position of the receiver on the screen.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Newest<'a> {
    /// Its place.
    pub(crate) at: Pos2,
    /// Its own name.
    pub(crate) name: &'a str,
    /// Its state.
    pub(crate) state: PositionState,
    /// How long before the moment that is looked at it is (s), when its name says so.
    pub(crate) age_s: Option<f64>,
}

/// The names at the newest points of the receiver `head`, each with its place. Two
/// points that are near share the name of the receiver, unless the first one is held as
/// a base or only one of them, or each with other words, says how old it is.
pub(crate) fn receiver_names(
    head: &str,
    raw: Option<Newest<'_>>,
    processed: Option<Newest<'_>>,
) -> Vec<(Pos2, String)> {
    let text = |one: Newest<'_>, name: &str| with_age(one.state.after_name(name), one.age_s);
    let own = |one: Newest<'_>| (one.at, text(one, one.name));
    let words = |one: Newest<'_>| one.age_s.map(before_text);
    match (raw, processed) {
        (Some(raw), Some(processed))
            if !raw.name.ends_with(BASE_TEXT)
                && raw.at.distance(processed.at) <= APART_POINTS
                && words(raw) == words(processed) =>
        {
            vec![(raw.at, text(raw, head))]
        }
        (raw, processed) => [raw, processed].into_iter().flatten().map(own).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups_of(xs: &[f32]) -> Vec<Vec<usize>> {
        let middles: Vec<Pos2> = xs.iter().map(|&x| pos2(x, 0.0)).collect();
        groups(&middles)
    }

    fn newest(x: f32, name: &str, state: PositionState) -> Option<Newest<'_>> {
        let at = pos2(x, 0.0);
        let age_s = None;
        Some(Newest {
            at,
            name,
            state,
            age_s,
        })
    }

    fn names(raw: Option<Newest<'_>>, processed: Option<Newest<'_>>) -> Vec<String> {
        let found = receiver_names("Receiver", raw, processed);
        found.into_iter().map(|(_, name)| name).collect()
    }

    #[test]
    fn near_positions_share_the_name_of_the_receiver() {
        use PositionState::{BasePoint, Live, NoFix, NoSolution};
        let raw = |state| newest(0.0, "Receiver, raw", state);
        let base = newest(0.0, "Receiver, base point", BasePoint);
        let processed = |x, state| newest(x, "Receiver, processed", state);
        let two = ["Receiver, raw", "Receiver, processed"];
        assert_eq!(names(raw(Live), processed(39.0, Live)), ["Receiver"]);
        assert_eq!(names(raw(Live), processed(41.0, Live)), two);
        let station = ["Receiver, base point", "Receiver, processed"];
        assert_eq!(names(base, processed(10.0, Live)), station);
        assert_eq!(names(base, None), station[..1]);
        assert_eq!(names(raw(Live), None), two[..1]);
        assert_eq!(names(None, processed(0.0, Live)), two[1..]);
        assert_eq!(
            names(raw(NoFix), processed(9.0, Live)),
            ["Receiver, no fix"]
        );
        assert_eq!(
            names(raw(NoFix), processed(50.0, NoSolution)),
            ["Receiver, raw, no fix", "Receiver, processed, no solution"]
        );
    }

    #[test]
    fn near_positions_share_a_name_only_with_the_same_words_of_age() {
        let live = PositionState::Live;
        let held = |one: Option<Newest<'static>>, age| {
            one.map(|one| Newest {
                age_s: Some(age),
                ..one
            })
        };
        let raw = || newest(0.0, "Receiver, raw", live);
        let processed = || newest(9.0, "Receiver, processed", live);
        assert_eq!(
            names(held(raw(), 0.3), held(processed(), 0.3)),
            ["Receiver, 0.3 s before"]
        );
        assert_eq!(
            names(held(raw(), 0.3), processed()),
            ["Receiver, raw, 0.3 s before", "Receiver, processed"]
        );
        assert_eq!(names(raw(), processed()), ["Receiver"]);
    }

    #[test]
    fn middles_join_under_24_points() {
        assert_eq!(groups_of(&[0.0, 23.0]), [vec![0, 1]]);
        assert_eq!(groups_of(&[0.0, 25.0]), [vec![0], vec![1]]);
    }

    // C is 40 points from the first one of the group, though only 20 from B.
    #[test]
    fn a_group_keeps_the_place_of_its_first_one() {
        assert_eq!(groups_of(&[0.0, 20.0, 40.0]), [vec![0, 1], vec![2]]);
    }

    #[test]
    fn more_than_four_names_are_counted() {
        assert_eq!(ring_text(&["a", "b", "c", "d"]), "a\nb\nc\nd");
        assert_eq!(ring_text(&["a", "b", "c", "d", "e"]), "a\nb\nc\n+ 2 more");
        let six = ["a", "b", "c", "d", "e", "f"];
        assert_eq!(ring_text(&six), "a\nb\nc\n+ 3 more");
    }

    /// The view of a small window.
    fn view() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(547.0, 380.0))
    }

    /// A name 80 by 15 points, 14 points from its point.
    fn wish(x: f32, y: f32) -> Wish {
        Wish {
            at: pos2(x, y),
            keep: 14.0,
            size: vec2(80.0, 15.0),
        }
    }

    /// Asserts that the boxes lie in the view and that no two touch, nor one of `taken`.
    fn apart(placed: &[Option<Placed>], taken: &[Rect]) {
        let mut all = taken.to_vec();
        for one in placed.iter().flatten() {
            assert!(view().contains_rect(one.rect), "{one:?}");
            for &other in &all {
                assert!(!touch(one.rect, other), "{one:?} {other:?}");
                assert!(!one.rect.shrink(ROUNDING).intersects(other), "{one:?}");
            }
            all.push(one.rect);
        }
    }

    #[test]
    fn a_name_stands_right_of_its_point() {
        let placed = place(view(), &[], &[wish(270.0, 190.0)])[0].expect("placed");
        assert_eq!(placed.rect.left_center(), pos2(284.0, 190.0));
        assert!(!placed.moved);
    }

    #[test]
    fn near_the_right_edge_it_stands_left() {
        let placed = place(view(), &[], &[wish(527.0, 190.0)])[0].expect("placed");
        assert_eq!(placed.rect.right_center(), pos2(513.0, 190.0));
        assert!(!placed.moved);
    }

    // Steps of 18 points: in the middle two names fit at the point and four at each step,
    // at a side one and two, in a corner one at each step.
    #[test]
    fn eight_names_at_one_point_are_all_placed() {
        for x in [0.0, 20.0, 273.0, 527.0, 547.0] {
            for y in [0.0, 20.0, 190.0, 360.0, 380.0] {
                // A point at the edge itself still has whole boxes beside it.
                let y = f32::clamp(y, 7.5, 372.5);
                let placed = place(view(), &[], &[wish(x, y); 8]);
                assert_eq!(placed.iter().flatten().count(), 8, "{x} {y}");
                apart(&placed, &[]);
            }
        }
    }

    /// Numbers that look random and are the same in each run.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, limit: u64) -> u64 {
            // A linear congruential generator; its high bits are taken.
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) % limit
        }
    }

    #[test]
    fn made_up_names_never_touch() {
        let mut numbers = Numbers(7);
        for _ in 0..300 {
            let count = 1 + numbers.below(16);
            let wishes: Vec<Wish> = (0..count)
                .map(|_| {
                    let mut wish = wish(numbers.below(547) as f32, numbers.below(380) as f32);
                    wish.size.x = 30.0 + numbers.below(150) as f32;
                    wish
                })
                .collect();
            let placed = place(view(), &[], &wishes);
            apart(&placed, &[]);
            assert_eq!(placed[0], place(view(), &[], &wishes[..1])[0]);
        }
    }

    #[test]
    fn an_id_stands_right_left_above_or_below_its_mark() {
        let at = pos2(270.0, 190.0);
        let size = vec2(30.0, 12.0);
        let square = |x: f32, y: f32| Rect::from_center_size(pos2(x, y), size);
        let found = |taken: &[Rect]| beside(view(), taken, at, 10.0, size);
        let right = square(295.0, 190.0);
        let left = square(245.0, 190.0);
        let above = square(270.0, 174.0);
        let below = square(270.0, 206.0);
        assert_eq!(found(&[]), Some(right), "right");
        assert_eq!(found(&[right]), Some(left), "left");
        assert_eq!(found(&[right, left]), Some(above), "above");
        assert_eq!(found(&[right, left, above]), Some(below), "below");
        assert_eq!(found(&[right, left, above, below]), None, "none");
        // At the right edge of the view there is no room on the right.
        let near = pos2(540.0, 190.0);
        let placed = beside(view(), &[], near, 10.0, size).expect("placed");
        assert_eq!(placed.right(), 530.0, "edge");
    }

    // The scale bar at the bottom left and the sources at the bottom right: a name
    // beside them goes up.
    #[test]
    fn names_stay_off_the_taken_boxes() {
        let scale = Rect::from_min_max(pos2(10.0, 345.0), pos2(170.0, 370.0));
        let sources = Rect::from_min_max(pos2(380.0, 355.0), pos2(537.0, 370.0));
        let taken = [scale, sources];
        let wishes = [wish(90.0, 360.0), wish(450.0, 362.0)];
        let placed = place(view(), &taken, &wishes);
        assert_eq!(placed.iter().flatten().count(), 2);
        assert!(placed.iter().flatten().all(|one| one.moved), "{placed:?}");
        apart(&placed, &taken);
    }
}
