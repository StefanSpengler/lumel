//! The check's type rules, shared with the VM's messages: what an operator
//! gives for two value types, which values a condition takes, and the
//! closest known name for a "did you mean".

use super::ast::BinOp;
use super::host::Type;

/// The type `a OP b` gives, or (what, fix) when those types can't go
/// together. `Any` on either side gives the loosest answer.
pub fn binary(op: BinOp, a: Type, b: Type) -> Result<Type, (String, String)> {
    use Type::{Any, Bool, Number as N, Text, Vec as V};
    let bad = |fix: &str| Err((format!("can't {} a {} and a {}", verb(op), a.name(), b.name()), fix.to_string()));
    match op {
        BinOp::Eq | BinOp::Ne => Ok(Bool),
        BinOp::Concat => match (a, b) {
            (Text | N | Any, Text | N | Any) => Ok(Text),
            _ => bad("only text and numbers join with ..; turn other values into text with str(x)"),
        },
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => match (a, b) {
            (N, N) | (Text, Text) | (Any, N | Text | Any) | (N | Text, Any) => Ok(Bool),
            _ => bad("compare two numbers or two texts"),
        },
        BinOp::Add | BinOp::Sub => match (a, b) {
            (N, N) => Ok(N),
            (V, V) => Ok(V),
            (Text, _) | (_, Text) if op == BinOp::Add => bad("join text with ..: \"score \" .. n"),
            (Any, N | V | Any) | (N | V, Any) => Ok(if a == V || b == V { V } else { Any }),
            _ => bad("add numbers to numbers and vecs to vecs"),
        },
        BinOp::Mul => match (a, b) {
            (N, N) => Ok(N),
            (V, N) | (N, V) => Ok(V),
            (Any, N | V | Any) | (N | V, Any) => Ok(Any),
            _ => bad("multiply numbers, or a vec by a number (dot and cross for two vecs)"),
        },
        BinOp::Div => match (a, b) {
            (N, N) => Ok(N),
            (V, N) => Ok(V),
            (Any, N | Any) | (N | V, Any) => Ok(Any),
            _ => bad("divide numbers, or a vec by a number"),
        },
        BinOp::Mod => match (a, b) {
            (N, N) => Ok(N),
            (Any, N | Any) | (N, Any) => Ok(N),
            _ => bad("% takes two numbers"),
        },
    }
}

fn verb(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "add",
        BinOp::Sub => "subtract",
        BinOp::Mul => "multiply",
        BinOp::Div => "divide",
        BinOp::Mod => "take % of",
        BinOp::Concat => "join",
        _ => "compare",
    }
}

/// Whether a value of type `t` may be a condition (`if`, `while`, `not`):
/// true, false, nil, objects and functions. Numbers, texts, lists, maps and
/// vecs are an error, so `if count then` can't silently mean "not zero".
pub fn condition_ok(t: Type) -> bool {
    matches!(t, Type::Any | Type::Bool | Type::Nil | Type::Object | Type::Function)
}

/// The fix for a condition of type `t`.
pub fn condition_fix(t: Type) -> &'static str {
    match t {
        Type::Number => "compare it: if n != 0 then",
        Type::Text => "compare it: if name != \"\" then",
        Type::List | Type::Map => "if len(x) > 0 then, or if x != nil then",
        _ => "compare it, or test x != nil",
    }
}

/// Edit distance between two words: letters added, removed, changed or
/// two neighbours swapped, ignoring case.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().map(|c| c.to_ascii_lowercase()).collect();
    let b: Vec<char> = b.chars().map(|c| c.to_ascii_lowercase()).collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

/// The candidate closest to `word`, if one is close enough to be a typo.
pub fn closest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let limit = (word.chars().count() / 3).clamp(1, 3);
    let mut best: Option<(usize, &str)> = None;
    for c in candidates {
        let d = distance(word, c);
        if d <= limit && best.map_or(true, |(bd, _)| d < bd) {
            best = Some((d, c));
        }
    }
    best.map(|(_, c)| c)
}

/// " (did you mean X?)" or nothing.
pub fn did_you_mean<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> String {
    closest(word, candidates).map_or(String::new(), |c| format!(" (did you mean {c}?)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closest_finds_typos_only() {
        assert_eq!(closest("scroe", ["score", "speed"]), Some("score"));
        assert_eq!(closest("colr", ["color", "at"]), Some("color"));
        assert_eq!(closest("xyz", ["color"]), None);
        assert_eq!(distance("kitten", "sitting"), 3);
    }

    #[test]
    fn operators_know_their_types() {
        assert_eq!(binary(BinOp::Add, Type::Vec, Type::Vec), Ok(Type::Vec));
        assert_eq!(binary(BinOp::Mul, Type::Number, Type::Vec), Ok(Type::Vec));
        assert!(binary(BinOp::Add, Type::Text, Type::Number).unwrap_err().1.contains(".."));
        assert_eq!(binary(BinOp::Concat, Type::Any, Type::Number), Ok(Type::Text));
        assert!(binary(BinOp::Lt, Type::Vec, Type::Number).is_err());
    }
}
