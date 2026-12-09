//! The running UI inside the fixed step: which screens are shown (a stack,
//! the top one last), where focus is on each, the pause and the text size.
//! [`advance`] is the one step for the window, `play` and replays: the UI
//! takes this step's keys first, then the game steps with what is left
//! (nothing while a shown screen pauses it). It reads no clock and draws
//! nothing, so a recording replays exactly; the window's layout size is part
//! of the state ([`UiState::size`]) because focus by direction and the mouse
//! use the layout.
//!
//! Routing: the input screen is the top shown screen with `input ui` or
//! `input both`. It gets the arrow keys (focus by direction: a button's
//! neighbour line, else the nearest button whose middle lies that way, the
//! sideways distance counting twice), Enter (press) and the mouse (hover
//! focuses, a click presses). With `input ui` the game gets no keys at all
//! (no movement, mouse turns or toggles); with `both` only the arrow keys
//! stop there. A held key the UI took stays away from the game until it is
//! let go ([`UiState::taken`]).
//! Escape goes to the top shown screen with a `back` line or an input
//! screen, and runs its `back` action (default: hide that screen).

use super::build::Ui;
use super::layout::{layout, Values};
use super::{Action, InputMode, Side, TEXT_SIZES};
use crate::control::{Input, Key, Player, UiKey};
use crate::game::{self, Event, Game};
use crate::render::RenderSettings;
use std::path::PathBuf;

/// What a UI's state is between steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiState {
    /// Shown screens by number, the top one last.
    pub stack: Vec<usize>,
    /// The focused button of each screen (by node), while it is shown.
    pub focus: Vec<Option<usize>>,
    /// Paused by a `pause` action (screens with `pause on` pause too while shown).
    pub paused: bool,
    /// Text size in percent (100 to 200).
    pub text_size: u16,
    /// The UI scale setting in percent (50 to 300): every screen's sizes times it.
    pub ui_scale: u16,
    /// The screen's dots per inch (96 is the system's 100%): `scale dpi` screens follow it.
    pub dpi: u16,
    /// The picture size focus and the mouse lay the screens out at.
    pub size: (usize, usize),
    /// Held keys the UI took (one bit per [`Key`]): the game doesn't get them
    /// until they are let go.
    pub taken: u16,
    /// Where the mouse is, the deepest element under it, and the element the
    /// left button went down on (where, and whether it has moved since).
    pub pointer: Option<[i16; 2]>,
    pub under: Option<usize>,
    /// Steps the mouse has rested over `under` without a click (a `tip` shows after `tips::DELAY`).
    pub resting: u32,
    pub down: Option<(usize, [i16; 2], bool)>,
    /// The UI's own steps (they go on while the game is paused): transitions count them.
    pub steps: u64,
    /// Transitions under way (`live.rs`).
    pub blends: Vec<super::live::Blend>,
    /// How far each scrolled element is scrolled, in whole 1920x1080 pixels (node, pixels).
    pub scroll: Vec<(usize, i32)>,
    /// The text field being edited, with its edit copy (`field.rs`).
    pub fields: Vec<(usize, super::field::Field)>,
    /// Characters and edit keys typed for the next step (the window and play
    /// scripts fill it; the step takes it).
    pub typed: String,
    /// The screen keys go to when several that take keys are shown side by side: the one last
    /// shown or clicked (else the top one).
    pub keys: Option<usize>,
    /// The element the last click's `on double-click` line would run on, and the step it came.
    pub last_click: Option<(usize, u64)>,
    /// Lines scripts set on elements (`set_ui`): the node, the keyword, its
    /// words and a label's text, put over the element's own lines (`live.rs`).
    pub lines: Vec<(usize, String, Vec<String>, Option<String>)>,
}

/// What the game around the UI must do: the UI can't do these itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Start the scene again (the UI already resumed).
    Restart,
    Quit,
    /// Load this scene file (found from the UI file's folder).
    Scene(PathBuf),
    /// Play the cue `cue` of UI file number `file` (in [`super::Ui::files`]).
    Sound {
        file: usize,
        cue: String,
    },
    /// Set a bus's volume to `percent`, or change it by that (0 to 100).
    Volume {
        bus: crate::audio::Bus,
        percent: i32,
        relative: bool,
    },
    /// Make the scene's camera with this name live.
    Camera(String),
    /// Degrees the view turns per mouse count, from now on.
    Sensitivity(f32),
    /// The mouse's up and down swapped, from now on.
    InvertY(bool),
    /// Run this command in the game (`set`, `add`, `play-track`, `stop-track`).
    Command(crate::control::command::Command),
    /// A text field changed: the named value `name` is `text` now (as text).
    Text {
        name: String,
        text: String,
    },
    /// Put this text on the system clipboard (a field's copy or cut; the window does).
    Copy(String),
}

/// What one step did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stepped {
    /// The world's events (none while paused).
    pub events: Vec<Event>,
    /// What the UI did, as text: "pressed PATH", "show NAME", "hide NAME", "focus PATH".
    pub ui: Vec<String>,
    pub requests: Vec<Request>,
}

impl UiState {
    /// The state a game starts with: the `shown` screens in file order, each
    /// input screen focused on its first button.
    pub fn start(ui: &Ui) -> UiState {
        let mut state = UiState {
            stack: Vec::new(),
            focus: vec![None; ui.screens.len()],
            paused: false,
            text_size: TEXT_SIZES.0 as u16,
            ui_scale: 100,
            dpi: 96,
            size: (1920, 1080),
            taken: 0,
            pointer: None,
            under: None,
            resting: 0,
            down: None,
            steps: 0,
            blends: Vec::new(),
            scroll: Vec::new(),
            fields: Vec::new(),
            typed: String::new(),
            keys: None,
            last_click: None,
            lines: Vec::new(),
        };
        for s in 0..ui.screens.len() {
            if ui.screen_node(s).shown {
                state.show(ui, s);
            }
        }
        state
    }

    /// Shows screen `s` on top (moving it there if shown), focusing its first
    /// button if it takes keys and has no focus yet.
    pub fn show(&mut self, ui: &Ui, s: usize) {
        self.stack.retain(|&o| o != s);
        // On top of its layer: below every screen of a higher one.
        let layer = ui.screen_node(s).layer;
        let at = self.stack.iter().position(|&o| ui.screen_node(o).layer > layer).unwrap_or(self.stack.len());
        self.stack.insert(at, s);
        if ui.screen_node(s).input != InputMode::Game {
            self.give_keys(ui, s);
            if self.focus[s].is_none() {
                self.focus[s] = ui.buttons(s).next();
            }
        }
    }

    fn hide(&mut self, s: usize) {
        self.stack.retain(|&o| o != s);
        self.focus[s] = None;
        if self.keys == Some(s) {
            self.keys = None;
        }
    }

    /// The shown screen that takes keys (`input ui` or `both`): the one last shown or clicked,
    /// else the top one.
    pub fn input_screen(&self, ui: &Ui) -> Option<usize> {
        let takes = |s: usize| ui.screen_node(s).input != InputMode::Game;
        let chosen = self.keys.filter(|&s| self.stack.contains(&s) && takes(s));
        chosen.or_else(|| self.stack.iter().rev().copied().find(|&s| takes(s)))
    }

    /// Focuses button `b` and gives its screen the keys (a shortcut that jumps to a field).
    pub fn focus_on(&mut self, ui: &Ui, b: usize) {
        let s = ui.nodes[b].screen;
        self.focus[s] = Some(b);
        self.give_keys(ui, s);
    }

    /// Screen `s` takes the keys (kept as none when it is the top one, which takes them anyway).
    pub fn give_keys(&mut self, ui: &Ui, s: usize) {
        self.keys = None;
        if self.input_screen(ui) != Some(s) {
            self.keys = Some(s);
        }
    }

    /// Whether a screen takes the mouse's turns from the game (`input ui`).
    pub fn takes_turns(&self, ui: &Ui) -> bool {
        self.input_screen(ui).is_some_and(|s| ui.screen_node(s).input == InputMode::Ui)
    }

    /// The button keys go to now, if any.
    pub fn focused(&self, ui: &Ui) -> Option<usize> {
        self.input_screen(ui).and_then(|s| self.focus[s])
    }

    /// Whether the game step stops: paused, or a shown screen pauses.
    pub fn pauses(&self, ui: &Ui) -> bool {
        self.paused || self.stack.iter().any(|&s| ui.screen_node(s).pause)
    }

    /// The screen Escape goes to, if any (else the window quits, as without UI).
    pub fn back_screen(&self, ui: &Ui) -> Option<usize> {
        self.stack.iter().rev().copied().find(|&s| {
            let node = ui.screen_node(s);
            !node.back.is_empty() || node.input != InputMode::Game
        })
    }

    /// Whether the input screen takes every key (then W A S D and Space move
    /// focus and press too, in the window).
    pub fn takes_every_key(&self, ui: &Ui) -> bool {
        self.input_screen(ui).is_some_and(|s| ui.screen_node(s).input == InputMode::Ui)
    }

    /// The state as words for a recording's `ui-state` line: text size,
    /// paused or running, the size, `taken=KEY+KEY` when held keys are
    /// taken, then each shown screen bottom first, with `:BUTTON` when one is
    /// focused.
    pub fn to_words(&self, ui: &Ui) -> String {
        let mut words = vec![
            self.text_size.to_string(),
            (if self.paused { "paused" } else { "running" }).to_string(),
            format!("{}x{}", self.size.0, self.size.1),
        ];
        if self.taken != 0 {
            let keys: Vec<&str> =
                Key::ALL.iter().filter(|&&k| self.taken & (1 << k as u16) != 0).map(|k| k.name()).collect();
            words.push(format!("taken={}", keys.join("+")));
        }
        if self.steps != 0 {
            words.push(format!("steps={}", self.steps));
        }
        if self.ui_scale != 100 {
            words.push(format!("ui-scale={}", self.ui_scale));
        }
        if self.dpi != 96 {
            words.push(format!("dpi={}", self.dpi));
        }
        if let Some(s) = self.keys {
            words.push(format!("keys={}", ui.screen_node(s).path));
        }
        for &s in &self.stack {
            let name = &ui.screen_node(s).path;
            words.push(match self.focus[s] {
                Some(f) => format!("{name}:{}", ui.nodes[f].path.rsplit('/').next().unwrap_or_default()),
                None => name.clone(),
            });
        }
        words.join(" ")
    }

    /// Reads what [`UiState::to_words`] wrote.
    pub fn from_words(ui: &Ui, words: &str) -> Result<UiState, String> {
        let mut state = UiState { stack: Vec::new(), ..UiState::start(ui) };
        state.focus.iter_mut().for_each(|f| *f = None);
        let parts: Vec<&str> = words.split_whitespace().collect();
        let [size, run, wh, screens @ ..] = &parts[..] else {
            return Err("ui-state needs TEXT_SIZE paused|running WxH and the shown screens".into());
        };
        state.text_size =
            size.parse().ok().filter(|n| (100..=200).contains(n)).ok_or(format!("bad text size '{size}'"))?;
        state.paused = match *run {
            "paused" => true,
            "running" => false,
            other => return Err(format!("ui-state needs paused or running, got '{other}'")),
        };
        let (w, h) = wh.split_once('x').ok_or(format!("bad size '{wh}'"))?;
        state.size =
            (w.parse().map_err(|_| format!("bad size '{wh}'"))?, h.parse().map_err(|_| format!("bad size '{wh}'"))?);
        for word in screens {
            if let Some(keys) = word.strip_prefix("taken=") {
                for name in keys.split('+') {
                    let key = Key::from_name(name).ok_or(format!("ui-state: '{name}' is not a key"))?;
                    state.taken |= 1 << key as u16;
                }
                continue;
            }
            if let Some(n) = word.strip_prefix("steps=") {
                state.steps = n.parse().map_err(|_| format!("ui-state: bad steps '{n}'"))?;
                continue;
            }
            if let Some(n) = word.strip_prefix("ui-scale=") {
                let (lo, hi) = super::UI_SCALES;
                state.ui_scale = n
                    .parse()
                    .ok()
                    .filter(|v| (lo..=hi).contains(&(*v as i32)))
                    .ok_or(format!("ui-state: bad ui-scale '{n}'"))?;
                continue;
            }
            if let Some(n) = word.strip_prefix("dpi=") {
                let (lo, hi) = super::DPIS;
                state.dpi =
                    n.parse().ok().filter(|v| (lo..=hi).contains(v)).ok_or(format!("ui-state: bad dpi '{n}'"))?;
                continue;
            }
            if let Some(name) = word.strip_prefix("keys=") {
                state.keys = Some(ui.screen(name).ok_or(format!("ui-state: no screen '{name}' to take the keys"))?);
                continue;
            }
            let (name, focus) = word.split_once(':').map_or((*word, None), |(n, f)| (n, Some(f)));
            let s =
                ui.screen(name).ok_or(format!("ui-state names the screen '{name}', which the UI files don't have"))?;
            state.stack.push(s);
            if let Some(f) = focus {
                let path = format!("{name}/{f}");
                state.focus[s] = Some(
                    ui.buttons(s)
                        .find(|&b| ui.nodes[b].path.ends_with(&format!("/{f}")))
                        .ok_or(format!("ui-state focuses '{path}', which is not a button"))?,
                );
            }
        }
        Ok(state)
    }
}

/// The values a step lays `ui` out with on a `size` picture: the game's, and
/// where pinned screens' objects are as the step's camera sees them, so the
/// mouse hits a pinned screen where it is drawn.
pub fn step_values(ui: &Ui, game: &Game, player: &Player, size: (usize, usize)) -> Values {
    let mut values = Values::of(game);
    if ui.nodes.iter().any(|n| n.pin.is_some()) {
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        values.pins = super::pins(ui, game, &game.view(player), aspect);
    }
    values
}

impl Values {
    /// The values of `game` now (`fps` is the window's to fill in).
    pub fn of(game: &Game) -> Values {
        let coins_left = game.things().filter(|(_, t)| t.collectible && !t.template).count();
        let named = std::rc::Rc::new(game.value_texts());
        Values {
            score: game.score(),
            steps: game.steps(),
            coins_left,
            fps: 0,
            named,
            pins: Default::default(),
            index: Default::default(),
            over: Default::default(),
        }
    }
}

/// One fixed step: the UI takes its keys, then (unless paused) the player and
/// the world step with the rest ([`game::advance`]). With no screens at all
/// this is exactly [`game::advance`].
pub fn advance(
    ui: &Ui,
    state: &mut UiState,
    player: &mut Player,
    game: &mut Game,
    input: &Input,
    settings: &mut RenderSettings,
) -> Stepped {
    let mut out = Stepped::default();
    let typed = std::mem::take(&mut state.typed);
    // Kept even with no screens, for UI files a reload brings.
    if let Some([w, h]) = input.resize {
        state.size = (w as usize, h as usize);
    }
    if let Some(dpi) = input.dpi {
        state.dpi = dpi;
    }
    if ui.is_empty() {
        out.events = game::advance(player, game, input, settings);
        return out;
    }
    let mut left = *input;
    (left.ui, left.pointer, left.resize, left.dpi) = (0, None, None, None);
    const ARROWS: [Key; 4] = [Key::Up, Key::Down, Key::Left, Key::Right];
    let mode = state.input_screen(ui).map(|s| ui.screen_node(s).input);
    let menu_has_keys = mode == Some(InputMode::Ui);
    let taken: &[Key] = match mode {
        // (the window shows no turn either: `takes_turns`)
        Some(InputMode::Ui) => {
            // The game gets nothing: no keys, no mouse turns, no toggles (G, P, F...).
            left = left.without_presses();
            left.turn = [0, 0];
            &Key::ALL
        }
        Some(InputMode::Both) => &ARROWS,
        _ => &[],
    };
    // A key the UI took stays taken until it is let go, so the Space that
    // pressed Play doesn't also jump in the step after the menu closes.
    for key in Key::ALL {
        let bit = 1 << key as u16;
        if !input.is_held(key) {
            state.taken &= !bit;
            continue;
        }
        if taken.contains(&key) {
            state.taken |= bit;
        }
        if state.taken & bit != 0 {
            left = left.release(key);
        }
    }
    let values = step_values(ui, game, player, state.size);
    keys(ui, state, input, &values, &mut out);
    for event in super::field::step(ui, state, input, &typed, &values, &mut out) {
        let Some(f) = state.focused(ui) else { break };
        let actions: Vec<Action> = super::live::actions(ui, f, event).cloned().collect();
        for action in &actions {
            run(ui, state, action, ui.nodes[f].screen, &mut out);
        }
    }
    // The scene's bindings fire paused too (a key may resume); the UI's actions among them run
    // here. A menu that takes the keys lets only those through (the key that opened it may close it).
    game.bind_step(input, menu_has_keys);
    for words in game.take_ui_actions() {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        // Run as if from the top screen shown (the first screen if none is).
        let from = state.stack.last().copied().or((!ui.screens.is_empty()).then_some(0));
        if let (Ok(action), Some(from)) = (super::props::action(&words), from) {
            run(ui, state, &action, from, &mut out);
        }
    }
    if !state.pauses(ui) {
        out.events = game::advance(player, game, &left.without_bound(), settings);
    }
    // Counted only where a transition needs it, so a UI without one has the state it always had.
    let double = |n: &super::build::Node| n.on.iter().any(|(e, _)| *e == super::live::Event::DoubleClick);
    if ui.nodes.iter().any(|n| n.transition.is_some() || double(n)) {
        state.steps += 1;
        if ui.nodes.iter().any(|n| n.transition.is_some()) {
            super::live::step_blends(ui, state, &values);
        }
    }
    // Each window's first row in sight, for the game to fill the rows from (`repeat.rs`).
    if ui.nodes.iter().any(|n| n.window.is_some()) {
        let laid = layout(ui, state, state.size, &values);
        for (name, first) in super::window_firsts(ui, &laid) {
            let same = matches!(game.value(&name), Some(crate::script::Value::Num(n)) if *n == first as f64);
            if !same {
                let _ = game.set_value(&name, crate::script::Value::Num(first as f64));
            }
        }
    }
    out
}

/// The UI's part of a step: the mouse, Escape, the arrows, Enter.
fn keys(ui: &Ui, state: &mut UiState, input: &Input, values: &Values, out: &mut Stepped) {
    let laid = |state: &UiState| layout(ui, state, state.size, values);
    if input.pointer.is_some() || input.ui != 0 || input.wheel != 0 || state.down.is_some() {
        let rects = laid(state);
        let mut events = Vec::new();
        super::live::mouse(ui, state, input, &rects, &mut events);
        for (n, event, extra) in events {
            let mut actions = super::live::actions(ui, n, event).peekable();
            if actions.peek().is_none() || super::live::disabled(ui, n, values) {
                continue;
            }
            let actions: Vec<Action> = actions.cloned().collect();
            let extra = if extra.is_empty() { extra } else { format!(" {extra}") };
            out.ui.push(format!("{} {}{extra}", event.name(), ui.nodes[n].path));
            for action in &actions {
                run(ui, state, action, ui.nodes[n].screen, out);
            }
        }
    } else if state.under.is_some() {
        // A still mouse rests on what it is over (a `tip` shows after a while).
        state.resting = state.resting.saturating_add(1);
    }
    if let Some(at) = input.pointer {
        let rects = laid(state);
        let hit = |i: usize| {
            let [x0, y0, x1, y1] = rects[i].rect;
            rects[i].visible && (x0..x1).contains(&(at[0] as i32)) && (y0..y1).contains(&(at[1] as i32))
        };
        // The mouse works the top screen that takes keys under it (screens side by side), or
        // the one with the keys; a click there gives it the keys.
        let takes = |s: usize| ui.screen_node(s).input != InputMode::Game;
        let under = state.stack.iter().rev().copied().find(|&s| takes(s) && hit(ui.screens[s]));
        let s = under.or_else(|| state.input_screen(ui));
        if let (Some(s), true) = (s, input.is_ui_pressed(UiKey::Click)) {
            state.give_keys(ui, s);
        }
        // Inside the button and inside everything that cuts it (scrolled out of view: not hit).
        let inside = |b: &usize| {
            let mut up = ui.nodes[*b].parent;
            while let Some(p) = up {
                if (ui.nodes[p].scroll || ui.nodes[p].look.clip) && !hit(p) {
                    return false;
                }
                up = ui.nodes[p].parent;
            }
            hit(*b)
        };
        if let Some((s, b)) = s.and_then(|s| Some((s, ui.buttons(s).find(inside)?))) {
            // The mouse over a text field, or over anything while one is focused, takes no focus; a click does.
            let field = |n: Option<usize>| n.is_some_and(|n| ui.nodes[n].edit.is_some());
            let hovers = !field(Some(b)) && !field(state.focus[s]);
            if state.focus[s] != Some(b) && (hovers || input.is_ui_pressed(UiKey::Click)) {
                state.focus[s] = Some(b);
                focused(ui, b, out);
            }
            if input.is_ui_pressed(UiKey::Click) {
                press(ui, state, b, out, values);
            }
        }
    }
    if input.is_ui_pressed(UiKey::Back) {
        if let Some(s) = state.back_screen(ui) {
            let actions = match &ui.screen_node(s).back {
                none if none.is_empty() => vec![Action::Back],
                some => some.clone(),
            };
            for action in &actions {
                run(ui, state, action, s, out);
            }
        }
    }
    let Some(s) = state.input_screen(ui) else { return };
    for (key, side) in
        [(UiKey::Up, Side::Up), (UiKey::Down, Side::Down), (UiKey::Left, Side::Left), (UiKey::Right, Side::Right)]
    {
        if !input.is_ui_pressed(key) {
            continue;
        }
        // Only to a button that shows (a repeat's rows past its list's end don't).
        let rects = laid(state);
        let to = match state.focus[s] {
            None => ui.buttons(s).find(|&b| rects[b].visible),
            Some(from) => ui.neighbour(from, side).or_else(|| nearest(ui, &rects, s, from, side)),
        }
        .filter(|&to| rects[to].visible);
        // At a window's first (or last) pool row there is no row that way: the list scrolls a
        // row instead, and the same row then shows the item before (or after).
        if let Some(from) = state.focus[s].filter(|&f| window_end(ui, &rects, f, side).is_some()) {
            let (list, by) = window_end(ui, &rects, from, side).expect("just checked");
            let max = rects[list].scroll_max;
            super::live::set_scroll(state, list, rects[list].scrolled + by, max);
            let rects = laid(state);
            super::live::reveal(ui, state, &rects, from);
            focused(ui, from, out);
            continue;
        }
        if let Some(to) = to.filter(|&to| state.focus[s] != Some(to)) {
            // Keys move the focus out of a scrolled list's view: scroll it in.
            let rects = laid(state);
            super::live::reveal(ui, state, &rects, to);
            // A window's rows show other items once it scrolls: the focus stays on the item.
            let to = follow_window(ui, &rects, &laid(state), to);
            state.focus[s] = Some(to);
            focused(ui, to, out);
        }
    }
    if input.is_ui_pressed(UiKey::Accept) {
        if let Some(b) = state.focus[s].filter(|&b| laid(state)[b].visible) {
            press(ui, state, b, out, values);
            // A field submits when its typing takes the Enter (`field.rs`).
            if ui.nodes[b].edit.is_none() && !super::live::disabled(ui, b, values) {
                let actions: Vec<Action> = super::live::actions(ui, b, super::live::Event::Submit).cloned().collect();
                if !actions.is_empty() {
                    out.ui.push(format!("submit {}", ui.nodes[b].path));
                }
                for action in &actions {
                    run(ui, state, action, ui.nodes[b].screen, out);
                }
            }
        }
    }
}

/// The nearest button of screen `s` from `from` towards `side`: one in line with it (their
/// sides overlap across the way it goes) before any other, then by distance.
fn nearest(ui: &Ui, laid: &[super::Laid], s: usize, from: usize, side: Side) -> Option<usize> {
    let middle = |i: usize| {
        let [x0, y0, x1, y1] = laid[i].rect;
        ((x0 + x1) as i64, (y0 + y1) as i64) // twice the middle: whole numbers
    };
    let (fx, fy) = middle(from);
    let f = laid[from].rect;
    let score = |b: usize| {
        let (x, y) = middle(b);
        let r = laid[b].rect;
        let (along, across, apart) = match side {
            Side::Up => (fy - y, (x - fx).abs(), r[2] <= f[0] || f[2] <= r[0]),
            Side::Down => (y - fy, (x - fx).abs(), r[2] <= f[0] || f[2] <= r[0]),
            Side::Left => (fx - x, (y - fy).abs(), r[3] <= f[1] || f[3] <= r[1]),
            Side::Right => (x - fx, (y - fy).abs(), r[3] <= f[1] || f[3] <= r[1]),
        };
        (along > 0).then_some((apart, along + 2 * across))
    };
    let shows = |b: &usize| *b != from && laid[*b].visible;
    ui.buttons(s).filter(shows).filter_map(|b| score(b).map(|d| (d, b))).min().map(|(_, b)| b)
}

/// When `from` is a `window` list's first pool row and `side` is up (or its last and down) with
/// more items that way: the list and how far it scrolls (one row, in its pixels).
fn window_end(ui: &Ui, laid: &[super::Laid], from: usize, side: Side) -> Option<(usize, f32)> {
    let (_, k) = ui.nodes[from].row.as_ref()?;
    let mut at = ui.nodes[from].parent;
    while let Some(p) = at {
        if let Some([_, row]) = ui.nodes[p].window {
            let pool = ui.nodes[p].repeat.as_ref().map_or(0, |r| r.1 as usize);
            let (scrolled, max) = (laid[p].scrolled, laid[p].scroll_max);
            return match side {
                Side::Up if *k == 1 && scrolled >= row => Some((p, -row)),
                Side::Down if *k == pool && scrolled + row <= max => Some((p, row)),
                _ => None,
            };
        }
        at = ui.nodes[p].parent;
    }
    None
}

/// Row `to` of a `window` list (or what is in it) after the list scrolled from `before` to
/// `after`: the pool row now showing the same item (`to` when the list didn't pass a row).
fn follow_window(ui: &Ui, before: &[super::Laid], after: &[super::Laid], to: usize) -> usize {
    let Some((_, k)) = &ui.nodes[to].row else { return to };
    let mut at = ui.nodes[to].parent;
    while let Some(p) = at {
        if let Some([_, row]) = ui.nodes[p].window {
            let first = |laid: &[super::Laid]| super::layout::first_row(laid[p].scrolled, row) as i64;
            let slot = *k as i64 - (first(after) - first(before));
            if slot == *k as i64 || slot < 1 {
                return to;
            }
            // The row's own `@K` (a part inside it ends `@K/...`).
            let path = &ui.nodes[to].path;
            let (mark, next) = (format!("@{k}"), format!("@{slot}"));
            let moved = match path.strip_suffix(&mark) {
                Some(head) => format!("{head}{next}"),
                None => path.replacen(&format!("{mark}/"), &format!("{next}/"), 1),
            };
            return ui.find(&moved).unwrap_or(to);
        }
        at = ui.nodes[p].parent;
    }
    to
}

/// Says focus came to button `b`, and plays its focus sound.
fn focused(ui: &Ui, b: usize, out: &mut Stepped) {
    out.ui.push(format!("focus {}", ui.nodes[b].path));
    if let Some(cue) = &ui.nodes[b].focus_sound {
        out.requests.push(Request::Sound { file: ui.nodes[b].file, cue: cue.clone() });
    }
}

fn press(ui: &Ui, state: &mut UiState, b: usize, out: &mut Stepped, values: &Values) {
    if super::live::disabled(ui, b, values) {
        return;
    }
    out.ui.push(format!("pressed {}", ui.nodes[b].path));
    if let Some(cue) = &ui.nodes[b].press_sound {
        out.requests.push(Request::Sound { file: ui.nodes[b].file, cue: cue.clone() });
    }
    for action in &ui.nodes[b].press {
        run(ui, state, action, ui.nodes[b].screen, out);
    }
}

/// Runs a UI action from outside any screen (a script's), as a `bind`
/// line's runs: from the top shown screen (the first if none is). Actions
/// that need a screen of their own (back, scene, play) fail without one.
pub fn run_action(ui: &Ui, state: &mut UiState, action: &Action, out: &mut Stepped) -> Result<(), String> {
    let from = state.stack.last().copied().or((!ui.screens.is_empty()).then_some(0));
    if from.is_none() && matches!(action, Action::Back | Action::Scene(_) | Action::Play(_)) {
        return Err("this game has no UI screens to run it from".into());
    }
    // A UI file's actions were checked as it loaded; a script's name a screen only now.
    if let Action::Show(name) | Action::Hide(name) | Action::Toggle(name) = action {
        if ui.screen(name).is_none() {
            return Err(format!("the UI has no screen '{name}'"));
        }
    }
    // Without screens no action reads `from`.
    run(ui, state, action, from.unwrap_or(0), out);
    Ok(())
}

/// Puts line `keyword ARGS` (a label's text in `quoted`) over element
/// `path`'s own lines until the UI starts again (a script's `set_ui`).
pub fn set_line(
    ui: &Ui,
    state: &mut UiState,
    path: &str,
    keyword: &str,
    args: Vec<String>,
    quoted: Option<String>,
) -> Result<(), String> {
    let node = ui.find(path).ok_or_else(|| format!("the UI has no element '{path}'"))?;
    super::live::script_line(keyword, &args, quoted.as_deref())?;
    state.lines.retain(|l| !(l.0 == node && l.1 == keyword));
    state.lines.push((node, keyword.to_string(), args, quoted));
    Ok(())
}

/// Moves the focus to the button `path` on its screen, which must be shown (a script's `focus(PATH)`).
pub fn focus_path(ui: &Ui, state: &mut UiState, path: &str, out: &mut Stepped) -> Result<(), String> {
    let b = ui.find(path).filter(|&b| ui.buttons(ui.nodes[b].screen).any(|x| x == b));
    let b = b.ok_or_else(|| format!("the UI has no button '{path}'"))?;
    let s = ui.nodes[b].screen;
    if !state.stack.contains(&s) {
        return Err(format!("'{path}' is on a screen that isn't shown"));
    }
    if state.focus[s] != Some(b) {
        state.focus[s] = Some(b);
        focused(ui, b, out);
    }
    Ok(())
}

/// Runs `action`, which came from screen `from`.
fn run(ui: &Ui, state: &mut UiState, action: &Action, from: usize, out: &mut Stepped) {
    let shown = |state: &UiState, s: usize| state.stack.contains(&s);
    match action {
        Action::Show(name) | Action::Hide(name) | Action::Toggle(name) => {
            let Some(s) = ui.screen(name) else { return };
            let show = match action {
                Action::Show(_) => true,
                Action::Hide(_) => false,
                _ => !shown(state, s),
            };
            if show {
                state.show(ui, s);
                out.ui.push(format!("show {name}"));
            } else if shown(state, s) {
                state.hide(s);
                out.ui.push(format!("hide {name}"));
            }
        }
        Action::Back => {
            state.hide(from);
            out.ui.push(format!("hide {}", ui.screen_node(from).path));
        }
        Action::Pause => state.paused = true,
        Action::Resume | Action::Restart => {
            state.paused = false;
            for s in state.stack.clone().into_iter().filter(|&s| ui.screen_node(s).pause) {
                state.hide(s);
                out.ui.push(format!("hide {}", ui.screen_node(s).path));
            }
            if *action == Action::Restart {
                out.requests.push(Request::Restart);
            }
        }
        Action::Quit => out.requests.push(Request::Quit),
        Action::Scene(path) => out.requests.push(Request::Scene(ui.screen_node(from).dir.join(path))),
        Action::TextSize { percent, relative } => {
            let (lo, hi) = TEXT_SIZES;
            let wanted = if *relative { state.text_size as i32 + percent } else { *percent };
            state.text_size = wanted.clamp(lo, hi) as u16;
        }
        Action::UiScale { percent, relative } => {
            let (lo, hi) = super::UI_SCALES;
            let wanted = if *relative { state.ui_scale as i32 + percent } else { *percent };
            state.ui_scale = wanted.clamp(lo, hi) as u16;
        }
        Action::Play(cue) => out.requests.push(Request::Sound { file: ui.screen_node(from).file, cue: cue.clone() }),
        Action::Volume { bus, percent, relative } => {
            out.requests.push(Request::Volume { bus: *bus, percent: *percent, relative: *relative })
        }
        Action::Camera(name) => out.requests.push(Request::Camera(name.clone())),
        Action::Sensitivity(degrees) => out.requests.push(Request::Sensitivity(*degrees)),
        Action::InvertY(on) => out.requests.push(Request::InvertY(*on)),
        Action::Do(command) => out.requests.push(Request::Command(command.clone())),
    }
}
