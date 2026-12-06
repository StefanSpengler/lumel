//! Builds the one-line JSON objects the headless commands print. Nested
//! arrays and objects are built separately and added with [`JsonLine::raw`].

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

    /// A number with two decimals (times, frame rates). Not-a-number becomes `null`.
    pub fn num(mut self, key: &str, value: f64) -> Self {
        self.key(key);
        self.out.push_str(&number(value));
        self
    }

    /// An array of numbers with two decimals.
    pub fn nums(self, key: &str, values: &[f64]) -> Self {
        let items: Vec<String> = values.iter().map(|&v| number(v)).collect();
        self.raw(key, &format!("[{}]", items.join(",")))
    }

    /// An array of whole numbers.
    pub fn ints(self, key: &str, values: &[usize]) -> Self {
        let items: Vec<String> = values.iter().map(usize::to_string).collect();
        self.raw(key, &format!("[{}]", items.join(",")))
    }

    /// An array of strings.
    pub fn strs(self, key: &str, values: &[&str]) -> Self {
        let items: Vec<String> = values.iter().map(|v| quote(v)).collect();
        self.raw(key, &format!("[{}]", items.join(",")))
    }

    /// A string, or `null` when there is none.
    pub fn opt_str(self, key: &str, value: Option<&str>) -> Self {
        match value {
            Some(v) => self.str(key, v),
            None => self.null(key),
        }
    }

    pub fn null(self, key: &str) -> Self {
        self.raw(key, "null")
    }

    /// Already-built JSON (an array or object, see [`array`]) as the value.
    pub fn raw(mut self, key: &str, json: &str) -> Self {
        self.key(key);
        self.out.push_str(json);
        self
    }

    /// Adds every key of `other` after this line's keys, in order.
    pub fn append(mut self, other: JsonLine) -> Self {
        let body = &other.out[1..];
        if !body.is_empty() {
            if self.out.len() > 1 {
                self.out.push(',');
            }
            self.out.push_str(body);
        }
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

/// A JSON array of already-built JSON values (for example finished [`JsonLine`]s).
pub fn array(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(","))
}

fn number(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.2}")
    } else {
        "null".into()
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
    fn nested_arrays_objects_and_nulls() {
        let inner = JsonLine::start().ints("box", &[1, 2]).null("none").finish();
        let line = JsonLine::start().nums("p", &[1.0, -0.5]).raw("list", &array([inner.clone(), inner])).finish();
        assert_eq!(line, r#"{"p":[1.00,-0.50],"list":[{"box":[1,2],"none":null},{"box":[1,2],"none":null}]}"#);
        assert_eq!(JsonLine::start().num("x", f64::NAN).finish(), r#"{"x":null}"#);
        assert_eq!(array(Vec::new()), "[]");
        let words =
            JsonLine::start().strs("k", &["W", "a\"b"]).strs("e", &[]).opt_str("n", None).opt_str("s", Some("x"));
        assert_eq!(words.finish(), r#"{"k":["W","a\"b"],"e":[],"n":null,"s":"x"}"#);
    }

    #[test]
    fn escapes_windows_paths_quotes_and_control_characters() {
        assert_eq!(quote(r#"C:\a "b".png"#), r#""C:\\a \"b\".png""#);
        assert_eq!(quote("tab\there"), r#""tab\u0009here""#);
    }
}
