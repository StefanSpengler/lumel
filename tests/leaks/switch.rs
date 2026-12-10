//! The leak checks' cycle for switching a window's renderer while the game
//! runs (`card_switch`), after what device re-creation is known to leak: a
//! swap chain kept alive past its release (destroyed late, so the window's
//! next one fails), a device held by one forgotten child object, the
//! driver's handles per device. One round: Direct3D 12 -> Vulkan -> 12 on
//! one hidden window, a step, a frame and a present after each switch. On
//! WARP (`LEAKS_WARP=1`, where private bytes and handles are judged: the
//! card's driver keeps its own) Vulkan has no software device, so the round
//! is Direct3D 12 -> a new Direct3D 12 -> another. The heap must stay flat;
//! the COM references held come back to where they were after 50 switches.

use super::cycles::{game, Running};
use super::gpu12::Hidden;
use super::Check;
use lumel::card_switch::{switch, Kind, Opener};
use lumel::gpu12::WindowCard;
use lumel::render::{Pane, RenderSettings};
use lumel::sys::com::live;

fn warp() -> bool {
    std::env::var_os("LEAKS_WARP").is_some()
}

fn opener() -> Opener {
    Opener { software: warp(), ..Opener::default() }
}

/// The renderers one round switches to, in order: it ends on Direct3D 12, as it began.
fn round_kinds() -> [Kind; 2] {
    if warp() {
        [Kind::D3d12, Kind::D3d12]
    } else {
        [Kind::Vulkan, Kind::D3d12]
    }
}

/// A hidden window and the renderer drawing into it (dropped first: fields drop in order).
struct Switching {
    card: Box<dyn WindowCard>,
    hidden: Hidden,
}

impl Switching {
    /// `None` if either renderer can't open.
    fn new() -> Option<Switching> {
        for kind in round_kinds() {
            opener().headless(kind, (64, 64), RenderSettings::default()).ok()?;
        }
        let hidden = Hidden::new();
        let settings = RenderSettings::default();
        // SAFETY: `hidden` outlives `card` (field order).
        let card = unsafe { opener().for_window(Kind::D3d12, hidden.0, (320, 180), settings) }.ok()?;
        Some(Switching { card, hidden })
    }

    /// Two switches, each followed by a step, a frame and a present.
    fn round(&mut self, run: &mut Running) {
        for to in round_kinds() {
            unsafe { switch(&mut self.card, self.hidden.0, to, &opener()) }.unwrap();
            run.steps(1);
            let pane = Pane::full(run.game.view(&run.player));
            self.card.render_panes(run.game.scene(), &[pane], run.player.time()).unwrap();
            self.card.present(false).unwrap();
        }
        self.card.finish().unwrap();
    }
}

pub fn checks() -> Vec<Check> {
    let Some(mut switching) = Switching::new() else {
        println!("leaks: renderer switch check skipped: Direct3D 12 or Vulkan doesn't open");
        return Vec::new();
    };
    let on_card = !switching.card.adapter().contains("Basic Render");
    let mut run = Running::new(game("scenes/showcase.scene"));
    let name = match warp() {
        true => "renderer switched d3d12 -> d3d12 -> d3d12",
        false => "renderer switched d3d12 -> vulkan -> d3d12",
    };
    // 2 + 25 rounds: 54 switches, judged over the last 26.
    let check = Check::new(name, move || switching.round(&mut run));
    vec![check.rounds(2, 25).driver(on_card)]
}

/// COM references back where they were after 50 switches (25 rounds, ending on Direct3D 12 as it began).
pub fn held_checks() -> Vec<(&'static str, Result<String, String>)> {
    let Some(mut switching) = Switching::new() else { return Vec::new() };
    let mut run = Running::new(game("scenes/showcase.scene"));
    switching.round(&mut run);
    let before = live();
    (0..25).for_each(|_| switching.round(&mut run));
    let after = live();
    let line = format!("{before} COM references held before 50 renderer switches, {after} after");
    vec![("renderer switch COM references", if after == before { Ok(line) } else { Err(line) })]
}
