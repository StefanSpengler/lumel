//! Builds the one-line JSON objects that `shot` and `bench` print.

pub struct JsonLine {
    out: String,
}

impl JsonLine {
    pub fn start() -> Self {
        Self { out: String::from("{") }
    }

    pub fn str(mut self, key: &str, value: &str) -> Self {
        self.key(key);
        self.out.push_str(&quote(value));
        self
    }

    pub fn int(mut self, key: &str, value: usize) -> Self {
        self.key(key);
        self.out.push_str(&value.to_string());
        self
    }

    pub fn bool(mut self, key: &str, value: bool) -> Self {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
        self
    }

    /// A number with two decimals (times, frame rates).
    pub fn num(mut self, key: &str, value: f64) -> Self {
        self.key(key);
        self.out.push_str(&format!("{value:.2}"));
        self
    }

    pub fn finish(mut self) -> String {
        self.out.push('}');
        self.out
    }

    fn key(&mut self, key: &str) {
        if self.out.len() > 1 {
            self.out.push(',');
        }
        self.out.push_str(&quote(key));
        self.out.push(':');
    }
}

/// A JSON string literal, quotes and escapes included.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_an_object_with_every_kind_of_value() {
        let line = JsonLine::start().str("a", "x").int("b", 3).bool("c", true).num("d", 1.005).finish();
        assert_eq!(line, r#"{"a":"x","b":3,"c":true,"d":1.00}"#);
        assert_eq!(JsonLine::start().finish(), "{}");
    }

    #[test]
    fn escapes_windows_paths_quotes_and_control_characters() {
        assert_eq!(quote(r#"C:\a "b".png"#), r#""C:\\a \"b\".png""#);
        assert_eq!(quote("tab\there"), r#""tab\u0009here""#);
    }
}
