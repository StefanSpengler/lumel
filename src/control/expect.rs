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
//! expect on-ground      the walking body stands on something
//! expect in-air         the walking body stands on nothing (or the player flies)
//! expect near NAME R    the eyes are within R metres of NAME itself (what the
//!                       walking body collides with, or its turned box)
//! expect standing-on NAME   the walking body stands on NAME
//! ```

/// One thing a script expects.
#[derive(Clone, Debug, PartialEq)]
pub enum Expect {
    Score(u32),
    Gone(String),
    Exists(String),
    AtStart,
    OnGround,
    InAir,
    Near(String, f32),
    StandingOn(String),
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
            Expect::OnGround => write!(f, "expect on-ground"),
            Expect::InAir => write!(f, "expect in-air"),
            Expect::Near(name, r) => write!(f, "expect near {name} {r}"),
            Expect::StandingOn(name) => write!(f, "expect standing-on {name}"),
        }
    }
}

impl Expect {
    /// The words after `expect`.
    pub fn parse(args: &[&str]) -> Result<Expect, String> {
        let usage = "expect needs score N, gone NAME, exists NAME, at-start, on-ground, in-air, near NAME R \
                     or standing-on NAME";
        let Some((what, rest)) = args.split_first() else { return Err(usage.into()) };
        Ok(match (what.to_ascii_lowercase().as_str(), rest) {
            ("score", [n]) => {
                Expect::Score(n.parse().map_err(|_| format!("expect score needs a whole number, got '{n}'"))?)
            }
            ("gone", name) if !name.is_empty() => Expect::Gone(name.join(" ")),
            ("exists", name) if !name.is_empty() => Expect::Exists(name.join(" ")),
            ("at-start", []) => Expect::AtStart,
            ("on-ground", []) => Expect::OnGround,
            ("in-air", []) => Expect::InAir,
            ("near", [name @ .., r]) if !name.is_empty() => {
                let r: f32 = r
                    .parse()
                    .ok()
                    .filter(|r: &f32| r.is_finite() && *r >= 0.0)
                    .ok_or_else(|| format!("expect near needs a distance in metres last, got '{r}'"))?;
                Expect::Near(name.join(" "), r)
            }
            ("standing-on", name) if !name.is_empty() => Expect::StandingOn(name.join(" ")),
            _ => return Err(format!("{usage}, got 'expect {}'", args.join(" "))),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_every_kind() {
        for text in [
            "expect score 3",
            "expect gone coin 1",
            "expect exists door",
            "expect at-start",
            "expect on-ground",
            "expect in-air",
            "expect near red door 1.5",
            "expect standing-on moving platform",
        ] {
            let words: Vec<&str> = text.split_whitespace().skip(1).collect();
            assert_eq!(Expect::parse(&words).unwrap().to_string(), text);
        }
        for (bad, wanted) in [
            (&["score", "x"][..], "whole number"),
            (&["gone"], "gone NAME"),
            (&[], "score N"),
            (&["near", "door"], "near NAME R"),
            (&["near", "door", "-1"], "distance in metres"),
            (&["standing-on"], "standing-on NAME"),
        ] {
            assert!(Expect::parse(bad).unwrap_err().contains(wanted), "{bad:?}");
        }
    }
}
