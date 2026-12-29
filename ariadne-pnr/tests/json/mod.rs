//! The JSON reader the tests read `klt` reports with.
#![allow(dead_code)]

/// A JSON reader for the `klt` reports: enough for the members these tests
/// read, with objects and arrays in document order.
#[derive(Debug, Clone)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Result<Self, String> {
        let bytes: Vec<char> = text.chars().collect();
        let mut at = 0;
        let value = Self::value(&bytes, &mut at)?;
        Self::space(&bytes, &mut at);
        if at == bytes.len() {
            Ok(value)
        } else {
            Err(format!("trailing input at {at}"))
        }
    }

    fn space(bytes: &[char], at: &mut usize) {
        while bytes.get(*at).is_some_and(|c| c.is_whitespace()) {
            *at += 1;
        }
    }

    fn value(bytes: &[char], at: &mut usize) -> Result<Self, String> {
        Self::space(bytes, at);
        match bytes.get(*at) {
            Some('{') => {
                *at += 1;
                let mut members = Vec::new();
                Self::space(bytes, at);
                if bytes.get(*at) == Some(&'}') {
                    *at += 1;
                    return Ok(Self::Object(members));
                }
                loop {
                    let key = match Self::value(bytes, at)? {
                        Self::String(key) => key,
                        _ => return Err("a key that is not a string".to_owned()),
                    };
                    Self::space(bytes, at);
                    if bytes.get(*at) != Some(&':') {
                        return Err("expected :".to_owned());
                    }
                    *at += 1;
                    members.push((key, Self::value(bytes, at)?));
                    Self::space(bytes, at);
                    match bytes.get(*at) {
                        Some(',') => *at += 1,
                        Some('}') => {
                            *at += 1;
                            return Ok(Self::Object(members));
                        }
                        _ => return Err("expected , or }".to_owned()),
                    }
                }
            }
            Some('[') => {
                *at += 1;
                let mut items = Vec::new();
                Self::space(bytes, at);
                if bytes.get(*at) == Some(&']') {
                    *at += 1;
                    return Ok(Self::Array(items));
                }
                loop {
                    items.push(Self::value(bytes, at)?);
                    Self::space(bytes, at);
                    match bytes.get(*at) {
                        Some(',') => *at += 1,
                        Some(']') => {
                            *at += 1;
                            return Ok(Self::Array(items));
                        }
                        _ => return Err("expected , or ]".to_owned()),
                    }
                }
            }
            Some('"') => {
                *at += 1;
                let mut text = String::new();
                loop {
                    match bytes.get(*at) {
                        Some('"') => {
                            *at += 1;
                            return Ok(Self::String(text));
                        }
                        Some('\\') => {
                            *at += 1;
                            let escaped = bytes.get(*at).ok_or("an unfinished escape")?;
                            text.push(match escaped {
                                'n' => '\n',
                                't' => '\t',
                                'r' => '\r',
                                other => *other,
                            });
                            *at += 1;
                        }
                        Some(character) => {
                            text.push(*character);
                            *at += 1;
                        }
                        None => return Err("an unfinished string".to_owned()),
                    }
                }
            }
            Some(_) => {
                let start = *at;
                while bytes
                    .get(*at)
                    .is_some_and(|c| !matches!(c, ',' | '}' | ']' | ' ') && !c.is_whitespace())
                {
                    *at += 1;
                }
                let token: String = bytes[start..*at].iter().collect();
                match token.as_str() {
                    "null" => Ok(Self::Null),
                    "true" => Ok(Self::Bool(true)),
                    "false" => Ok(Self::Bool(false)),
                    _ => token
                        .parse()
                        .ok()
                        .map(Self::Number)
                        .ok_or_else(|| format!("bad token {token}")),
                }
            }
            None => Err("an unfinished value".to_owned()),
        }
    }

    pub fn at(&self, key: &str) -> &Json {
        self.at_opt(key)
            .unwrap_or_else(|| panic!("no member {key}: {}", self.show()))
    }

    pub fn at_opt(&self, key: &str) -> Option<&Json> {
        match self {
            Self::Object(members) => members
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn items(&self) -> std::slice::Iter<'_, Json> {
        match self {
            Self::Array(items) => items.iter(),
            _ => panic!("not an array: {}", self.show()),
        }
    }

    pub fn str(&self) -> &str {
        match self {
            Self::String(text) => text,
            _ => panic!("not a string: {}", self.show()),
        }
    }

    pub fn int(&self) -> i64 {
        match self {
            Self::Number(value) => *value as i64,
            _ => panic!("not a number: {}", self.show()),
        }
    }

    pub fn boolean(&self) -> bool {
        match self {
            Self::Bool(value) => *value,
            _ => panic!("not a boolean: {}", self.show()),
        }
    }

    pub fn show(&self) -> String {
        match self {
            Self::Null => "null".to_owned(),
            Self::Bool(value) => value.to_string(),
            Self::Number(value) => value.to_string(),
            Self::String(text) => format!("{text:?}"),
            Self::Array(items) => format!("[{} items]", items.len()),
            Self::Object(members) => format!(
                "{{{}}}",
                members
                    .iter()
                    .map(|(key, _)| key.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }
}
