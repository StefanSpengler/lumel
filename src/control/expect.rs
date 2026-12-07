//! `expect` lines in input scripts: what must be true of the world at that
//! point of the run (after the frames above the line). `play` checks them
//! and fails naming the step; this module only reads and writes them.
//!
//! ```text
//! expect score N        the score is N
//! expect gone NAME      an object called NAME was in the world and is no longer
//!                       alive (collected or removed); a name no object ever had fails
//! expect exists NAME    an object called NAME is alive
//! expect at-start       the camera is at the level's start (after a kill, say)
//! ```

/// One thing a script expects.
#[derive(Clone, Debug, PartialEq)]
pub enum Expect {
    Score(u32),
    Gone(String),
    Exists(String),
    AtStart,
}

/// An [`Expect`] and the step it is checked at (0 = before the first frame).
#[derive(Clone, Debug, PartialEq)]
pub struct Expectation {
    pub step: usize,
    pub check: Expect,
}

impl std::fmt::Display for Expect {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Expect::Score(n) => write!(f, "expect score {n}"),
            Expect::Gone(name) => write!(f, "expect gone {name}"),
            Expect::Exists(name) => write!(f, "expect exists {name}"),
            Expect::AtStart => write!(f, "expect at-start"),
        }
    }
}

impl Expect {
    /// The words after `expect`.
    pub fn parse(args: &[&str]) -> Result<Expect, String> {
        let usage = "expect needs score N, gone NAME, exists NAME or at-start";
        let Some((what, rest)) = args.split_first() else { return Err(usage.into()) };
        Ok(match (what.to_ascii_lowercase().as_str(), rest) {
            ("score", [n]) => {
                Expect::Score(n.parse().map_err(|_| format!("expect score needs a whole number, got '{n}'"))?)
            }
            ("gone", name) if !name.is_empty() => Expect::Gone(name.join(" ")),
            ("exists", name) if !name.is_empty() => Expect::Exists(name.join(" ")),
            ("at-start", []) => Expect::AtStart,
            _ => return Err(format!("{usage}, got 'expect {}'", args.join(" "))),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_every_kind() {
        for text in ["expect score 3", "expect gone coin 1", "expect exists door", "expect at-start"] {
            let words: Vec<&str> = text.split_whitespace().skip(1).collect();
            assert_eq!(Expect::parse(&words).unwrap().to_string(), text);
        }
        for (bad, wanted) in [(&["score", "x"][..], "whole number"), (&["gone"], "gone NAME"), (&[], "score N")] {
            assert!(Expect::parse(bad).unwrap_err().contains(wanted), "{bad:?}");
        }
    }
}
