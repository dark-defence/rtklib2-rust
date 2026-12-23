//! The solution files that are open. It has no drawing code.

use crate::layers::kind_name;
use crate::track::SolutionKind;

#[cfg(test)]
pub(crate) mod tests;

/// The share of each kind that has a point, largest first, in whole percent.
fn shares(counts: [usize; SolutionKind::ALL.len()]) -> String {
    let total: usize = counts.iter().sum();
    let mut kinds: Vec<(SolutionKind, usize)> = SolutionKind::ALL
        .into_iter()
        .zip(counts)
        .filter(|&(_, count)| count > 0)
        .collect();
    kinds.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    let texts: Vec<String> = kinds
        .into_iter()
        .map(|(kind, count)| {
            let percent = count as f64 * 100.0 / total as f64;
            let percent = if percent < 1.0 {
                "< 1".to_owned()
            } else {
                format!("{percent:.0}")
            };
            format!("{} {percent} %", kind_name(kind))
        })
        .collect();
    texts.join(", ")
}
