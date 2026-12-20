use super::runner::check;
use proptest::prelude::*;
use rtklib2_core::time::Time;
use std::cmp::Ordering;

// Binary ticks make whole-second carry exact, also beyond i64::MAX.
const ORDER_TICKS: i128 = 1_i128 << 53;
const INPUT_TICKS: i64 = 1 << 20;

fn ticks(t: Time) -> i128 {
    i128::from(t.secs()) * ORDER_TICKS + (t.frac() * ORDER_TICKS as f64) as i128
}

fn order_laws(times: [Time; 3]) {
    for a in times {
        for b in times {
            let expected = ticks(a).cmp(&ticks(b));
            let forward = a == b;
            let backward = b == a;
            assert_eq!(forward, backward);
            assert_eq!(a == b, expected == Ordering::Equal);
            assert_eq!(a.partial_cmp(&b), Some(expected));
            assert_eq!(b.partial_cmp(&a), Some(expected.reverse()));
            assert_eq!(
                [a < b, a <= b, a > b, a >= b],
                [
                    expected.is_lt(),
                    !expected.is_gt(),
                    expected.is_gt(),
                    !expected.is_lt()
                ]
            );
        }
    }
    let mut sorted = times;
    sorted.sort_by_key(|t| ticks(*t));
    assert!(sorted[0] <= sorted[1]);
    assert!(sorted[1] <= sorted[2]);
    assert!(sorted[0] <= sorted[2]);
}

#[test]
fn finite_time_order_matches_integer_ticks() {
    check(
        64,
        0x7469_6d65,
        (any::<[i64; 3]>(), 0..=INPUT_TICKS),
        |(s, f)| {
            let fraction = f as f64 / INPUT_TICKS as f64;
            let parts = |secs, frac| Time::from_parts(secs, frac).unwrap();
            let a = parts(s[0], fraction);
            order_laws([a, parts(s[1], 0.0), parts(s[2], 1.0)]);
            order_laws([a, a, parts(s[0].saturating_add(1), 0.0)]);
            for second in [i64::MIN, -1, 0, 1, i64::MAX] {
                order_laws([
                    parts(second, 0.0),
                    parts(second, f64::from_bits(1.0_f64.to_bits() - 1)),
                    parts(second, 1.0),
                ]);
            }
            Ok(())
        },
    );
}

#[test]
fn arithmetic_carry_matches_integer_division() {
    check(
        64,
        0x0063_6172_7279,
        (any::<i64>(), 0..=INPUT_TICKS, -INPUT_TICKS..=INPUT_TICKS),
        |(s, f, d)| {
            for s in [s, i64::MIN, i64::MAX] {
                for f in [f, 0, INPUT_TICKS] {
                    let t = Time::from_parts(s, f as f64 / INPUT_TICKS as f64).unwrap();
                    for change in [d, -d, INPUT_TICKS, -INPUT_TICKS] {
                        let total = f + change;
                        let whole = (i128::from(s) + i128::from(total.div_euclid(INPUT_TICKS)))
                            .clamp(i128::from(i64::MIN), i128::from(i64::MAX));
                        let expected = whole * ORDER_TICKS
                            + i128::from(total.rem_euclid(INPUT_TICKS))
                                * (ORDER_TICKS / i128::from(INPUT_TICKS));
                        assert_eq!(ticks(t + change as f64 / INPUT_TICKS as f64), expected);
                        assert_eq!(
                            t - (-(change as f64) / INPUT_TICKS as f64),
                            t + change as f64 / INPUT_TICKS as f64
                        );
                    }
                }
            }
            Ok(())
        },
    );
}

#[test]
fn nonfinite_time_arithmetic_is_unordered() {
    let finite = Time::from_parts(0, 0.5).unwrap();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for bad in [finite + value, finite - value] {
            assert!(bad.frac().is_nan());
            assert_eq!(bad.partial_cmp(&finite), None);
            assert_eq!(finite.partial_cmp(&bad), None);
            assert_eq!(bad.partial_cmp(&bad), None);
            let copy = bad;
            assert_ne!(bad, copy);
        }
    }
}
