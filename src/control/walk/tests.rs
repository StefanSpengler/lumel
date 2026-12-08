//! One test per walking behaviour, on a flat floor at height 0.

use super::*;

const H: f32 = 1.5;

fn feel() -> WalkSettings {
    WalkSettings::default()
}

fn jump(held: bool) -> WalkInput {
    WalkInput { jump: held, ..WalkInput::default() }
}

fn forward(run: bool) -> WalkInput {
    WalkInput { direction: direction(0.0, 1.0, 0.0), run, jump: false }
}

/// A body on a floor at y = 0: its height and whether it stands after each step.
struct Body {
    y: f32,
    on_ground: bool,
    motion: Motion,
}

impl Body {
    fn standing() -> Body {
        Body { y: 0.0, on_ground: true, motion: Motion::default() }
    }

    fn step(&mut self, input: WalkInput) -> Step {
        let step = step(&feel(), &input, self.on_ground, self.motion);
        self.y += step.travel.y;
        self.motion = step.motion;
        self.on_ground = self.y <= 0.0;
        if self.on_ground {
            self.y = 0.0;
            self.motion.velocity.y = self.motion.velocity.y.max(0.0);
        }
        step
    }
}

/// Heights after each step of a jump with jump held for `held` steps.
fn jump_heights(held: usize, steps: usize) -> Vec<f32> {
    let mut body = Body::standing();
    (0..steps).map(|i| (body.step(jump(i < held)), body.y).1).collect()
}

fn top(heights: &[f32]) -> (usize, f32) {
    let (i, &y) = heights.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
    (i + 1, y)
}

#[test]
fn gravity_and_jump_speed_come_from_the_height_and_the_time_to_the_top() {
    let s = feel();
    assert!((s.gravity() - 18.75).abs() < 1e-4 && (s.jump_speed() - 7.5).abs() < 1e-5);
    assert_eq!((s.coyote_steps(), s.buffer_steps()), (6, 6));
}

#[test]
fn a_held_jump_reaches_its_height_at_its_time() {
    let (steps, height) = top(&jump_heights(1000, 60));
    assert_eq!(steps, 24, "0.4 s is 24 steps");
    assert!((height - H).abs() < 1e-4, "{height}");
}

#[test]
fn the_fall_is_faster_than_the_rise() {
    let heights = jump_heights(1000, 120);
    let landed = heights.iter().position(|&y| y == 0.0).unwrap() + 1;
    // Down from 1.5 m at 1.8 times the gravity: 0.4 / sqrt(1.8) = 0.298 s, 18
    // steps, plus the step at the top (still rising by a rounding error, so at
    // the rising gravity) instead of the 24 steps up.
    assert_eq!(landed - 24, 19, "{heights:?}");
}

#[test]
fn letting_go_early_cuts_the_jump_short() {
    let peaks: Vec<f32> = [1, 6, 12, 1000].iter().map(|&held| top(&jump_heights(held, 60)).1).collect();
    assert!(peaks.windows(2).all(|w| w[0] < w[1]), "longer holds go higher: {peaks:?}");
    // Held 0.1 s: 0.656 m by then, rising at 5.625 m/s, then 3 x 18.75 m/s^2: 0.9375 m.
    assert!((peaks[1] - 0.9375).abs() < 1e-3, "{peaks:?}");
    assert!(peaks[0] < 0.4 * H, "a tap is a small hop: {peaks:?}");
}

/// Stands for 3 steps, then is off the ledge (never lands) and presses jump
/// on the `n`th step in the air. Did it jump?
fn jumps_after_leaving_the_ledge(n: u32) -> bool {
    let mut motion = Motion::default();
    for _ in 0..3 {
        motion = step(&feel(), &WalkInput::default(), true, motion).motion;
    }
    for i in 1..=n {
        let s = step(&feel(), &jump(i == n), false, motion);
        if s.jumped {
            return true;
        }
        motion = s.motion;
    }
    false
}

#[test]
fn coyote_time_lets_a_jump_happen_just_after_leaving_the_ground() {
    assert!(jumps_after_leaving_the_ledge(1));
    assert!(jumps_after_leaving_the_ledge(6), "the last step of 0.1 s");
    assert!(!jumps_after_leaving_the_ledge(7), "one step too late");
}

#[test]
fn coyote_time_is_no_double_jump() {
    let mut body = Body::standing();
    assert!(body.step(jump(true)).jumped);
    body.step(jump(false));
    assert!(!body.step(jump(true)).jumped, "in the air after a jump");
}

/// Falls (in the air), presses jump, and lands `m` steps after the press. Did it jump on landing?
fn jumps_on_landing(m: u32, hold: bool) -> bool {
    let mut motion = Motion { velocity: Vec3::new(0.0, -3.0, 0.0), ..Motion::default() };
    for i in 0..=m {
        let s = step(&feel(), &jump(i == 0 || hold), i == m, motion);
        if s.jumped {
            return i == m;
        }
        motion = s.motion;
    }
    false
}

#[test]
fn a_jump_pressed_just_before_landing_happens_on_landing() {
    assert!(jumps_on_landing(0, false), "pressed on the landing step");
    assert!(jumps_on_landing(6, false), "0.1 s before");
    assert!(!jumps_on_landing(7, false), "one step too early");
    assert!(jumps_on_landing(6, true) && !jumps_on_landing(7, true), "holding changes nothing");
}

#[test]
fn holding_jump_does_not_jump_again_on_landing() {
    let mut body = Body::standing();
    let jumps = (0..120).filter(|_| body.step(jump(true)).jumped).count();
    assert_eq!(jumps, 1, "a new jump needs a new press");
}

/// Ground speed after each step of `input`, from `start` m/s forward, on the ground or in the air.
fn speeds(input: WalkInput, start: f32, on_ground: bool, steps: usize) -> Vec<f32> {
    let mut motion = Motion { velocity: Vec3::new(0.0, 0.0, -start), ..Motion::default() };
    (0..steps)
        .map(|_| {
            motion = step(&feel(), &input, on_ground, motion).motion;
            motion.velocity.y = 0.0; // only the ground speed matters here
            -motion.velocity.z
        })
        .collect()
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

#[test]
fn ground_and_air_speed_up_and_slow_down_at_their_own_rates() {
    // 60 m/s^2 on the ground: 1 m/s a step, top speed 5 after 5 steps.
    assert!(close(&speeds(forward(false), 0.0, true, 6), &[1.0, 2.0, 3.0, 4.0, 5.0, 5.0]));
    // Shift runs to 9.
    assert_eq!(*speeds(forward(true), 0.0, true, 12).last().unwrap(), 9.0);
    // Half that in the air: 10 steps to top speed.
    let air = speeds(forward(false), 0.0, false, 11);
    assert!((air[0] - 0.5).abs() < 1e-6 && air[9] == 5.0 && air[10] == 5.0, "{air:?}");
    // Letting go on the ground: 50 m/s^2 stops 5 m/s in 6 steps (0.1 s).
    let stop = speeds(WalkInput::default(), 5.0, true, 7);
    assert!(stop[4] > 0.0 && stop[5] == 0.0 && stop[6] == 0.0, "{stop:?}");
    // In the air 15 m/s^2: the speed carries, 20 steps to stop.
    let drift = speeds(WalkInput::default(), 5.0, false, 21);
    assert!(drift[18] > 0.0 && drift[19] == 0.0, "{drift:?}");
}

#[test]
fn the_direction_is_the_camera_turn_only_and_diagonals_are_not_faster() {
    let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-6;
    assert!(near(direction(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, -1.0)), "yaw 0 looks down -z");
    assert!(near(direction(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0)), "right is +x");
    assert!(near(direction(std::f32::consts::FRAC_PI_2, 1.0, 0.0), Vec3::new(1.0, 0.0, 0.0)));
    assert!((direction(0.7, 1.0, -1.0).length() - 1.0).abs() < 1e-6);
    assert_eq!(direction(0.7, 0.0, 0.0), Vec3::ZERO);
}

#[test]
fn landing_stops_the_fall_and_standing_never_sinks() {
    let falling = Motion { velocity: Vec3::new(0.0, -9.0, 0.0), ..Motion::default() };
    let s = step(&feel(), &WalkInput::default(), true, falling);
    assert_eq!((s.travel.y, s.motion.velocity.y), (0.0, 0.0));
}

#[test]
fn the_same_inputs_give_the_same_motion_bit_for_bit() {
    let run = || {
        let mut body = Body::standing();
        let mut out = Vec::new();
        for i in 0..1200u32 {
            let input = WalkInput {
                direction: direction(i as f32 * 0.013, (i / 37 % 3) as f32 - 1.0, (i / 53 % 3) as f32 - 1.0),
                run: i / 90 % 2 == 0,
                jump: i % 47 < 9,
            };
            let s = body.step(input);
            out.push((s.travel.x.to_bits(), s.travel.y.to_bits(), s.travel.z.to_bits(), body.y.to_bits()));
        }
        out
    };
    let first = run();
    assert!(first == run());
    assert!(first.iter().any(|t| t.1 != 0), "it jumped somewhere in there");
}

#[test]
fn direction_uses_the_engines_own_sine_and_matches_the_library_closely() {
    // The engine's sine gives the same bits on every PC; it stays within an
    // ulp of the platform's, so walking feels exactly as before.
    for i in -4000..4000 {
        let yaw = i as f32 * 0.0017;
        let (s, c) = sin_cos(yaw);
        let (ls, lc) = yaw.sin_cos();
        assert!((s - ls).abs() <= f32::EPSILON && (c - lc).abs() <= f32::EPSILON, "{yaw}");
        let d = direction(yaw, 1.0, 0.0);
        assert_eq!(d, Vec3::new(s, 0.0, -c).normalize(), "{yaw}");
    }
    assert_eq!(walkable(45.0), 45f32.to_radians().cos());
    assert_eq!(walkable(0.0), 1.0);
}
