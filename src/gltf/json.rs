//! A small strict JSON reader (RFC 8259) for the glTF JSON chunk: objects,
//! arrays, strings with every escape, numbers, `true`, `false`, `null`. Any
//! deviation is an error naming its byte offset. Hostile input is bounded:
//! nesting deeper than [`MAX_DEPTH`] is refused (no stack overflow), every
//! value costs at least one byte of input (no blow-up), and a key twice in
//! one object is refused (glTF 2.0 §5 asks for unique keys; a second one
//! would silently win in other readers).

/// A JSON value. Objects keep their keys in file order.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

/// How deep arrays and objects may nest (glTF needs about 6).
pub const MAX_DEPTH: usize = 64;

impl Json {
    /// The value of `key` in an object (`None` for a missing key or a non-object).
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// The items of an array (`None` for anything else).
    pub fn items(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(items) => Some(items),
            _ => None,
        }
    }
}

/// Parses `bytes` as one JSON value (UTF-8; a leading byte order mark is skipped).
pub fn parse(bytes: &[u8]) -> Result<Json, String> {
    let skip = if bytes.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 };
    if let Err(e) = std::str::from_utf8(&bytes[skip..]) {
        return Err(format!("JSON byte {}: not UTF-8 text", skip + e.valid_up_to()));
    }
    let mut r = Reader { bytes, at: skip };
    let value = r.value(0)?;
    r.space();
    match r.at < bytes.len() {
        true => Err(r.error("more after the end of the JSON value")),
        false => Ok(value),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn error(&self, what: &str) -> String {
        format!("JSON byte {}: {what}", self.at)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        self.space();
        match self.peek() == Some(byte) {
            true => {
                self.at += 1;
                Ok(())
            }
            false => Err(self.error(&format!("expected '{}'", byte as char))),
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        self.space();
        match self.peek() {
            Some(b'{' | b'[') if depth >= MAX_DEPTH => Err(self.error(&format!("nested deeper than {MAX_DEPTH}"))),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => self.string().map(Json::Str),
            Some(b'-' | b'0'..=b'9') => self.number().map(Json::Num),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'n') => self.word("null", Json::Null),
            Some(_) => Err(self.error("expected a value")),
            None => Err(self.error("the file ends where a value should be")),
        }
    }

    fn word(&mut self, word: &str, value: Json) -> Result<Json, String> {
        match self.bytes[self.at..].starts_with(word.as_bytes()) {
            true => {
                self.at += word.len();
                Ok(value)
            }
            false => Err(self.error("expected a value")),
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, String> {
        self.at += 1;
        let mut fields: Vec<(String, Json)> = Vec::new();
        // A set, so an object with very many keys is checked in linear time.
        let mut keys = std::collections::HashSet::new();
        self.space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Json::Obj(fields));
        }
        loop {
            self.space();
            let start = self.at;
            if self.peek() != Some(b'"') {
                return Err(self.error("expected a key in quotes"));
            }
            let key = self.string()?;
            if !keys.insert(key.clone()) {
                return Err(format!("JSON byte {start}: the key \"{key}\" is there twice in one object"));
            }
            self.expect(b':')?;
            let value = self.value(depth + 1)?;
            fields.push((key, value));
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Json::Obj(fields));
                }
                _ => return Err(self.error("expected ',' or '}'")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json, String> {
        self.at += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err(self.error("expected ',' or ']'")),
            }
        }
    }

    /// `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`, as RFC 8259 §6 has it.
    fn number(&mut self) -> Result<f64, String> {
        let start = self.at;
        let digits = |r: &mut Self| {
            let from = r.at;
            while matches!(r.peek(), Some(b'0'..=b'9')) {
                r.at += 1;
            }
            r.at > from
        };
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                digits(self);
            }
            _ => return Err(self.error("a number needs a digit here")),
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if !digits(self) {
                return Err(self.error("a number needs a digit after '.'"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if !digits(self) {
                return Err(self.error("a number needs a digit in its exponent"));
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.at]).expect("ASCII digits");
        let n: f64 = text.parse().map_err(|_| format!("JSON byte {start}: bad number"))?;
        match n.is_finite() {
            true => Ok(n),
            false => Err(format!("JSON byte {start}: the number {text} is too big")),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let start = self.at;
            while matches!(self.peek(), Some(b) if b != b'"' && b != b'\\' && b >= 0x20) {
                self.at += 1;
            }
            out.push_str(std::str::from_utf8(&self.bytes[start..self.at]).expect("checked UTF-8 at the start"));
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.at += 1;
                    let c = self.escape()?;
                    out.push(c);
                }
                Some(_) => return Err(self.error("a control character must be escaped in a string")),
                None => return Err(self.error("the file ends inside a string")),
            }
        }
    }

    fn escape(&mut self) -> Result<char, String> {
        let c = self.peek().ok_or_else(|| self.error("the file ends inside a string"))?;
        self.at += 1;
        Ok(match c {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let first = self.hex4()?;
                if (0xD800..0xDC00).contains(&first) {
                    // A high surrogate must be followed by a low one (RFC 8259 §7).
                    if !self.bytes[self.at..].starts_with(b"\\u") {
                        return Err(self.error("a \\u surrogate pair is cut in half"));
                    }
                    self.at += 2;
                    let second = self.hex4()?;
                    if !(0xDC00..0xE000).contains(&second) {
                        return Err(self.error("a \\u surrogate pair is cut in half"));
                    }
                    char::from_u32(0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)).expect("a valid pair")
                } else {
                    char::from_u32(first).ok_or_else(|| self.error("a lone \\u surrogate"))?
                }
            }
            _ => return Err(format!("JSON byte {}: unknown escape '\\{}'", self.at - 1, c as char)),
        })
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let digits = self.bytes.get(self.at..self.at + 4).ok_or_else(|| self.error("\\u needs 4 hex digits"))?;
        let text = std::str::from_utf8(digits).map_err(|_| self.error("\\u needs 4 hex digits"))?;
        let value = u32::from_str_radix(text, 16).map_err(|_| self.error("\\u needs 4 hex digits"))?;
        if text.starts_with(['+', '-']) {
            return Err(self.error("\\u needs 4 hex digits"));
        }
        self.at += 4;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_kind_of_value() {
        let v =
            parse(br#" {"a": [1, -2.5e2, 0, true, false, null], "b": {"c": "x\"\\\/\b\f\n\r\t\u00e9\ud83d\ude00"}} "#)
                .unwrap();
        let a = v.get("a").unwrap().items().unwrap();
        assert_eq!(a[..3], [Json::Num(1.0), Json::Num(-250.0), Json::Num(0.0)]);
        assert_eq!(a[3..], [Json::Bool(true), Json::Bool(false), Json::Null]);
        assert_eq!(v.get("b").unwrap().get("c"), Some(&Json::Str("x\"\\/\u{8}\u{c}\n\r\té😀".into())));
        assert!(matches!(&v, Json::Obj(f) if f[0].0 == "a" && f[1].0 == "b"), "keys keep their file order");
        assert_eq!(parse("\u{feff}[]".as_bytes()), Ok(Json::Arr(vec![])), "a byte order mark is skipped");
    }

    #[test]
    fn refuses_what_rfc_8259_refuses_with_its_byte_offset() {
        let cases: [(&[u8], &str); 16] = [
            (b"[01]", "byte 2: expected ',' or ']'"),
            (b"[1.]", "byte 3: a number needs a digit after '.'"),
            (b"[1e]", "byte 3: a number needs a digit in its exponent"),
            (b"[+1]", "byte 1: expected a value"),
            (b"[1,]", "byte 3: expected a value"),
            (b"{\"a\":1,}", "byte 7: expected a key in quotes"),
            (b"{\"a\":1,\"a\":2}", "byte 7: the key \"a\" is there twice"),
            (b"[\"a\tb\"]", "byte 3: a control character must be escaped"),
            (b"[\"\\x\"]", "byte 3: unknown escape '\\x'"),
            (b"[\"\\ud800\"]", "a \\u surrogate pair is cut in half"),
            (b"[\"\\udc00\"]", "a lone \\u surrogate"),
            (b"[tru]", "byte 1: expected a value"),
            (b"[1] x", "byte 4: more after the end"),
            (b"[1e999]", "byte 1: the number 1e999 is too big"),
            (b"[\"\xff\"]", "byte 2: not UTF-8"),
            (b"[\"abc", "byte 5: the file ends inside a string"),
        ];
        for (text, wanted) in cases {
            let err = parse(text).unwrap_err();
            assert!(err.contains(wanted), "{}: {err}", String::from_utf8_lossy(text));
        }
    }

    #[test]
    fn deep_nesting_is_refused_not_overflowed() {
        let deep = "[".repeat(100_000);
        assert!(parse(deep.as_bytes()).unwrap_err().contains("nested deeper than 64"));
        let ok = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse(ok.as_bytes()).is_ok(), "exactly the limit is fine");
    }
}
