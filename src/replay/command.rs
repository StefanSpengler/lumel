//! The `replay` command itself: run to the frame asked for (checking hashes,
//! a twin run with `--twice`, a check's kept state and pictures), look
//! there, write back what `--accept` keeps, print one JSON line.

use super::{changed, changed_json, control, fields_json, kept, look, text, FirstDiff, Fresh, Replayer, Start, ENGINE};
use crate::cli::Cli;
use crate::json::JsonLine;
use crate::ui_run::Session;
use lumel::control::script::Script;
use lumel::game::Game;

/// Changed fields a `--twice` line lists at most.
const MOST_FIELDS: usize = 20;

/// `lumel replay`: see the module doc and [`super::HELP`].
pub fn run(
    cli: &Cli,
    path: &str,
    script: &Script,
    first: (Game, Session),
    start: Start,
    fresh: &mut Fresh,
) -> Result<(), String> {
    let r = &cli.replay;
    let mut script = script.clone();
    script.check |= r.make_check;
    if r.control {
        return control::run(cli, Replayer::new(&script, first, start, fresh)?);
    }
    let accept = r.accept || r.make_check;
    let end = script.steps.len();
    let target = r.at.unwrap_or(end).min(end);
    let mut kept = match (script.check, accept) {
        (true, false) => Some(kept::Check::compare(path, end)?),
        (true, true) => Some(kept::Check::keep(end)),
        _ => None,
    };
    let mut replayer = Replayer::new(&script, first, start, fresh)?;
    let mut twin = if r.twice { Some(replayer.twin()?) } else { None };
    let mut twice: Option<FirstDiff> = None;
    if let Some(k) = &mut kept {
        k.look(&replayer.run)?;
    }
    while replayer.run.frame < target && replayer.step()? {
        if let Some(t) = &mut twin {
            t.step(&script)?;
            if twice.is_none() && t.hash() != replayer.run.hash() {
                twice = Some((t.frame, changed(&replayer.run.fields(), &t.fields())));
            }
        }
        if let Some(k) = &mut kept {
            k.look(&replayer.run)?;
        }
    }
    let run = &replayer.run;
    let mut line = JsonLine::start()
        .str("command", "replay")
        .str("script", path)
        .int("frames", end)
        .int("at", run.frame)
        .opt_str("engine", script.engine.as_deref())
        .str("engine_now", ENGINE)
        .int("hashes", script.hashes.len())
        .int("checked", replayer.checked())
        .str("hash", &format!("{:08x}", run.hash()));
    line = match replayer.drift.filter(|_| !accept) {
        Some(d) => line.raw(
            "drift",
            &JsonLine::start()
                .int("frame", d.frame)
                .str("recorded", &format!("{:08x}", d.recorded))
                .str("now", &format!("{:08x}", d.now))
                .finish(),
        ),
        None => line.null("drift"),
    };
    if r.twice {
        line = match &twice {
            Some((frame, fields)) => line.raw(
                "twice",
                &JsonLine::start().int("frame", *frame).raw("fields", &changed_json(fields, MOST_FIELDS)).finish(),
            ),
            None => line.null("twice"),
        };
    }
    if r.state {
        line = line.raw("state", &fields_json(&run.fields()));
    }
    if let Some(shot) = &r.shot {
        look::shot(cli, run, shot)?;
        line = line.str("shot", shot);
    }
    if r.inspect {
        line = line.raw("inspect", &look::inspect(cli, run));
    }
    let mut failed = Vec::new();
    if let Some(k) = kept {
        let (json, differs) = k.finish(path)?;
        line = line.raw("check", &json);
        failed.extend(differs);
    }
    let (drift, hashes) = (replayer.drift, std::mem::take(&mut replayer.hashes));
    drop(replayer);
    let recorded_by = script.engine.clone();
    if accept {
        script.hashes = hashes;
        script.engine = Some(ENGINE.to_string());
        text::write_back(path, &script)?;
    }
    println!("{}", line.bool("accepted", accept).finish());
    if let Some(by) = recorded_by.filter(|by| by != ENGINE && !accept) {
        eprintln!("warning: {path} was recorded by lumel {by}, this is {ENGINE}");
    }
    // (A check says it with its fields.)
    if let Some(d) = drift.filter(|_| !accept && !script.check) {
        failed.push(format!(
            "the state differs from the recording from frame {} on (look there: lumel replay {path} --at {} \
             --state --shot frame.png; find what isn't the same every run: --twice)",
            d.frame, d.frame
        ));
    }
    if let Some((frame, _)) = twice {
        failed
            .push(format!("two runs of the same steps differ from frame {frame} on (the fields are in the JSON line)"));
    }
    match failed.is_empty() {
        true => Ok(()),
        false => Err(format!("{path}: {}", failed.join("; "))),
    }
}
