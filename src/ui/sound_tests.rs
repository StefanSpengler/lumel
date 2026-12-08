//! Sounds in UI files: cue lines, button sounds and the `play` and
//! `volume` actions read and write back, their problems, and the requests
//! the step makes for the game's sound.

use super::*;
use crate::audio::Bus;
use crate::control::{Input, Player, UiKey};
use crate::game::Game;
use crate::render::RenderSettings;

const MENU: &str = "\
lumel ui 1
sound click click.wav bus ui
sound move move.wav volume 0.5 bus ui

screen menu
  input ui
  shown
  button menu/play
    press play click
    press volume music -10
    press-sound click
    focus-sound move
  button menu/loud
    press volume master 100
    focus-sound move
";

#[test]
fn sound_lines_and_actions_read_and_write_back() {
    let (file, problems) = parse(MENU);
    assert_eq!(problems, []);
    assert_eq!(file.sounds.len(), 2);
    assert_eq!(file.to_text(), MENU);
    let play = &file.elements[1];
    assert!(play
        .props
        .iter()
        .any(|p| p.value == Prop::Press(Action::Volume { bus: Bus::Music, percent: -10, relative: true })));
}

#[test]
fn every_sound_problem_names_its_line() {
    let kinds = |text: &str| -> Vec<(usize, &str)> { parse(text).1.iter().map(|p| (p.line, p.kind)).collect() };
    assert_eq!(kinds(&MENU.replace("press play click", "press play bang")), [(9, "unknown_cue")]);
    assert_eq!(kinds(&MENU.replace("press-sound click", "press-sound bang")), [(11, "unknown_cue")]);
    // Case doesn't count, and the focus sounds now name a cue that is gone.
    let twice = [(3, "duplicate_name"), (12, "unknown_cue"), (15, "unknown_cue")];
    assert_eq!(kinds(&MENU.replace("sound move move.wav", "sound CLICK move.wav")), twice);
    assert_eq!(kinds(&MENU.replace("music -10", "music -101")), [(10, "out_of_range")]);
    assert_eq!(kinds(&MENU.replace("music -10", "drums 10")), [(10, "syntax")]);
    assert_eq!(kinds(&MENU.replace("  shown\n", "  shown\n  press-sound click\n")), [(8, "wrong_kind")]);
    assert_eq!(kinds(&format!("{MENU}sound late a.wav\n")), [(16, "unknown_property")]);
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
    assert_eq!(got, [(2, "broken_sound"), (3, "missing_sound")]);
}

#[test]
fn pressing_and_focusing_ask_for_their_sounds() {
    let ui = Ui::build(&[("a.ui".into(), parse("lumel ui 1\nscreen hud\n").0), ("m.ui".into(), parse(MENU).0)]);
    let mut state = UiState::start(&ui);
    let scene_file = crate::scene_file::parse("lumel scene 1\nobject a\n  shape box\n").0;
    let mut game = Game::from_scene_file(&scene_file, std::path::Path::new(".")).unwrap();
    let mut player = Player::new(scene_file.start_camera(), 0.0, false);
    let mut step = |key| {
        let input = Input::default().press_ui(key);
        advance(&ui, &mut state, &mut player, &mut game, &input, &mut RenderSettings::default()).requests
    };
    let sound = |cue: &str| Request::Sound { file: 1, cue: cue.into() };
    let volume = |bus, percent, relative| Request::Volume { bus, percent, relative };
    assert_eq!(step(UiKey::Accept), [sound("click"), sound("click"), volume(Bus::Music, -10, true)]);
    assert_eq!(step(UiKey::Down), [sound("move")]);
    assert_eq!(step(UiKey::Accept), [volume(Bus::Master, 100, false)]);
}
