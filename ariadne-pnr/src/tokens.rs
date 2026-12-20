//! A borrowing cursor for whitespace-delimited LEF/DEF records. `;`, `(` and
//! `)` stand alone as tokens outside of names. Keywords are case-insensitive
//! per “Typographic and Syntax Conventions” and match in any ASCII case; an
//! identifier keeps its spelling.
use crate::diagnostic::{Diagnostic, Span};

#[derive(Clone, Copy)]
pub(crate) struct Token<'a> {
    pub text: &'a str,
    pub span: Span,
}

impl Token<'_> {
    /// Whether the token spells `keyword` in any ASCII case.
    pub fn is_keyword(&self, keyword: &str) -> bool {
        self.text.eq_ignore_ascii_case(keyword)
    }
}

#[derive(Clone)]
pub(crate) struct Tokens<'a> {
    source: &'a str,
    pos: usize,
    /// DEF scans a double-quoted string as one token; LEF treats a quote like
    /// any other character.
    def_syntax: bool,
}

impl<'a> Tokens<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            def_syntax: false,
        }
    }

    pub fn for_def(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            def_syntax: true,
        }
    }

    fn scan(&mut self, name: bool) -> Token<'a> {
        let mut rest = &self.source[self.pos..];
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            if !rest.starts_with('#') {
                break;
            }
            rest = rest.split_once('\n').map_or("", |(_, tail)| tail);
        }
        let start = self.source.len() - rest.len();
        let len = if !name && rest.starts_with([';', '(', ')']) {
            1
        } else if self.def_syntax && !name && rest.starts_with('"') {
            rest[1..].find('"').map_or(rest.len(), |end| end + 2)
        } else {
            rest.find(|c: char| c.is_ascii_whitespace() || (!name && matches!(c, ';' | '(' | ')')))
                .unwrap_or(rest.len())
        };
        self.pos = start + len;
        Token {
            text: &rest[..len],
            span: Span {
                start,
                end: self.pos,
            },
        }
    }

    pub fn next(&mut self) -> Token<'a> {
        self.scan(false)
    }

    pub fn peek(&self) -> Token<'a> {
        self.clone().next()
    }

    pub fn eat(&mut self, keyword: &str) -> bool {
        if self.peek().is_keyword(keyword) {
            self.next();
            true
        } else {
            false
        }
    }

    pub fn expect(&mut self, keyword: &str) -> Result<(), Diagnostic> {
        let token = self.next();
        if token.is_keyword(keyword) {
            Ok(())
        } else {
            Err(token.span.error(format_args!("expected {keyword}")))
        }
    }

    pub fn at_name_list_end(&self) -> bool {
        self.clone().scan(true).text == ";"
    }

    pub fn name(&mut self) -> Result<Token<'a>, Diagnostic> {
        // The reference allows punctuation, including internal '#' and ';',
        // in identifiers. In name position only whitespace separates words.
        let token = self.scan(true);
        if valid_name(token.text) {
            Ok(token)
        } else {
            Err(token.span.error("expected a LEF/DEF identifier"))
        }
    }

    /// The word after `END` is a reference to the identifier `name`, not a
    /// keyword, so it must repeat the declared spelling exactly.
    pub fn end_name(&mut self, name: &str) -> Result<(), Diagnostic> {
        let end = self.name()?;
        if end.text == name {
            Ok(())
        } else {
            Err(end.span.error(format_args!("expected END {name}")))
        }
    }
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 2048
        && name != ";"
        && !name.starts_with('#')
        && name.bytes().all(|b| b.is_ascii_graphic())
}
