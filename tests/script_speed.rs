//! (ignored) How fast scripts run: nanoseconds per VM instruction on a
//! loop-heavy and a call-heavy script, and the cost of 200 small handlers
//! in one step. Median of 9 runs each.
//! `cargo test --release --test script_speed -- --ignored --nocapture`

use lumel::script::fake::FakeWorld;
use lumel::script::host::SCHEMA;
use lumel::script::{compile, Host, Script};
use std::rc::Rc;
use std::time::Instant;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// (ns per instruction, instructions) for the script's `on_start`.
fn per_instruction(source: &str) -> (f64, u64) {
    let (program, problems) = compile("speed", source, &SCHEMA);
    let program = Rc::new(program.unwrap_or_else(|| panic!("{problems:?}")));
    let mut world = FakeWorld::with(&["door"]);
    let mut script = Script::new(program, None);
    script.start(&mut world, 1000).unwrap();
    let mut times = Vec::new();
    for _ in 0..9 {
        let t = Instant::now();
        script.handle("start", &[], &mut world, u64::MAX).unwrap();
        times.push(t.elapsed().as_secs_f64() * 1e9 / script.used() as f64);
    }
    (median(times), script.used())
}

#[test]
#[ignore]
fn script_speed() {
    let loops = "function on_start()\n  local s = 0\n  for i = 1, 2000000 do\n    s = s + i * 2 % 7\n  end\n  local n = 0\n  while n < 1000000 do\n    n = n + 1\n  end\nend";
    let calls = "function add(a, b)\n  return a + b\nend\nfunction on_start()\n  local s = 0\n  for i = 1, 1000000 do\n    s = add(s, i)\n  end\nend";
    let mixed = "local xs = []\nfunction on_start()\n  for i = 1, 200000 do\n    push(xs, vec(i, 0, 0) * 2)\n    local m = {a = i}\n    xs[len(xs)] = m.a + sin(i)\n  end\n  xs = []\nend";
    for (name, src) in [("loop-heavy", loops), ("call-heavy", calls), ("lists, maps, vecs, built-ins", mixed)] {
        let (ns, count) = per_instruction(src);
        println!("{name}: {ns:.2} ns per instruction ({count} instructions a run)");
    }

    // 200 objects with a small on_step: first one that only counts (the
    // VM's own cost per handler call), then one that reads and sets a property.
    handlers("200 counting handlers", "local count = 0\nfunction on_step()\n  count = count + 1\nend");
    let small ="local count = 0\nfunction on_step()\n  count = count + 1\n  if count % 2 == 0 then\n    self.at = self.at + vec(0, 0.01, 0)\n  end\nend";
    handlers("200 handlers moving their object (the test world's lookups and log included)", small);
}

/// The median time of one step that runs `on_step` of 200 scripts.
fn handlers(name: &str, small: &str) {
    let (program, _) = compile("small", small, &SCHEMA);
    let program = Rc::new(program.unwrap());
    let names: Vec<String> = (0..200).map(|i| format!("thing {i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut world = FakeWorld::with(&refs);
    let mut scripts: Vec<Script> = names
        .iter()
        .map(|n| {
            let me = world.find(n);
            let mut s = Script::new(program.clone(), me);
            s.start(&mut world, 1000).unwrap();
            s
        })
        .collect();
    let mut times = Vec::new();
    for _ in 0..9 {
        let t = Instant::now();
        for _ in 0..100 {
            for s in &mut scripts {
                s.handle("step", &[], &mut world, 10_000).unwrap();
            }
            world.log.clear();
        }
        times.push(t.elapsed().as_secs_f64() * 1e6 / 100.0);
    }
    println!("{name}: {:.1} us per step", median(times));
}
