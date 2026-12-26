//! Comparison of the integer least squares step with two calls of the C program `rnx2rtkp`
//! built from the reference commit, on real float solutions.
//!
//! Source of the expected values: the trace lines in `testdata/reference/lambda_rtk.txt`
//! (`testdata/reference/commands.txt`, section 40). The inputs are the float double
//! differences and their covariance in full, from the RTK engine of this repository. The
//! test first compares them with the values that the C program printed for the same epoch.
//!
//! The C program prints the float ambiguities and the candidates with 2 decimals, the
//! diagonal of the covariance times 1000 with 4 decimals and the squared norms with 2
//! decimals. So each bound is half a print step of that value.

mod common;

use common::testdata;
use rtklib2_core::lambda::integer_least_squares;

/// Half a print step of a value with 2 decimals (cycles, or a squared norm).
const HALF_STEP: f64 = 0.005;
/// Half a print step of the diagonal of the covariance times 1000 (4 decimals).
const HALF_STEP_COVARIANCE: f64 = 0.000_05;
/// The largest distance of a candidate value from its integer. The back transformation adds
/// rounding errors only: up to 4.3e-6 cycles were seen with ambiguities near 7.5e7 cycles.
const INTEGER_BOUND: f64 = 1e-5;
/// Room for the rounding of the difference of two printed values.
const ROUNDING: f64 = 1e-9;

/// One call: the input and the printed values of the C program.
#[derive(Default)]
struct Call {
    name: String,
    ambiguities: Vec<f64>,
    covariance: Vec<Vec<f64>>,
    float: Vec<f64>,
    diagonal: Vec<f64>,
    best: Vec<f64>,
    next: Vec<f64>,
    norms: Vec<f64>,
}

impl Call {
    /// The covariance with the rows one after the other. The values above the diagonal are
    /// the mirror of the ones below; the step reads the ones below only.
    fn full_covariance(&self) -> Vec<f64> {
        let n = self.ambiguities.len();
        (0..n * n)
            .map(|at| {
                let (row, column) = (at / n, at % n);
                self.covariance[row.max(column)][row.min(column)]
            })
            .collect()
    }
}

/// The values of a line of numbers in the form of the 16 hex digits of the bits.
fn bits(text: &str) -> Vec<f64> {
    text.split_whitespace()
        .map(|value| f64::from_bits(u64::from_str_radix(value, 16).expect("hex")))
        .collect()
}

/// The numbers of a printed line.
fn numbers(text: &str) -> Vec<f64> {
    text.split_whitespace()
        .map(|value| value.parse().expect("number"))
        .collect()
}

fn calls() -> Vec<Call> {
    let mut calls: Vec<Call> = Vec::new();
    let text = std::fs::read_to_string(testdata("reference/lambda_rtk.txt")).expect("fixture");
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("case ") {
            calls.push(Call {
                name: name.to_string(),
                ..Call::default()
            });
            continue;
        }
        let Some(call) = calls.last_mut() else {
            continue;
        };
        if let Some(text) = line.strip_prefix("ambiguities ") {
            call.ambiguities = bits(text);
        } else if let Some(text) = line.strip_prefix("covariance ") {
            call.covariance.push(bits(text));
        } else if let Some(text) = line.strip_prefix("3 N(0)=") {
            call.float = numbers(text);
        } else if let Some(text) = line.strip_prefix("3 Qb*1000=") {
            call.diagonal = numbers(text);
        } else if let Some(text) = line.strip_prefix("3 N(1)=") {
            call.best = numbers(text);
        } else if let Some(text) = line.strip_prefix("3 N(2)=") {
            call.next = numbers(text);
        } else if let Some((_, text)) = line.split_once(" s=") {
            let norms = text.trim_end_matches(')').replace('/', " ");
            call.norms = numbers(&norms);
        }
    }
    calls
}

#[test]
fn candidates_of_real_float_solutions_equal_the_c_trace() {
    let calls = calls();
    let sizes: Vec<usize> = calls.iter().map(|c| c.ambiguities.len()).collect();
    assert_eq!(sizes, [12, 47]);
    for call in &calls {
        let n = call.ambiguities.len();
        let name = &call.name;
        assert_eq!(call.covariance.len(), n, "{name}");
        for printed in [&call.float, &call.diagonal, &call.best, &call.next] {
            assert_eq!(printed.len(), n, "{name}");
        }
        assert_eq!(call.norms.len(), 2, "{name}");

        // the input agrees with the printed values of the C program
        for (i, value) in call.ambiguities.iter().enumerate() {
            assert!(
                (value - call.float[i]).abs() <= HALF_STEP + ROUNDING,
                "{name}"
            );
            let diagonal = call.covariance[i][i] * 1000.0;
            let bound = HALF_STEP_COVARIANCE + ROUNDING;
            assert!((diagonal - call.diagonal[i]).abs() <= bound, "{name}");
        }

        let found = integer_least_squares(&call.ambiguities, &call.full_covariance(), 2)
            .expect("two candidates");
        assert_eq!(found.len(), 2, "{name}");
        for (candidate, printed) in found.iter().zip([&call.best, &call.next]) {
            assert_eq!(candidate.ambiguities.len(), n, "{name}");
            for (value, want) in candidate.ambiguities.iter().zip(printed) {
                assert!((value - value.round()).abs() < INTEGER_BOUND, "{name}");
                assert_eq!(value.round(), *want, "{name}");
            }
        }
        for (candidate, printed) in found.iter().zip(&call.norms) {
            let difference = (candidate.squared_norm - printed).abs();
            assert!(difference <= HALF_STEP + ROUNDING, "{name}: {difference}");
        }
    }
}
