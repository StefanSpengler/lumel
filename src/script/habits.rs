//! Habits from Lua, Luau, Python and C-like languages that this language
//! doesn't have, each with the way to write it here. The lexer turns the
//! symbols into `Tok::Habit`, the parser reports them where they appear,
//! and the check reports the words when a script uses one as a name it
//! never declared. `lumel help script` prints the table.

use super::Problem;

/// (what was written, what to write instead).
pub const HABITS: [(&str, &str); 40] = [
    ("~=", "not equal is !=: a != b"),
    ("#", "the length is len(x); comments start with --"),
    ("!", "write not x"),
    ("&&", "write a and b"),
    ("||", "write a or b"),
    (":", "no methods: call f(obj, x), not obj:f(x); end an if with then, not :"),
    ("+=", "write x = x + 1"),
    ("-=", "write x = x - 1"),
    ("*=", "write x = x * 2"),
    ("/=", "write x = x / 2"),
    ("++", "write x = x + 1"),
    ("**", "write pow(a, b)"),
    ("^", "write pow(a, b)"),
    ("//", "write floor(a / b); comments start with --"),
    (";", "end a statement with the end of its line, no ;"),
    ("~", "not equal is !="),
    ("--[[", "no block comments: start each line with --"),
    ("pairs", "for key in map do ... map[key] ... end (keys in the order they were added)"),
    ("ipairs", "for item in list do ... end, or for i = 1, len(list) do ... list[i] ... end"),
    ("setmetatable", "no metatables: keep data in maps and pass them to functions"),
    ("getmetatable", "no metatables: keep data in maps and pass them to functions"),
    ("elif", "write elseif"),
    ("def", "write function name(a, b) ... end"),
    ("None", "write nil"),
    ("null", "write nil"),
    ("True", "write true"),
    ("False", "write false"),
    ("continue", "no continue: put the rest of the loop inside an if"),
    ("repeat", "write while true do ... if done then break end end"),
    ("until", "write while true do ... if done then break end end"),
    ("goto", "no goto: use while, break and functions"),
    ("math", "built-ins have no prefix: math.floor(x) is floor(x), math.random() is random()"),
    ("string", "built-ins have no prefix: string.len(s) is len(s), tostring is str"),
    ("table", "built-ins have no prefix: table.insert(t, x) is push(t, x), table.remove is remove"),
    ("tostring", "write str(x)"),
    ("tonumber", "write num(text)"),
    ("this", "the object the script is attached to is self"),
    ("var", "write local x = 1"),
    ("let", "write local x = 1"),
    ("require", "one script is one file; share state through object properties and emit"),
];

/// The fix for a habit, if `written` is one.
pub fn fix(written: &str) -> Option<&'static str> {
    HABITS.iter().find(|h| h.0 == written).map(|h| h.1)
}

/// The problem for a habit written at `line` (`written` must be in [`HABITS`]).
pub fn problem(line: u32, written: &str) -> Problem {
    let fix = fix(written).unwrap_or("see lumel help script");
    Problem::error(line, "habit", format!("'{written}' is from another language"), fix)
}
