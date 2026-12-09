//! Every name an object has had since the start, any case, for `expect
//! gone` (a name no object ever had is a typo) and for naming spawned pieces
//! (`door@N`, the first N never used). Exact, yet bounded for a game that
//! spawns for hours: a name ending in a number after `#` or `@` (a copy's
//! "coin #12", a piece's "door@3", its part's "door@3.panel") is kept as its
//! shape ("coin #*") with the numbers it had as runs ("1 to 4000"), and
//! copies are numbered one after another, so a spawner adds no memory.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub struct Names {
    /// Names with no number, lowercase.
    plain: HashSet<String>,
    /// Shape (the last number as `*`) -> the numbers it had, as sorted runs.
    numbered: HashMap<String, Vec<(u64, u64)>>,
}

impl Names {
    pub fn add(&mut self, name: &str) {
        match split(name) {
            None => {
                let name = name.to_ascii_lowercase();
                if !self.plain.contains(&name) {
                    self.plain.insert(name);
                }
            }
            Some((shape, n)) => add_number(self.numbered.entry(shape).or_default(), n),
        }
    }

    pub fn had(&self, name: &str) -> bool {
        match split(name) {
            None => self.plain.contains(&name.to_ascii_lowercase()),
            Some((shape, n)) => {
                self.numbered.get(&shape).is_some_and(|runs| runs.iter().any(|&(a, b)| a <= n && n <= b))
            }
        }
    }
}

impl FromIterator<String> for Names {
    fn from_iter<I: IntoIterator<Item = String>>(names: I) -> Names {
        let mut out = Names::default();
        for name in names {
            out.add(&name);
        }
        out
    }
}

/// `name` lowercase with its last number after `#` or `@` as `*`, and that number.
fn split(name: &str) -> Option<(String, u64)> {
    let lower = name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut end = bytes.len();
    while end > 0 {
        let start = (0..end).rev().take_while(|&i| bytes[i].is_ascii_digit()).last();
        if let Some(start) = start.filter(|&s| s > 0 && matches!(bytes[s - 1], b'#' | b'@')) {
            let n = lower[start..end].parse().ok()?;
            return Some((format!("{}*{}", &lower[..start], &lower[end..]), n));
        }
        end -= 1;
    }
    None
}

/// Adds `n` to sorted, separate runs, joining neighbours.
fn add_number(runs: &mut Vec<(u64, u64)>, n: u64) {
    let i = runs.partition_point(|&(_, b)| b.saturating_add(1) < n);
    match runs.get_mut(i) {
        Some((a, b)) if *a <= n && n <= *b => return,
        Some((a, _)) if *a == n + 1 => *a = n,
        Some((_, b)) if *b + 1 == n => *b = n,
        _ => runs.insert(i, (n, n)),
    }
    // A run that grew may now touch the next one.
    if i + 1 < runs.len() && runs[i].1 + 1 >= runs[i + 1].0 {
        runs[i].1 = runs[i + 1].1;
        runs.remove(i + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_kept_exactly_as_runs() {
        let mut names: Names = ["Door@2".to_string(), "box 2".into(), "a#b".into()].into_iter().collect();
        for i in 1..=5000 {
            names.add(&format!("Coin #{i}"));
        }
        assert!(names.had("coin #1") && names.had("COIN #5000") && !names.had("coin #5001"));
        assert_eq!(names.numbered["coin #*"], [(1, 5000)], "one run for 5000 copies");
        assert!(names.had("door@2") && !names.had("door@1") && !names.had("door@3"), "written names stay exact");
        assert!(names.had("box 2") && !names.had("box 3") && names.had("A#B"));
        names.add("door@3.panel");
        assert!(names.had("door@3.panel") && !names.had("door@2.panel") && !names.had("door@3"));
        names.add("door@3.panel #10");
        assert!(names.had("door@3.panel #10") && !names.had("door@3.panel #9"));
    }

    #[test]
    fn runs_join_from_either_side() {
        let mut runs = Vec::new();
        for n in [5, 7, 1, 6, 3, 2, 4] {
            add_number(&mut runs, n);
        }
        assert_eq!(runs, [(1, 7)]);
    }
}
