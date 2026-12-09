//! The leak cycle of posed meshes' structures on Direct3D 12 (`gpu12/accel.rs`):
//! a walking figure's bottom-level structures refit for each pose and built
//! again every few poses in the buffer they have, and made anew when the
//! scene goes. Each round poses the figure, switches to another scene and
//! back, and resizes; nothing may grow from one round to the next.

use super::cycles::{game, Running};
use super::Check;
use lumel::gpu12::D3d12Renderer;
use lumel::render::{Pane, RenderSettings};

fn frame(gpu: &mut D3d12Renderer, run: &Running) {
    let camera = run.game.view(&run.player);
    gpu.render_panes(run.game.scene(), &[Pane::full(camera)], run.player.time()).unwrap();
}

pub fn checks() -> Vec<Check> {
    let settings = RenderSettings { shadows: true, antialias: true, ..RenderSettings::default() };
    let Ok(mut gpu) = D3d12Renderer::headless(320, 180, settings, false) else { return Vec::new() };
    if gpu.set_ray_traced_shadows(true).is_err() {
        return Vec::new();
    }
    let (mut figure, other) = (Running::new(game("scenes/anim.scene")), Running::new(game("scenes/demo.scene")));
    let mut round = 0usize;
    vec![Check::new("gpu12 posed meshes: refit and rebuilt structures, scene out and back, resized", move || {
        round += 1;
        let size = [(320, 180), (400, 240)][round % 2];
        gpu.resize(size.0, size.1).unwrap();
        // Eight frames, each a new pose: a refit each, and a full build every 32nd pose.
        for _ in 0..8 {
            figure.steps(6);
            frame(&mut gpu, &figure);
        }
        if round % 10 == 0 {
            // Every tenth round the figure's scene goes (its structures retire) and returns
            // (made anew); rarely enough that the poses between add up to full builds.
            frame(&mut gpu, &other);
            frame(&mut gpu, &figure);
        }
        gpu.finish().unwrap();
        if round == 40 {
            let (refits, rebuilds) = gpu.posed_builds().expect("structures were built");
            assert!(refits > 0 && rebuilds > 0, "both paths ran: {refits} refits, {rebuilds} rebuilds");
        }
    })]
}
