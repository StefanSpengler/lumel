//! A run's frames (`play`): each step's time, plus with `--gpu` each frame
//! drawn on the card at the run's size (`--d3d12`: through Direct3D 12), as
//! the window would show it; and
//! joining the card's frame times to the processor's (`bench` too).

use super::{Busy, FrameTimes, Parts};
use lumel::control::Player;
use lumel::game::Game;
use lumel::render::{Pane, RenderSettings};
use std::time::Instant;

pub struct RunFrames {
    pub times: FrameTimes,
    busy: Busy,
    /// When the run's own work for the last frame ended: the step runs from there.
    ended: Option<Instant>,
    #[cfg(windows)]
    gpu: Option<(Box<dyn lumel::gpu12::Card>, lumel::text::Glyphs)>,
    /// Frames sent to the card whose times haven't come back.
    #[cfg(windows)]
    waiting: Vec<(u64, usize, Parts)>,
    /// `--card-alone`: each frame finishes on the card before the next step
    /// (`frames.rs`, "The card alone").
    #[cfg_attr(not(windows), allow(dead_code))]
    alone: bool,
}

impl RunFrames {
    /// With `gpu`, frames are drawn at `size` on the card (software: on
    /// WARP; d3d12: through Direct3D 12); `times` keeps every frame for
    /// `--times`; `alone`: `--card-alone`.
    pub fn new(
        gpu: Option<(bool, bool)>,
        size: (usize, usize),
        settings: RenderSettings,
        (times, alone): (Option<&str>, bool),
    ) -> Result<Self, String> {
        #[cfg(windows)]
        let gpu = match gpu {
            Some((software, d3d12)) => {
                let card = lumel::gpu12::headless_card(d3d12, size, settings, software)?;
                lumel::sys::card_priority::match_card_priority();
                Some((card, lumel::text::Glyphs::default()))
            }
            None => None,
        };
        #[cfg(not(windows))]
        if gpu.is_some() {
            let _ = (size, settings);
            return Err("drawing on the graphics card needs Windows for now; leave out --gpu".into());
        }
        Ok(RunFrames {
            times: FrameTimes::keeping(times),
            busy: Busy::start(),
            ended: None,
            #[cfg(windows)]
            gpu,
            #[cfg(windows)]
            waiting: Vec::with_capacity(4),
            alone,
        })
    }

    /// Frame `frame` of the run: its step has just run (since
    /// [`RunFrames::step_starts`]; none for frame 0); draws it if drawing.
    /// `load`: this frame started a world (frame 0, a scene switch, a
    /// restart). `ui` makes the frame's UI, only when drawing.
    pub fn frame(
        &mut self,
        (frame, load): (usize, bool),
        (game, player, settings): (&Game, &Player, RenderSettings),
        ui: impl FnOnce(&[Pane], (usize, usize)) -> lumel::ui::Frame,
    ) -> Result<(), String> {
        let step = match self.ended {
            Some(t) if frame > 0 => ms(t),
            _ => 0.0,
        };
        let drawing = Instant::now();
        #[cfg(windows)]
        if let Some((gpu, glyphs)) = &mut self.gpu {
            gpu.set_settings(settings);
            let panes = game.panes(player, game.view(player), 1.0);
            gpu.render_panes(game.scene(), &panes, player.time())?;
            let ui = ui(&panes, (gpu.width(), gpu.height()));
            gpu.draw_ui(&ui, glyphs)?;
            super::plant(frame, &mut **gpu)?;
            let parts = Parts { step, draw: ms(drawing), gpu: None, busy: self.busy.lap(), load };
            self.waiting.push((gpu.frames_drawn(), frame, parts));
            // At most one frame in flight, as the window runs (none when
            // alone: this one finished); not counted in any frame.
            let through = gpu.frames_drawn().saturating_sub(1);
            if self.alone {
                gpu.finish()?;
            } else {
                gpu.wait_for_frame(through)?;
            }
            card_times(&mut **gpu, &mut self.waiting, &mut self.times, through);
            return Ok(());
        }
        let _ = (game, player, settings, ui);
        self.times.add(frame, Parts { step, draw: ms(drawing), gpu: None, busy: self.busy.lap(), load });
        Ok(())
    }

    /// Waits for the card's last frames and counts them.
    pub fn finish(&mut self) -> Result<&FrameTimes, String> {
        #[cfg(windows)]
        if let Some((gpu, _)) = &mut self.gpu {
            gpu.finish()?;
            card_times(&mut **gpu, &mut self.waiting, &mut self.times, u64::MAX);
        }
        Ok(&self.times)
    }

    /// Starts the next step's clock: call it once the run's own work for a
    /// frame (expects, the trace, the filmstrip) is done.
    pub fn step_starts(&mut self) {
        self.ended = Some(Instant::now());
        self.busy.lap();
    }
}

/// Milliseconds since `since`.
pub fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// Joins the card's finished frames to the processor's parts of the same
/// frames in `waiting`, and counts each whole frame in `each`, once. Every
/// frame up to number `through` is known finished (waited for): one whose
/// card times were lost (the card's clock jumped) counts without them, so
/// no frame is left waiting forever.
#[cfg(windows)]
pub fn card_times(
    gpu: &mut (impl lumel::gpu12::Card + ?Sized),
    waiting: &mut Vec<(u64, usize, Parts)>,
    each: &mut FrameTimes,
    through: u64,
) {
    let done = gpu.take_frame_times();
    let newest = done.last().map_or(through, |&(n, _)| n.max(through));
    waiting.retain(|&(number, frame, parts)| {
        if number > newest {
            return true;
        }
        let gpu = done.iter().find(|(n, _)| *n == number).map(|&(_, ms)| ms as f64);
        each.add(frame, Parts { gpu, ..parts });
        false
    });
}
