//! Sounds in UI files: cue and bus lines, buttons that run `play-sound`
//! and `set bus` / `add bus` like any command, their problems, the retired
//! one-off lines naming their new form, and the commands the step asks for.

use super::*;
use crate::control::command::Command;
use crate::control::{Input, Player, UiKey};
use crate::game::Game;
use crate::render::RenderSettings;

const MENU: &str = "\
lumel ui 1
bus menu ui volume 0.8
sound click click.wav bus menu
sound move move.wav volume 0.5 bus ui

screen menu
  input ui
  shown
  button menu/play
    press play-sound click
    press add bus music volume -0.1
    on focus play-sound move
  button menu/loud
    press set bus master volume 1
    on focus play-sound move pitch 1.2
";

#[test]
fn sound_lines_and_actions_read_and_write_back() {
    let (file, problems) = parse(MENU);
    assert_eq!(problems, []);
    assert_eq!((file.sounds.len(), file.buses.len()), (2, 1));
    assert_eq!(file.to_text(), MENU);
    let play = &file.elements[1];
    let add = Command::parse_line("add bus music volume -0.1").unwrap();
    assert!(play.props.iter().any(|p| p.value == Prop::Press(Action::Do(add.clone()))));
}

#[test]
fn every_sound_problem_names_its_line() {
    let kinds = |text: &str| -> Vec<(usize, &str)> { parse(text).1.iter().map(|p| (p.line, p.kind)).collect() };
    assert_eq!(kinds(&MENU.replace("press play-sound click", "press play-sound bang")), [(10, "unknown_cue")]);
    // Case doesn't count, and the focus sounds now name a cue that is gone.
    let twice = [(4, "duplicate_name"), (12, "unknown_cue"), (15, "unknown_cue")];
    assert_eq!(kinds(&MENU.replace("sound move move.wav", "sound CLICK move.wav")), twice);
    assert_eq!(kinds(&MENU.replace("volume -0.1", "volume -1.5")), [(11, "out_of_range")]);
    assert_eq!(kinds(&MENU.replace("bus menu\n", "bus menus\n")), [(3, "unknown_bus")]);
    assert_eq!(kinds(&MENU.replace("bus menu ui", "bus menu radio")), [(2, "unknown_bus")]);
    assert_eq!(kinds(&format!("{MENU}sound late a.wav\n")), [(16, "unknown_property")]);
}

#[test]
fn the_retired_sound_lines_name_the_line_that_replaces_them() {
    let problem = |old: &str, new: &str| {
        let (_, problems) = parse(&MENU.replace("press play-sound click", old));
        assert_eq!(problems.len(), 1, "{old}: {problems:?}");
        assert_eq!(problems[0].kind, "retired", "{old}");
        assert!(problems[0].fix.contains(new), "{old}: {}", problems[0].fix);
    };
    problem("press-sound click", "press play-sound click");
    problem("focus-sound click", "on focus play-sound click");
    problem("press play click", "play-sound click");
    problem("press volume music -10", "add bus music volume -0.1");
    problem("press volume music 80", "set bus music volume 0.8");
}

#[test]
fn sound_files_must_be_there_and_read() {
    let dir = std::env::temp_dir().join(format!("lumel-ui-sound-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("click.wav"), b"RIFF nonsense").unwrap();
    std::fs::write(dir.join("m.ui"), MENU).unwrap();
    let (_, problems) = read(dir.join("m.ui").to_str().unwrap()).unwrap();
    let got: Vec<_> = problems.iter().map(|p| (p.line, p.kind)).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(got, [(3, "broken_sound"), (4, "missing_sound")]);
}

#[test]
fn pressing_and_focusing_run_their_sound_commands_in_order() {
    let ui = Ui::build(&[("a.ui".into(), parse("lumel ui 1\nscreen hud\n").0), ("m.ui".into(), parse(MENU).0)]);
    let mut state = UiState::start(&ui);
    let scene_file = crate::scene_file::parse("lumel scene 1\nobject a\n  shape box\n").0;
    let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    let mut step = |key| {
        let input = Input::default().press_ui(key);
        let requests =
            advance(&ui, &mut state, &mut player, &mut game, &input, &mut RenderSettings::default()).requests;
        requests
            .iter()
            .map(|r| if let Request::Command(c) = r { c.to_string() } else { format!("{r:?}") })
            .collect::<Vec<_>>()
    };
    assert_eq!(step(UiKey::Accept), ["play-sound click", "add bus music volume -0.1"]);
    assert_eq!(step(UiKey::Down), ["play-sound move pitch 1.2"]);
    assert_eq!(step(UiKey::Accept), ["set bus master volume 1"]);
}
