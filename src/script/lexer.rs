//! Text into tokens, each with its line. Words from other languages that a
//! script must not use (`~=`, `#`, `&&`, `:`, `+=`, ...) come out as
//! [`Tok::Habit`] so the parser can name the fix (`habits.rs`). A lexing
//! error stops at its line.

use super::habits;
use super::Problem;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Name(String),
    Num(f64),
    Str(String),
    And,
    Break,
    Do,
    Else,
    Elseif,
    End,
    False,
    For,
    Function,
    If,
    In,
    Local,
    Nil,
    Not,
    Or,
    Return,
    Then,
    True,
    While,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Dot,
    Assign,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Concat,
    /// Something another language writes that this one doesn't (the text as written).
    Habit(&'static str),
    Eof,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

/// The keyword a word is, if it is one.
pub fn keyword(word: &str) -> Option<Tok> {
    Some(match word {
        "and" => Tok::And,
        "break" => Tok::Break,
        "do" => Tok::Do,
        "else" => Tok::Else,
        "elseif" => Tok::Elseif,
        "end" => Tok::End,
        "false" => Tok::False,
        "for" => Tok::For,
        "function" => Tok::Function,
        "if" => Tok::If,
        "in" => Tok::In,
        "local" => Tok::Local,
        "nil" => Tok::Nil,
        "not" => Tok::Not,
        "or" => Tok::Or,
        "return" => Tok::Return,
        "then" => Tok::Then,
        "true" => Tok::True,
        "while" => Tok::While,
        _ => return None,
    })
}

/// How a token reads in a message.
pub fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Name(n) => format!("'{n}'"),
        Tok::Num(n) => format!("the number {}", super::value::number_text(*n)),
        Tok::Str(_) => "a text".into(),
        Tok::Habit(h) => format!("'{h}'"),
        Tok::Eof => "the end of the file".into(),
        other => format!("'{}'", spelling(other)),
    }
}

fn spelling(tok: &Tok) -> &'static str {
    const PUNCT: [(Tok, &str); 21] = [
        (Tok::LParen, "("),
        (Tok::RParen, ")"),
        (Tok::LBracket, "["),
        (Tok::RBracket, "]"),
        (Tok::LBrace, "{"),
        (Tok::RBrace, "}"),
        (Tok::Comma, ","),
        (Tok::Dot, "."),
        (Tok::Assign, "="),
        (Tok::Eq, "=="),
        (Tok::Ne, "!="),
        (Tok::Lt, "<"),
        (Tok::Le, "<="),
        (Tok::Gt, ">"),
        (Tok::Ge, ">="),
        (Tok::Plus, "+"),
        (Tok::Minus, "-"),
        (Tok::Star, "*"),
        (Tok::Slash, "/"),
        (Tok::Percent, "%"),
        (Tok::Concat, ".."),
    ];
    const WORDS: [&str; 19] = [
        "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local", "nil", "not",
        "or", "return", "then", "true", "while",
    ];
    if let Some((_, s)) = PUNCT.iter().find(|(t, _)| t == tok) {
        return s;
    }
    WORDS.iter().copied().find(|w| keyword(w).as_ref() == Some(tok)).unwrap_or("?")
}

fn error(line: u32, what: impl Into<String>, fix: impl Into<String>) -> Problem {
    Problem::error(line, "syntax", what, fix)
}

/// The tokens of `source`, ending with `Eof`, or the first lexing error.
pub fn lex(source: &str) -> Result<Vec<Token>, Problem> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut line = 1u32;
    let mut i = 0;
    let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
    while i < bytes.len() {
        let c = bytes[i];
        let push = |tokens: &mut Vec<Token>, tok| tokens.push(Token { tok, line });
        match c {
            b'\n' => {
                line += 1;
                i += 1;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            b'-' if at(i + 1) == b'-' => {
                if at(i + 2) == b'[' && at(i + 3) == b'[' {
                    return Err(habits::problem(line, "--[["));
                }
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'0'..=b'9' => {
                let start = i;
                if c == b'0' && matches!(at(i + 1), b'x' | b'X') {
                    return Err(error(line, "hex numbers aren't supported", "write the number in decimal"));
                }
                while at(i).is_ascii_digit() {
                    i += 1;
                }
                if at(i) == b'.' && at(i + 1) != b'.' {
                    i += 1;
                    while at(i).is_ascii_digit() {
                        i += 1;
                    }
                }
                if matches!(at(i), b'e' | b'E') {
                    let mark = i;
                    i += 1;
                    if matches!(at(i), b'+' | b'-') {
                        i += 1;
                    }
                    if !at(i).is_ascii_digit() {
                        i = mark;
                    }
                    while at(i).is_ascii_digit() {
                        i += 1;
                    }
                }
                if at(i).is_ascii_alphabetic() || at(i) == b'_' {
                    let word: String = source[start..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                    return Err(error(
                        line,
                        format!("'{word}' is not a number or a name"),
                        "names start with a letter",
                    ));
                }
                let n: f64 =
                    source[start..i].parse().map_err(|_| error(line, "bad number", "write it like 12 or 0.5"))?;
                if !n.is_finite() {
                    return Err(error(line, "number too big", "numbers go up to about 1e308"));
                }
                push(&mut tokens, Tok::Num(n));
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                while at(i).is_ascii_alphanumeric() || at(i) == b'_' {
                    i += 1;
                }
                let word = &source[start..i];
                push(&mut tokens, keyword(word).unwrap_or_else(|| Tok::Name(word.to_string())));
            }
            b'"' | b'\'' => {
                let (text, end) = string(source, i, line)?;
                push(&mut tokens, Tok::Str(text));
                i = end;
            }
            _ => {
                let two = [c, at(i + 1)];
                let (tok, len) = match &two {
                    b"==" => (Tok::Eq, 2),
                    b"!=" => (Tok::Ne, 2),
                    b"<=" => (Tok::Le, 2),
                    b">=" => (Tok::Ge, 2),
                    b".." => (Tok::Concat, 2),
                    b"~=" => (Tok::Habit("~="), 2),
                    b"&&" => (Tok::Habit("&&"), 2),
                    b"||" => (Tok::Habit("||"), 2),
                    b"+=" => (Tok::Habit("+="), 2),
                    b"-=" => (Tok::Habit("-="), 2),
                    b"*=" => (Tok::Habit("*="), 2),
                    b"/=" => (Tok::Habit("/="), 2),
                    b"**" => (Tok::Habit("**"), 2),
                    b"//" => (Tok::Habit("//"), 2),
                    b"++" => (Tok::Habit("++"), 2),
                    _ => match c {
                        b'(' => (Tok::LParen, 1),
                        b')' => (Tok::RParen, 1),
                        b'[' => (Tok::LBracket, 1),
                        b']' => (Tok::RBracket, 1),
                        b'{' => (Tok::LBrace, 1),
                        b'}' => (Tok::RBrace, 1),
                        b',' => (Tok::Comma, 1),
                        b'.' => (Tok::Dot, 1),
                        b'=' => (Tok::Assign, 1),
                        b'<' => (Tok::Lt, 1),
                        b'>' => (Tok::Gt, 1),
                        b'+' => (Tok::Plus, 1),
                        b'-' => (Tok::Minus, 1),
                        b'*' => (Tok::Star, 1),
                        b'/' => (Tok::Slash, 1),
                        b'%' => (Tok::Percent, 1),
                        b'#' => (Tok::Habit("#"), 1),
                        b'!' => (Tok::Habit("!"), 1),
                        b':' => (Tok::Habit(":"), 1),
                        b'^' => (Tok::Habit("^"), 1),
                        b';' => (Tok::Habit(";"), 1),
                        b'~' => (Tok::Habit("~"), 1),
                        _ => {
                            let ch = source[i..].chars().next().unwrap_or('?');
                            return Err(error(
                                line,
                                format!("unexpected character '{ch}'"),
                                "scripts use plain ASCII outside texts in quotes",
                            ));
                        }
                    },
                };
                push(&mut tokens, tok);
                i += len;
            }
        }
    }
    tokens.push(Token { tok: Tok::Eof, line });
    Ok(tokens)
}

/// A quoted text starting at `start`: its value and the index after it.
fn string(source: &str, start: usize, line: u32) -> Result<(String, usize), Problem> {
    let bytes = source.as_bytes();
    let quote = bytes[start];
    let mut out = String::new();
    let mut i = start + 1;
    let unclosed = || error(line, "this text has no closing quote", "end it on the same line with the same quote");
    loop {
        let rest = source.get(i..).ok_or_else(unclosed)?;
        let ch = rest.chars().next().ok_or_else(unclosed)?;
        match ch {
            '\n' => return Err(unclosed()),
            c if c as u32 == quote as u32 => return Ok((out, i + 1)),
            '\\' => {
                let next = rest[1..].chars().next().ok_or_else(unclosed)?;
                out.push(match next {
                    'n' => '\n',
                    't' => '\t',
                    '\\' => '\\',
                    '"' => '"',
                    '\'' => '\'',
                    other => {
                        return Err(error(
                            line,
                            format!("unknown escape '\\{other}'"),
                            "escapes are \\n, \\t, \\\\, \\\" and \\'",
                        ))
                    }
                });
                i += 1 + next.len_utf8();
            }
            c => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(s: &str) -> Vec<Tok> {
        lex(s).unwrap().into_iter().map(|t| t.tok).collect()
    }

    #[test]
    fn reads_numbers_names_texts_and_lines() {
        assert_eq!(
            toks("local x = 1.5e2 .. 'a\\n'"),
            [
                Tok::Local,
                Tok::Name("x".into()),
                Tok::Assign,
                Tok::Num(150.0),
                Tok::Concat,
                Tok::Str("a\n".into()),
                Tok::Eof
            ]
        );
        assert_eq!(toks("1..2"), [Tok::Num(1.0), Tok::Concat, Tok::Num(2.0), Tok::Eof]);
        let t = lex("a\n-- note\nb").unwrap();
        assert_eq!((t[0].line, t[1].line), (1, 3));
        assert_eq!(toks("a ~= b")[1], Tok::Habit("~="));
        assert_eq!(toks("\"é\"")[0], Tok::Str("é".into()));
    }

    #[test]
    fn errors_name_the_line() {
        for (src, what) in [
            ("\n'open", "no closing quote"),
            ("0x10", "hex"),
            ("2d", "not a number"),
            ("a = @", "unexpected character"),
            ("'\\q'", "unknown escape"),
            ("x = 1e999", "too big"),
        ] {
            let p = lex(src).unwrap_err();
            assert!(p.what.contains(what), "{src}: {p:?}");
        }
        assert_eq!(lex("\n'open").unwrap_err().line, 2);
    }
}
