//! Golden programs: each prints (or changes the world) and the log must be exact.

use super::{run, run_in, world};
use crate::script::value::Value;
use crate::script::{Host, Script};

#[test]
fn numbers_text_and_operators() {
    let src = r#"
print(1 + 2 * 3, 7 / 2, 7 % 3, -7 % 3, 2 - 5, 0.1 + 0.2)
print("a" .. "b" .. 1 .. 2.5, "q\"uote")
print(1 < 2, 2 <= 2, 3 > 4, 4 >= 4, "a" < "b", 1 == 1, 1 != 1, "x" == "x", nil == nil, 1 == "1")
print(not true, not nil, true and 1, false and 1, nil or 5, 3 or 5)
print(pi, floor(2.7), ceil(2.1), round(-2.5), abs(-3), min(1, 2), max(1, 2), clamp(5, 0, 1))
print(sqrt(16), pow(2, 10), sin(0), cos(0), atan2(1, 1) * 4 == pi, exp(0), log(1))
print(str(1e20), str(0.00001), num(" 42 "), num("x"), type(nil), type(print == nil))
"#;
    let want = "\
7 3.5 1 2 -3 0.30000000000000004
ab12.5 q\"uote
true true false true true true false true true false
false true 1 false 5 3
3.141592653589793 2 3 -3 3 1 2 1
4 1024 0 1 true 1 0
1e20 1e-5 42 nil nil bool";
    assert_eq!(run(&src.replace("print == nil", "true")), want);
}

#[test]
fn control_flow() {
    let src = r#"
local n = 0
while true do
  n = n + 1
  if n == 2 then print("two") elseif n == 3 then print("three") else print("other", n) end
  if n >= 4 then break end
end
for i = 1, 3 do print("i", i) end
for i = 3, 1, -1 do print("down", i) end
for i = 0, 1, 0.5 do print("half", i) end
for i = 5, 1 do print("never") end
for x in ["a", "b"] do print(x) end
for k in {z = 1, a = 2, m = 3} do print(k) end
"#;
    let want =
        "other 1\ntwo\nthree\nother 4\ni 1\ni 2\ni 3\ndown 3\ndown 2\ndown 1\nhalf 0\nhalf 0.5\nhalf 1\na\nb\nz\na\nm";
    assert_eq!(run(src), want);
}

#[test]
fn functions_globals_and_recursion() {
    let src = r#"
local count = 10
function fib(n)
  if n < 2 then return n end
  return fib(n - 1) + fib(n - 2)
end
function twice(f, x) return f(f(x)) end
function inc(x) return x + 1 end
function bump() count = count + 1 end
function on_start()
  bump()
  print(fib(15), twice(inc, 5), count, later())
end
function later() return "later" end
"#;
    assert_eq!(run(src), "610 7 11 later");
}

#[test]
fn lists_and_maps() {
    let src = r#"
local xs = [1, 2]
push(xs, 3)
xs[len(xs) + 1] = 4
insert(xs, 1, 0)
print(xs, len(xs), pop(xs), remove(xs, 1), xs, has(xs, 2), has(xs, 9))
local m = {b = 1, a = 2}
m["c d"] = 3
m.e = [m.b]
m.a = nil
print(m, keys(m), has(m, "b"), m.missing, len(m), remove(m, "b"), m)
local nested = [[1, [2]], {k = "v"}]
print(nested, nested[1][2][1])
local same = xs
push(same, 9)
print(xs == same, xs == [1, 2, 3, 9], len(xs))
"#;
    // Lists and maps are shared, so xs and m print as they are after the
    // calls to their right have changed them (values are worked out first).
    let want = "\
[1, 2, 3] 5 4 0 [1, 2, 3] true false
{[\"c d\"] = 3, e = [1]} [\"b\", \"c d\", \"e\"] true nil 3 1 {[\"c d\"] = 3, e = [1]}
[[1, [2]], {k = \"v\"}] 2
true false 4";
    assert_eq!(run(src), want);
}

#[test]
fn vecs() {
    let src = r#"
local a = vec(1, 2, 3)
local b = vec(0, 1, 0)
print(a + b, a - b, a * 2, 2 * a, a / 2, -a, a.x, a.y + a.z)
print(length(vec(3, 4, 0)), normalize(vec(0, 5, 0)), dot(a, b), cross(vec(1, 0, 0), b), a == vec(1, 2, 3))
"#;
    let want = "\
vec(1, 3, 3) vec(1, 1, 3) vec(2, 4, 6) vec(2, 4, 6) vec(0.5, 1, 1.5) vec(-1, -2, -3) 1 5
5 vec(0, 1, 0) 2 vec(0, 0, 1) true";
    assert_eq!(run(src), want);
}

#[test]
fn the_world_through_the_host() {
    let src = r#"
function on_start()
  local coin = find("COIN")
  print(self, coin, find("nothing"), alive(coin), alive(nil), self.name, coin.at)
  self.at = vec(1, 2, 3)
  set(coin, "color", vec(1, 0, 0), 1.5, "out")
  print(get(self, "at"), coin.color)
  local copy = spawn("coin", self)
  print(copy.at, copy.color)
  attach(copy, self)
  detach(copy)
  destroy(copy)
  print(alive(copy), step(), held("jump"), pressed("jump"), held("fire"))
  emit("door_opened", self, 2)
end
"#;
    let mut w = world();
    w.step = 120;
    w.held.push("jump".into());
    let log = run_in(&mut w, src).unwrap();
    let want = "\
door coin nil true false door vec(0, 0, 0)
> set door.at = vec(1, 2, 3) over 0 linear
> set coin.color = vec(1, 0, 0) over 1.5 out
vec(1, 2, 3) vec(1, 0, 0)
> spawn coin #3
vec(1, 2, 3) vec(1, 0, 0)
> attach coin #3 to door
> detach coin #3
> destroy coin #3
false 120 true false false
> emit door_opened(door, 2)";
    assert_eq!(log, want);
}

#[test]
fn handlers_get_the_event_values() {
    let src =
        "function on_touched(other) print(\"touched by\", other.name) end\nfunction on_timer(name) print(name) end";
    let mut w = world();
    let me = w.find("door");
    let player = w.find("player").unwrap();
    let mut script = Script::new(super::program(src), me);
    script.start(&mut w, 100).unwrap();
    assert!(script.handle("touched", &[Value::Obj(player)], &mut w, 100).unwrap());
    assert!(
        script.handle("timer", &[Value::text("tick"), Value::Nil], &mut w, 100).unwrap(),
        "extra values are dropped"
    );
    assert!(script.handle("timer", &[], &mut w, 100).unwrap(), "missing ones are nil");
    assert!(!script.handle("collected", &[], &mut w, 100).unwrap());
    assert!(script.handles("touched") && !script.handles("step"));
    assert_eq!(w.text(), "touched by player\ntick\nnil");
}

#[test]
fn and_or_into_a_local_keep_the_old_value_until_the_end() {
    let src = "local x = 1\nlocal y = nil\nx = y and x\nprint(x)\nlocal a = false\na = a or a\nprint(a)\nlocal b = 2\nb = b and b + 1\nprint(b)";
    assert_eq!(run(src), "nil\nfalse\n3");
}

#[test]
fn random_follows_the_seed() {
    let src = "print(random(), random_int(1, 6), random_int(1, 6), random_int(-3, -3))";
    let one = run(src);
    assert_eq!(one, run(src));
    let mut w = world();
    w.seed = 2;
    assert_ne!(one, run_in(&mut w, src).unwrap());
    let parts: Vec<f64> = one.split(' ').map(|s| s.parse().unwrap()).collect();
    assert!((0.0..1.0).contains(&parts[0]) && (1.0..=6.0).contains(&parts[1]) && parts[3] == -3.0, "{one}");
}

#[test]
fn printing_functions_and_text_nesting() {
    let src = "function f() end\nprint(f, [\"a\", f], str({x = vec(1, 2, 3)}))";
    assert_eq!(run(src), "function f [\"a\", function f] {x = vec(1, 2, 3)}");
}
