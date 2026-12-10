//! `replay --control`: pause and step a replay from standard input, one
//! command a line, one JSON line back for each (`lumel help replay` lists
//! them). The replay waits between commands, so an agent or a person in a
//! terminal steps through it frame by frame, jumps, and looks.

use super::{fields_json, look, Replayer};
use crate::cli::Cli;
use crate::json::JsonLine;
use std::io::BufRead;

/// Runs commands from standard input until `quit` or its end.
pub fn run(cli: &Cli, mut replayer: Replayer) -> Result<(), String> {
    let stdin = std::io::stdin();
    let mut lines = stdin.lock().lines();
    while let Some(line) = lines.next().transpose().map_err(|e| format!("can't read standard input: {e}"))? {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first() == Some(&"quit") {
            break;
        }
        let answer = match command(cli, &mut replayer, &words) {
            Ok(Some(line)) => line,
            Ok(None) => continue,
            Err(e) => JsonLine::start().str("command", words.join(" ").as_str()).str("error", &e).finish(),
        };
        println!("{answer}");
    }
    Ok(())
}

/// One command's answer (`None` for an empty line).
fn command(cli: &Cli, replayer: &mut Replayer, words: &[&str]) -> Result<Option<String>, String> {
    let count = |w: Option<&&str>, default: usize| match w {
        None => Ok(default),
        Some(n) => n.parse::<usize>().map_err(|_| format!("needs a whole number of frames, got '{n}'")),
    };
    let Some(&word) = words.first() else { return Ok(None) };
    let now = replayer.run.frame;
    let mut line = JsonLine::start().str("command", word);
    match word {
        "frame" => replayer.goto(count(words.get(1), now)?)?,
        "step" => replayer.goto(now + count(words.get(1), 1)?)?,
        "back" => replayer.goto(now.saturating_sub(count(words.get(1), 1)?))?,
        "hash" => {}
        // The process's memory and handles now (a leak check runs rounds of jumps and reads this).
        "memory" => line = crate::headless::memory_fields(line),
        "state" => line = line.raw("state", &fields_json(&replayer.run.fields())),
        "inspect" => line = line.raw("inspect", &look::inspect(cli, &replayer.run)),
        "shot" => {
            let file = words.get(1).ok_or("shot needs FILE.png")?;
            look::shot(cli, &replayer.run, file)?;
            line = line.str("shot", file);
        }
        other => {
            return Err(format!(
                "unknown command '{other}' (frame N, step [K], back [K], shot FILE.png, state, inspect, hash, memory, \
                 quit)"
            ))
        }
    }
    let run = &replayer.run;
    line = line.int("frame", run.frame).int("frames", replayer.script.steps.len());
    line = line.str("hash", &format!("{:08x}", run.hash()));
    line = match replayer.drift {
        Some(d) => line.raw("drift", &JsonLine::start().int("frame", d.frame).finish()),
        None => line.null("drift"),
    };
    Ok(Some(line.finish()))
}
