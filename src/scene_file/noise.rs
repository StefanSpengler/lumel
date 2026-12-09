//! `noise NAME` blocks (above the cameras): what each drives and its
//! starting values (`control::noise_command` has the properties, `game::noise`
//! what they do). The block's lines:
//!
//! ```text
//! noise shake
//!   drives camera chase rotate   # or: object NAME PROPERTY, scene PROPERTY
//!   amount 0                     # how strong now (default 1)
//!   scale 2 2 4                  # the most it moves each number at amount 1
//!   frequency 12                 # a second (default 1)
//!   decay 0.3                    # amount's half-life (default 0: holds)
//!   seed 3                       # which noise (default 0)
//! ```

use super::values::{bad, Bad};
use super::{Notes, Placed, SceneFile};
use crate::control::command::Numbers;
use crate::control::noise_command::{NoiseTarget, NoiseValue};

/// The lines a noise block reads, in the order a saved scene writes them.
pub const KEYWORDS: [&str; 6] = ["drives", "amount", "scale", "frequency", "decay", "seed"];

/// One `noise NAME` block, as written.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFileNoise {
    pub name: String,
    pub line: usize,
    pub notes: Notes,
    pub lines: Vec<Placed<NoiseLine>>,
}

/// One line of a noise block.
#[derive(Clone, Debug, PartialEq)]
pub enum NoiseLine {
    Drives(NoiseTarget),
    Value(NoiseValue, Numbers),
    Seed(u32),
}

impl NoiseLine {
    /// A noise block's line: its keyword (lowercase) and the words after it.
    pub fn read(keyword: &str, args: &[&str]) -> Result<NoiseLine, Bad> {
        match keyword {
            "drives" => Ok(NoiseLine::Drives(NoiseTarget::read(args)?)),
            "seed" => match args {
                [n] => n
                    .parse::<u32>()
                    .map(NoiseLine::Seed)
                    .map_err(|_| bad("syntax", format!("'{n}' is not a seed"), "write a whole number like 3")),
                _ => Err(bad("syntax", "seed needs one whole number", "write it as seed N")),
            },
            word => {
                let p = NoiseValue::from_name(word).expect("only noise keywords come here");
                Ok(NoiseLine::Value(p, p.read(args, true)?))
            }
        }
    }

    pub fn keyword(&self) -> &'static str {
        match self {
            NoiseLine::Drives(_) => "drives",
            NoiseLine::Value(p, _) => p.name(),
            NoiseLine::Seed(_) => "seed",
        }
    }

    /// Its place in the order lines are saved.
    pub fn rank(&self) -> usize {
        KEYWORDS.iter().position(|k| *k == self.keyword()).unwrap_or(KEYWORDS.len())
    }

    pub fn text(&self) -> String {
        match self {
            NoiseLine::Drives(t) => format!("drives {}", t.text()),
            NoiseLine::Value(p, v) => format!("{} {}", p.name(), p.text(v)),
            NoiseLine::Seed(n) => format!("seed {n}"),
        }
    }
}

/// A noise block ready to run: what it drives, its values in [`NoiseValue::ALL`] order, its seed.
#[derive(Clone, Debug, PartialEq)]
pub struct NoiseRig {
    pub name: String,
    pub target: NoiseTarget,
    pub values: [Numbers; 4],
    pub seed: u32,
}

impl SceneFileNoise {
    /// The block with every default filled in; `None` without a drives line.
    pub fn rig(&self) -> Option<NoiseRig> {
        let target = self.lines.iter().find_map(|l| match &l.value {
            NoiseLine::Drives(t) => Some(t.clone()),
            _ => None,
        })?;
        let mut values = NoiseValue::ALL.map(NoiseValue::default_value);
        let mut seed = 0;
        for l in &self.lines {
            match &l.value {
                NoiseLine::Value(p, v) => values[*p as usize] = *v,
                NoiseLine::Seed(n) => seed = *n,
                NoiseLine::Drives(_) => {}
            }
        }
        Some(NoiseRig { name: self.name.clone(), target, values, seed })
    }
}

/// The checks on noise blocks: unique names, one drives line naming a
/// camera or object this file has. (line, problem).
pub(super) fn problems(scene_file: &SceneFile) -> Vec<(usize, Bad)> {
    let mut found = Vec::new();
    for (i, n) in scene_file.noises.iter().enumerate() {
        if let Some(first) = scene_file.noises[..i].iter().find(|o| o.name.eq_ignore_ascii_case(&n.name)) {
            let what = format!("two noise blocks are called '{}' (the other is on line {})", n.name, first.line);
            found.push((n.line, bad("duplicate_name", what, "rename one")));
        }
        let Some(target) = n.rig().map(|r| r.target) else {
            let what = format!("noise '{}' has no drives line, so it moves nothing", n.name);
            found.push((
                n.line,
                bad("syntax", what, "add drives camera NAME PROPERTY (or object NAME PROPERTY, scene PROPERTY)"),
            ));
            continue;
        };
        let line = n.lines.iter().find(|l| l.value.rank() == 0).map_or(n.line, |l| l.line);
        match &target {
            NoiseTarget::Camera(name, _) if !scene_file.cameras.iter().any(|c| c.name.eq_ignore_ascii_case(name)) => {
                let what = format!("noise '{}' drives camera '{name}', but this file has no such camera", n.name);
                found.push((line, bad("missing_camera", what, "write the name of a camera block in this file")));
            }
            NoiseTarget::Object(name, _) if !scene_file.knows(name) => {
                let what =
                    format!("noise '{}' drives object '{name}', but no object in this file has that name", n.name);
                found.push((line, bad("missing_object", what, "write the name of an object in this file")));
            }
            _ => {}
        }
    }
    found
}
