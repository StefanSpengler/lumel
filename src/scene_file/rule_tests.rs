//! Tests for rule lines: every form reads and writes back, and every problem.

use super::*;

/// A scene with every rule line, saved in the fixed order.
const RULES: &str = "\
lumel scene 1
timer drop 1.5 repeat
timer once 2
on start attach lamp to cart
on timer drop spawn crate at 0 5 -2.5
on timer once emit open
on event open set object door turn 0 90 0 0.5 in

object cart
  shape box
  on touched set object self at 0 1 -3.25 2 in-out
  on touched set object Red Door color 1 0 0
  on left set object self visible off
  on finished at set object self spin 0 1 0
  on finished stop door

object door
  shape box
  on collected destroy self
  on destroyed spawn crate at self
  on spawned detach other
  on event open destroy cart
  on start start door

object Red Door
  shape box
  on touched add object self turn 0 15 0
  on touched set object Red Door solid off

object crate
  shape box
  template
  on spawned set object self size 0.5 1 2 0.25 out

object lamp
  shape ball
";

#[test]
fn every_rule_line_reads_and_writes_back_the_same_bytes() {
    let (scene_file, problems) = parse(RULES);
    assert!(problems.iter().all(|p| !p.error), "{problems:?}");
    assert_eq!(scene_file.to_text(), RULES);
    assert_eq!((scene_file.timers.len(), scene_file.rules.len()), (2, 4));
    assert_eq!(scene_file.timers[0].value.steps(), 90);
    let cart = scene_file.find("cart").unwrap();
    let Property::On(rule) = &cart.properties[1].value else { panic!("an on line") };
    assert_eq!(rule.when, When::Touched);
    use crate::control::command::{Command, Ease, ObjectValue, Value};
    let Command::SetObject { name, prop, value, seconds, ease } = &rule.command else { panic!("a set") };
    assert_eq!((name.as_str(), *prop), ("self", ObjectValue::At));
    assert_eq!(*value, Value::numbers(&[0.0, 1.0, -3.25]));
    assert_eq!((*seconds, *ease), (2.0, Ease::InOut));
    let Property::On(named) = &cart.properties[2].value else { panic!("an on line") };
    assert!(matches!(&named.command, Command::SetObject { name, .. } if name == "Red Door"));
}

#[test]
fn rule_words_ignore_case_and_names_end_at_the_property() {
    let text = "lumel scene 1\nobject Big Door\n  shape box\n  ON TOUCHED SET OBJECT big door AT 1 2 3 0.5 IN-OUT\n";
    let (scene_file, problems) = parse(text);
    assert_eq!(problems, []);
    let rule = scene_file.objects[0].get(|p| if let Property::On(r) = p { Some(r.clone()) } else { None }).unwrap();
    assert_eq!(rule.to_string(), "touched set object big door at 1 2 3 0.5 in-out");
    // A name ends at the first property word: "my at home" reads as "my", then at with "home".
    let text = "lumel scene 1\nobject my at home\n  shape box\n  on touched set object my at home 1 2 3\n";
    let problems = parse(text).1;
    assert!(problems.iter().any(|p| p.line == 4 && p.error && p.fix.contains("at X Y Z")), "{problems:?}");
}

#[test]
fn every_rule_problem_names_its_line_kind_and_fix() {
    let cases: &[(&str, &str, &str)] = &[
        ("on touched set object door position 1 2 3", "unknown_property", "did you mean at?"),
        ("on touched set object door colour 1 0 0", "unknown_property", "did you mean color?"),
        ("on touched set object door color 2 0 0", "out_of_range", "color R G B"),
        ("on touched set object door at 1 2", "syntax", "at X Y Z"),
        ("on touched set object door visible off 2", "syntax", "drop the seconds"),
        ("on touched set object door name x", "syntax", "set one of"),
        ("on touched set object door at 1 2 3 1 bouncy", "syntax", "linear, in, out or in-out"),
        ("on touched set object door at 1 2 3 9999", "out_of_range", "0 to 600"),
        ("on touched set light door at 1 2 3", "syntax", "camera|object NAME"),
        ("on touched jump door", "syntax", "set, add, play-track"),
        ("on touched use-camera nowhere", "missing_camera", "camera line"),
        ("on touched set object self at 1 2 3 1", "", ""),
        ("on touched", "syntax", "after the event"),
        ("on hovered destroy door", "syntax", "touched, left"),
        ("on finished colour destroy door", "unknown_property", "did you mean color?"),
        ("on touched attach door", "syntax", "attach NAME to PARENT"),
        ("on touched spawn at 1 2 3", "syntax", "spawn TEMPLATE"),
        ("on touched destroy ghost", "missing_object", "name of an object"),
        ("on timer nope destroy door", "missing_timer", "timer nope SECONDS"),
        ("on touched destroy other", "syntax", "on spawned"),
        ("on touched emit two words", "syntax", "emit EVENT"),
    ];
    for (line, kind, fix) in cases {
        let text = format!("lumel scene 1\nobject door\n  shape box\nobject thing\n  shape box\n  {line}\n");
        let problems = parse(&text).1;
        if kind.is_empty() {
            assert!(problems.is_empty(), "{line}: {problems:?}");
            continue;
        }
        let p = problems.iter().find(|p| p.line == 6 && p.error).unwrap_or_else(|| panic!("{line}: {problems:?}"));
        assert_eq!(p.kind, *kind, "{line}: {p:?}");
        assert!(p.fix.contains(fix) || p.what.contains(fix), "{line}: {p:?}");
    }
    let file: &[(&str, &str, bool)] = &[
        ("timer drop 0", "out_of_range", true),
        ("timer drop", "syntax", true),
        ("timer drop 1\ntimer DROP 2", "duplicate_name", true),
        ("on start destroy self", "syntax", true),
        ("on touched destroy door", "syntax", true),
        ("timer lonely 1", "unused_timer", false),
        ("bind e destroy self", "syntax", true),
        ("bind e destroy ghost", "missing_object", true),
        ("bind wheel add object door at 0 0.1 0", "", false),
    ];
    for (lines, kind, error) in file {
        let text = format!("lumel scene 1\n{lines}\nobject door\n  shape box\n");
        let problems = parse(&text).1;
        if kind.is_empty() {
            assert!(problems.is_empty(), "{lines}: {problems:?}");
            continue;
        }
        assert!(problems.iter().any(|p| p.kind == *kind && p.error == *error), "{lines}: {problems:?}");
    }
    let late = parse("lumel scene 1\nobject door\n  shape box\ntimer t 1\n").1;
    assert!(late.iter().any(|p| p.what.contains("before the first object")), "{late:?}");
}

#[test]
fn a_template_a_spawn_copies_is_used_and_one_shared_with_a_spawner_is_warned() {
    let text = "lumel scene 1\nobject crate\n  shape box\n  template\nobject maker\n  on touched spawn crate\n";
    assert!(parse(text).1.iter().all(|p| p.kind != "unused_template"), "{:?}", parse(text).1);
    let shared = format!("{text}object spawner\n  spawner 1 2 crate\n");
    assert!(parse(&shared).1.iter().any(|p| p.kind == "shared_template" && !p.error), "{:?}", parse(&shared).1);
    // A binding's spawn shares it too.
    let text = "lumel scene 1\nbind e spawn crate\nobject crate\n  shape box\n  template\nobject spawner\n  spawner 1 2 crate\n";
    let problems = parse(text).1;
    assert_eq!(problems.iter().filter(|p| p.kind == "shared_template").count(), 1, "{problems:?}");
}

#[test]
fn rules_change_the_fingerprint_but_their_comments_do_not() {
    let dir = std::path::Path::new(".");
    let base = parse(RULES).0.fingerprint(dir);
    let commented = parse(&RULES.replace("timer once 2", "timer once 2  # later")).0.fingerprint(dir);
    let changed = parse(&RULES.replace("timer once 2", "timer once 3")).0.fingerprint(dir);
    assert_eq!(base, commented);
    assert_ne!(base, changed);
}
