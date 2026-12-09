//! A run file's `expect` lines (`run.rs`): each checks the studio now and
//! says what it found when it doesn't hold.

use super::Studio;

/// One `expect` line's words after `expect`: `Err` says what was found instead.
pub fn expect(s: &Studio, w: &[String]) -> Result<(), String> {
    let what = w.first().map_or("", |x| x.as_str());
    let arg = |i: usize| w.get(i).map_or("", |x| x.as_str());
    let laid = || s.laid();
    let node = |p: &str| s.ui.find(p).ok_or(format!("no UI element '{p}'"));
    match what {
        "selected" => {
            let want: Vec<&str> =
                if arg(1) == "none" { Vec::new() } else { w[1..].iter().map(String::as_str).collect() };
            let mut got = s.selected.clone();
            got.sort();
            let mut sorted = want.clone();
            sorted.sort();
            (got == sorted).then_some(()).ok_or(format!("selected {:?}, not {want:?}", s.selected))
        }
        "mode" => {
            let now = match &s.playing {
                None => "edit",
                Some(p) if p.paused => "paused",
                Some(_) => "play",
            };
            (now == arg(1)).then_some(()).ok_or(format!("mode is {now}"))
        }
        "line" => {
            let got = s.doc.line(arg(1), arg(2)).unwrap_or_default();
            (got == arg(3)).then_some(()).ok_or(format!("'{}' {} is '{got}'", arg(1), arg(2)))
        }
        "saved" | "unsaved" => (s.doc.dirty() == (what == "unsaved")).then_some(()).ok_or(format!("not {what}")),
        "file" => {
            let text = std::fs::read_to_string(&s.doc.save_to).unwrap_or_default();
            text.contains(arg(1)).then_some(()).ok_or(format!("{} doesn't hold '{}'", s.doc.save_to, arg(1)))
        }
        "visible" | "hidden" => {
            let shown = laid()[node(arg(1))?].visible;
            (shown == (what == "visible")).then_some(()).ok_or(format!("{} is not {what}", arg(1)))
        }
        "text" => {
            let got = laid()[node(arg(1))?].text.clone().unwrap_or_default();
            (got == arg(2)).then_some(()).ok_or(format!("{} says '{got}'", arg(1)))
        }
        "focus" => {
            let n = node(arg(1))?;
            let got = s.state.focus.get(s.ui.nodes[n].screen).copied().flatten();
            let name = got.map_or("nothing".to_string(), |f| s.ui.nodes[f].path.clone());
            (got == Some(n)).then_some(()).ok_or(format!("the focus is on {name}"))
        }
        "value" => {
            let values = lumel::ui::Values::of(&s.store);
            let got = lumel::ui::field::value_text(&values, arg(1));
            (got == arg(2)).then_some(()).ok_or(format!("{} is '{got}'", arg(1)))
        }
        "output" => s
            .output
            .iter()
            .any(|l| l.text.contains(arg(1)))
            .then_some(())
            .ok_or(format!("no output line holds '{}'", arg(1))),
        _ => Err(format!("'expect {what}' is not a studio expect")),
    }
}
