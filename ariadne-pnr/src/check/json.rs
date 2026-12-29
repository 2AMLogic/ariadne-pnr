//! A JSON reader for the checker: its request document, the design that Yosys
//! exports and the report that `klt equiv` writes. All three are untrusted
//! input, so nesting is bounded and every malformed document is an error, never
//! a partial value. An object keeps its key order.
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// The greatest nesting depth a document may reach.
const MAX_DEPTH: usize = 256;

impl Value {
    fn kind(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "a boolean",
            Self::Int(_) | Self::Float(_) => "a number",
            Self::String(_) => "a string",
            Self::Array(_) => "an array",
            Self::Object(_) => "an object",
        }
    }

    /// The value of `key`, or `None` when this is not an object or has no such key.
    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(int) => Some(*int),
            _ => None,
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The value as a finite number, whether it was written as an integer
    /// or with a point.
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(int) => Some(*int as f64),
            Self::Float(float) if float.is_finite() => Some(*float),
            _ => None,
        }
    }

    pub(crate) fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    pub(crate) fn as_object(&self) -> Option<&[(String, Self)]> {
        match self {
            Self::Object(entries) => Some(entries),
            _ => None,
        }
    }

    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Checks that this is an object whose keys are all in `allowed`. With
    /// `repeated`, each key must also appear once, and `repeated` ends the
    /// message for one that does not. The first offending key in document
    /// order is the one reported.
    pub(crate) fn keys(
        &self,
        role: &str,
        allowed: &[&str],
        repeated: Option<&str>,
    ) -> Result<(), String> {
        let entries = self
            .as_object()
            .ok_or_else(|| format!("{role} must be an object"))?;
        for (index, (name, _)) in entries.iter().enumerate() {
            if !allowed.contains(&name.as_str()) {
                return Err(format!("{role}: unknown key {name}"));
            }
            if let Some(repeated) = repeated {
                if entries[..index].iter().any(|(earlier, _)| earlier == name) {
                    return Err(format!("{role}: key {name} {repeated}"));
                }
            }
        }
        Ok(())
    }

    /// The value of `key`, `null` included, or an error naming `role`.
    pub(crate) fn required(&self, key: &str, role: &str) -> Result<&Self, String> {
        self.get(key)
            .ok_or_else(|| format!("{role}: {key} is required"))
    }

    /// The value of `key`; `None` when absent or `null`.
    pub(crate) fn non_null(&self, key: &str) -> Option<&Self> {
        self.get(key).filter(|found| !found.is_null())
    }

    /// The array `key`, empty when absent or `null`.
    pub(crate) fn optional_array(&self, key: &str, role: &str) -> Result<&[Self], String> {
        match self.non_null(key) {
            Some(found) => found
                .as_array()
                .ok_or_else(|| format!("{role}: {key} must be an array")),
            None => Ok(&[]),
        }
    }

    /// The value of a string `key`, or an error naming the document `role`.
    pub(crate) fn string(&self, key: &str, role: &str) -> Result<&str, String> {
        self.get(key)
            .and_then(Self::as_str)
            .ok_or_else(|| format!("{role}: {key} must be a string"))
    }
}

/// Reads one JSON document (RFC 8259). It must fill the whole text.
pub(crate) fn parse(text: &str) -> Result<Value, String> {
    let mut parser = Parser { text, pos: 0 };
    parser.space();
    let value = parser.value(0)?;
    parser.space();
    if parser.pos == text.len() {
        Ok(value)
    } else {
        Err(format!("unexpected text at byte {}", parser.pos))
    }
}

/// The members of the object `text` holds, in order, each value as written,
/// for a caller that must judge a number more exactly than [`Value`] keeps
/// it. `text` is a document or value that [`parse`] has accepted; anything
/// but an object gives nothing.
pub(crate) fn members(text: &str) -> Vec<(String, &str)> {
    items(text, '{', '}')
}

/// The elements of the array `text` holds, in order and as written, under the
/// terms of [`members`].
pub(crate) fn elements(text: &str) -> Vec<&str> {
    items(text, '[', ']')
        .into_iter()
        .map(|(_, value)| value)
        .collect()
}

/// The values between `open` and `close`, each with its member name when
/// `open` starts an object and an empty name otherwise.
fn items(text: &str, open: char, close: char) -> Vec<(String, &str)> {
    let mut parser = Parser { text, pos: 0 };
    let mut items = Vec::new();
    parser.space();
    if !parser.eat(open) {
        return items;
    }
    loop {
        parser.space();
        if parser.eat(close) {
            break;
        }
        let mut name = String::new();
        if open == '{' {
            let Ok(read) = parser.string() else { break };
            name = read;
            parser.space();
            parser.eat(':');
            parser.space();
        }
        let start = parser.pos;
        if parser.value(1).is_err() {
            break;
        }
        items.push((name, &text[start..parser.pos]));
        parser.space();
        parser.eat(',');
    }
    items
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn literal(&mut self, word: &str) -> Result<(), String> {
        if self.text[self.pos..].starts_with(word) {
            self.pos += word.len();
            Ok(())
        } else {
            Err(format!("expected {word} at byte {}", self.pos))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("nesting deeper than 256 levels".to_owned());
        }
        match self.peek() {
            Some('{') => self.object(depth),
            Some('[') => self.array(depth),
            Some('"') => self.string().map(Value::String),
            Some('t') => self.literal("true").map(|_| Value::Bool(true)),
            Some('f') => self.literal("false").map(|_| Value::Bool(false)),
            Some('n') => self.literal("null").map(|_| Value::Null),
            Some('-' | '0'..='9') => self.number(),
            Some(other) => Err(format!("unexpected {other:?} at byte {}", self.pos)),
            None => Err("unexpected end of the document".to_owned()),
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, String> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.space();
        if !self.eat('}') {
            loop {
                self.space();
                let name = self.string()?;
                self.space();
                if !self.eat(':') {
                    return Err(format!("expected : at byte {}", self.pos));
                }
                self.space();
                let value = self.value(depth + 1)?;
                entries.push((name, value));
                self.space();
                if !self.eat(',') {
                    break;
                }
            }
            if !self.eat('}') {
                return Err(format!("expected , or }} at byte {}", self.pos));
            }
        }
        Ok(Value::Object(entries))
    }

    fn array(&mut self, depth: usize) -> Result<Value, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.space();
        if !self.eat(']') {
            loop {
                self.space();
                items.push(self.value(depth + 1)?);
                self.space();
                if !self.eat(',') {
                    break;
                }
            }
            if !self.eat(']') {
                return Err(format!("expected , or ] at byte {}", self.pos));
            }
        }
        Ok(Value::Array(items))
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let end = self.pos + 4;
        let digits = self
            .text
            .get(self.pos..end)
            .filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| format!("expected four hex digits at byte {}", self.pos))?;
        self.pos = end;
        u32::from_str_radix(digits, 16).map_err(|error| error.to_string())
    }

    fn string(&mut self) -> Result<String, String> {
        if self.peek() != Some('"') {
            return Err(format!("expected a string at byte {}", self.pos));
        }
        let start = self.pos;
        self.pos += 1;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.pos..];
            let end = rest
                .find(['"', '\\'])
                .ok_or_else(|| format!("unterminated string at byte {start}"))?;
            let (plain, _) = rest.split_at(end);
            // RFC 8259 §7: only U+0000 to U+001F must be escaped.
            if plain.chars().any(|c| c < ' ') {
                return Err(format!("control character in a string at byte {start}"));
            }
            out.push_str(plain);
            self.pos += end;
            match self.text[self.pos..].chars().next() {
                Some('"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some('\\') => {
                    self.pos += 1;
                    let escape = self.peek().ok_or("unterminated escape")?;
                    self.pos += escape.len_utf8();
                    let code = match escape {
                        '"' => '"',
                        '\\' => '\\',
                        '/' => '/',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        'u' => {
                            let code = self.hex4()?;
                            if (0xd800..0xdc00).contains(&code) {
                                if !self.eat('\\') || !self.eat('u') {
                                    return Err("lone high surrogate".to_owned());
                                }
                                let low = self.hex4()?;
                                if !(0xdc00..0xe000).contains(&low) {
                                    return Err("invalid low surrogate".to_owned());
                                }
                                let joined = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                                char::from_u32(joined).ok_or("invalid surrogate pair")?
                            } else {
                                char::from_u32(code).ok_or("invalid code point")?
                            }
                        }
                        other => return Err(format!("unknown escape \\{other}")),
                    };
                    out.push(code);
                }
                _ => return Err(format!("unterminated string at byte {start}")),
            }
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        self.eat('-');
        let integer_start = self.pos;
        // RFC 8259 asks for a digit in the integer part and after `.` and
        // `e`; Rust's float parser, used below, does not.
        let digits = |parser: &mut Self| {
            let from = parser.pos;
            parser.skip_while(|c| c.is_ascii_digit());
            if parser.pos > from {
                Ok(())
            } else {
                Err(format!("invalid number at byte {start}"))
            }
        };
        digits(self)?;
        if self.text[integer_start..self.pos].starts_with('0') && self.pos > integer_start + 1 {
            return Err(format!("leading zero in a number at byte {start}"));
        }
        if self.eat('.') {
            digits(self)?;
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.pos += 1;
            if !self.eat('+') {
                self.eat('-');
            }
            digits(self)?;
        }
        let text = &self.text[start..self.pos];
        if let Ok(int) = text.parse::<i64>() {
            return Ok(Value::Int(int));
        }
        text.parse::<f64>()
            .map(Value::Float)
            .map_err(|_| format!("invalid number at byte {start}"))
    }

    fn skip_while(&mut self, keeps: impl Fn(char) -> bool) {
        while self.peek().is_some_and(&keeps) {
            self.pos += 1;
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.kind())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_value() {
        let value =
            parse(r#" {"a": [1, -2.5e2, true, false, null], "s": "x\"é😀\n", "o": {"k": 9}} "#)
                .unwrap();
        assert_eq!(
            value.get("a").unwrap().as_array().unwrap()[0].as_int(),
            Some(1)
        );
        assert_eq!(
            value.get("a").unwrap().as_array().unwrap()[1],
            Value::Float(-250.0)
        );
        assert_eq!(value.string("s", "doc").unwrap(), "x\"é😀\n");
        assert_eq!(
            value.get("o").unwrap().string("k", "doc"),
            Err("doc: k must be a string".to_owned())
        );
    }

    #[test]
    fn rejects_malformed_documents() {
        for text in [
            "",
            "{",
            "[1,]",
            "{\"a\":1,}",
            "tru",
            "01",
            "\"\\q\"",
            "\"\\ud800\"",
            "1 2",
            "{\"a\" 1}",
            "+1",
            "\"a\nb\"",
            ".5",
            "-",
            "-.0",
            "1.",
            "1.e2",
            "1e",
            "1e+",
            "[-.5]",
        ] {
            assert!(
                parse(text).is_err(),
                "{text:?} must not parse: {:?}",
                parse(text)
            );
        }
    }

    #[test]
    fn only_c0_controls_must_be_escaped() {
        for text in ["\"\u{85}\"", "\"\\u0085\""] {
            assert_eq!(parse(text), Ok(Value::String("\u{85}".to_owned())));
        }
        assert!(parse("\"\u{1f}\"").is_err());
    }

    #[test]
    fn keeps_values_as_written() {
        let text = r#" { "a" : 1.50 , "b":[ 1e0, "]", {} ], "a":2 } "#;
        let found = members(text);
        assert_eq!(
            found,
            [
                ("a".to_owned(), "1.50"),
                ("b".to_owned(), r#"[ 1e0, "]", {} ]"#),
                ("a".to_owned(), "2"),
            ]
        );
        assert_eq!(elements(found[1].1), ["1e0", r#""]""#, "{}"]);
        assert!(members("[1]").is_empty() && elements("{}").is_empty());
    }

    #[test]
    fn bounds_nesting() {
        let deep = format!("{}{}", "[".repeat(300), "]".repeat(300));
        assert!(parse(&deep).is_err());
        let shallow = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert!(parse(&shallow).is_ok());
    }
}
