//! A save file as text, and the one way a value is written in it (scene
//! files' `value` lines use the same). Reading only reads values: no line
//! runs anything, and a text that looks like a script is just a text.
//!
//! ```text
//! lumel save 1
//! game coins
//! save_version 2
//! scene rooms/hall
//! value best 12.5
//! value name "Ann \"the\" 2nd\nline two"
//! value won true
//! check 9f0c3a1d2b4e5f60
//! ```
//!
//! `check` is the 64-bit FNV-1a hash of every byte above it. Numbers are
//! Rust's shortest text that reads back to the same `f64` bits (`1e300`
//! when that is shorter than its digits); texts are
//! quoted with `\"`, `\\`, `\n`, `\r`, `\t` and `\u{HEX}` for other control
//! characters (anything else, unicode too, as it is); bools are `true` and
//! `false`. Values come sorted by name, one each.

use super::{Save, Saved};

/// The first line of every save file this engine writes.
pub const HEADER: &str = "lumel save 1";

/// The 64-bit FNV-1a hash of `bytes`.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// A value as a save file or a scene's `value` line writes it.
pub fn value_text(v: &Saved) -> String {
    match v {
        // Very big and very small numbers in their short form (1e300, not 301 digits).
        Saved::Num(x) => Some(format!("{x}")).filter(|t| t.len() <= 24).unwrap_or_else(|| format!("{x:e}")),
        Saved::Bool(b) => b.to_string(),
        Saved::Text(s) => quote(s),
    }
}

/// `s` in quotes, escaped so that it reads back exactly and stays on one line.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Reads a value written by [`value_text`]: a quoted text, `true`, `false`
/// or a number. `Err` says what is wrong.
pub fn read_value(s: &str) -> Result<Saved, String> {
    match s {
        "true" => return Ok(Saved::Bool(true)),
        "false" => return Ok(Saved::Bool(false)),
        _ => {}
    }
    if let Some(inner) = s.strip_prefix('"') {
        let inner = inner.strip_suffix('"').ok_or("a text needs its closing quote")?;
        return unquote(inner).map(Saved::Text);
    }
    let x: f64 = s.parse().map_err(|_| format!("'{s}' is not a number, a \"text\", true or false"))?;
    Ok(Saved::Num(x))
}

/// The text inside quotes, escapes undone.
fn unquote(inner: &str) -> Result<String, String> {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Err("a quote inside a text is written \\\"".into()),
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let rest: String = chars.by_ref().take_while(|&c| c != '}').collect();
                    let hex = rest.strip_prefix('{').ok_or("\\u is written \\u{HEX}")?;
                    let code = u32::from_str_radix(hex, 16).map_err(|_| format!("'{hex}' is not hex"))?;
                    out.push(char::from_u32(code).ok_or(format!("{code:x} is not a character"))?);
                }
                other => return Err(format!("'\\{}' is not an escape", other.map_or(String::new(), String::from))),
            },
            c => out.push(c),
        }
    }
    Ok(out)
}

/// The whole file for `save`, ending with its `check` line.
pub fn write(save: &Save) -> String {
    let mut body = format!("{HEADER}\ngame {}\nsave_version {}\nscene {}\n", save.game, save.version, save.scene);
    for (name, v) in &save.values {
        body += &format!("value {name} {}\n", value_text(v));
    }
    let hash = fnv1a(body.as_bytes());
    body + &format!("check {hash:016x}\n")
}

/// Reads a whole save file. `Err` says what is wrong (a bad check: the file
/// was cut short or changed); nothing in it is ever run.
pub fn read(text: &str) -> Result<Save, String> {
    let at = text.rfind("check ").ok_or("it has no check line (cut short?)")?;
    let (body, check) = text.split_at(at);
    let check = check.trim_end_matches(['\n', '\r']);
    let want = u64::from_str_radix(check.trim_start_matches("check "), 16).map_err(|_| "its check line is broken")?;
    if !body.is_empty() && !body.ends_with('\n') || fnv1a(body.as_bytes()) != want || check.contains('\n') {
        return Err("its check does not match (cut short or changed)".into());
    }
    let mut lines = body.lines();
    if lines.next() != Some(HEADER) {
        return Err(format!("it does not start with '{HEADER}'"));
    }
    let mut field = |key: &str| -> Result<String, String> {
        let line = lines.next().unwrap_or("");
        line.strip_prefix(key).and_then(|r| r.strip_prefix(' ')).map(str::to_string).ok_or(format!("no {key} line"))
    };
    let game = field("game")?;
    let version = field("save_version")?;
    let version = version.parse().map_err(|_| format!("save_version '{version}' is not a whole number"))?;
    let scene = field("scene")?;
    let mut values: Vec<(String, Saved)> = Vec::new();
    for line in lines {
        let rest = line.strip_prefix("value ").ok_or(format!("'{line}' is not a value line"))?;
        let (name, v) = rest.split_once(' ').ok_or(format!("'{line}' has no value"))?;
        if !super::value_name(name) || values.last().is_some_and(|(last, _)| last.as_str() >= name) {
            return Err(format!("'{name}' is not a value name, or out of order"));
        }
        values.push((name.to_string(), read_value(v).map_err(|e| format!("value {name}: {e}"))?));
    }
    Ok(Save { game, version, scene, values })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(values: Vec<(&str, Saved)>) -> Save {
        let values = values.into_iter().map(|(n, v)| (n.to_string(), v)).collect();
        Save { game: "test".into(), version: 3, scene: "rooms/hall".into(), values }
    }

    #[test]
    fn numbers_texts_and_bools_read_back_exactly() {
        let texts =
            ["", "plain", "say \"hi\"", "back\\slash", "two\nlines\r\n", "tab\there", "\u{1}\u{7f}", "ünïcødé ✓ 漢字"];
        let mut values: Vec<(String, Saved)> =
            texts.iter().enumerate().map(|(i, t)| (format!("t{i}"), Saved::Text(t.to_string()))).collect();
        let numbers = [0.1, -0.0, 1.0 / 3.0, 1e300, -2.5e-310, f64::MAX, f64::MIN_POSITIVE, 123456789.0, f64::INFINITY];
        values.extend(numbers.iter().enumerate().map(|(i, &x)| (format!("n{i}"), Saved::Num(x))));
        values.extend([("yes".to_string(), Saved::Bool(true)), ("no".to_string(), Saved::Bool(false))]);
        values.sort_by(|a, b| a.0.cmp(&b.0));
        let s = Save { values, ..save(vec![]) };
        let text = write(&s);
        let back = read(&text).unwrap();
        assert_eq!(back.values.len(), s.values.len());
        for ((n, a), (m, b)) in s.values.iter().zip(&back.values) {
            assert_eq!(n, m);
            match (a, b) {
                (Saved::Num(x), Saved::Num(y)) => assert_eq!(x.to_bits(), y.to_bits(), "{n}"),
                _ => assert_eq!(a, b, "{n}"),
            }
        }
        assert_eq!((back.game, back.version, back.scene), ("test".into(), 3, "rooms/hall".into()));
        assert_eq!(text.lines().count(), 5 + s.values.len(), "one line per value: newlines are escaped");
        assert!(text.contains("value n3 1e300\n") && text.contains("value n0 0.1\n"), "{text}");
    }

    #[test]
    fn a_changed_or_cut_file_fails_its_check() {
        let text = write(&save(vec![("coins", Saved::Num(3.0))]));
        assert!(read(&text).is_ok());
        assert!(read(&text.replace("value coins 3", "value coins 9")).unwrap_err().contains("check"));
        assert!(read(&text[..text.len() / 2]).is_err());
        assert!(read("").is_err());
        assert!(read(&text.replace('\n', "\r\n")).is_err(), "line ends changed: the bytes differ");
    }

    #[test]
    fn script_looking_text_is_only_ever_a_text() {
        let evil = "\") end os.execute(\"rm\nvalue hacked true\ncheck 0000";
        let text = write(&save(vec![("note", Saved::Text(evil.into()))]));
        let back = read(&text).unwrap();
        assert_eq!(back.values, vec![("note".to_string(), Saved::Text(evil.into()))]);
        assert_eq!(text.matches("\ncheck ").count(), 1, "the text can't make a line of its own");
    }

    #[test]
    fn bad_values_say_what_is_wrong() {
        for bad in ["\"open", "maybe", "\"a\\qb\"", "\"\\u{zz}\"", "\"a\"b\""] {
            assert!(read_value(bad).is_err(), "{bad}");
        }
        assert_eq!(read_value("\"\\u{1f600}\"").unwrap(), Saved::Text("\u{1f600}".into()));
    }
}
