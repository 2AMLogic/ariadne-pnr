//! A reader for the Liberty facts the checker needs from a cell library:
//! which cells exist, which of their pins carry signals and in which
//! direction, and which cells hold state. The grammar is the group and
//! attribute syntax of the *Liberty Reference Manual*, version 3.0 or later:
//! `name ( argument ) { body }` for a group, `name : value ;` for an attribute.
//! A `/* */` or `//` comment and a quoted string may contain any character.
//!
//! Each `pin`, `bus` or `bundle` group of a cell is a signal pin of it, with
//! the group's `direction`. A `pg_pin` is not: a cell with only power pins
//! has no signal pin.
//!
//! A cell holds state when it has an `ff`, `latch`, `memory`, `statetable`,
//! `ff_bank` or `latch_bank` group. Its state is identified by that group's
//! kind, by its attributes with every space removed and, for a bank, by its
//! width, so that two drive strengths of one function read alike, a
//! flip-flop with a clear reads differently from one without, and a two-bit
//! bank differently from a one-bit one. Every other group and attribute is
//! read through its terminator and kept out of the model. A document that
//! ends inside a group, a string or a comment is an error, never a shorter
//! library.
use std::collections::BTreeMap;

/// One `cell` group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cell {
    pub name: String,
    /// Each signal `pin`, `bus` or `bundle` with its `direction`, lowercased.
    pub pins: Vec<(String, String)>,
    /// The cell's state group, when it holds one.
    pub state: Option<State>,
}

/// The state group of a cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct State {
    /// The kind of the group, as [`STATE_KINDS`] names it.
    pub kind: &'static str,
    /// The group's attributes, by lowercased name.
    pub attributes: BTreeMap<String, String>,
    /// The width of an `ff_bank` or `latch_bank` group: the number of bits
    /// it holds, its third argument. `None` for any other kind, and for a
    /// bank that states none.
    pub width: Option<String>,
}

impl Cell {
    /// Whether the cell has no signal pin, so a netlist never instantiates
    /// it and a placed design may add or drop it freely.
    pub(crate) fn physical_only(&self) -> bool {
        self.pins.is_empty()
    }
}

/// The cells of every Liberty file of a request, in file and declaration order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Library {
    pub cells: Vec<Cell>,
}

impl Library {
    pub(crate) fn get(&self, name: &str) -> Option<&Cell> {
        self.cells.iter().find(|cell| cell.name == name)
    }
}

/// The declared range of one `bus` group of a cell: `from` is the leftmost
/// (most significant) index and `to` the rightmost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BusRange {
    pub cell: String,
    pub pin: String,
    pub from: u32,
    pub to: u32,
}

/// The range of every `bus` group whose `bus_type` names a `type` group of the
/// cell or of its library that states `bit_from` and `bit_to`, with a
/// `downto` that agrees with them; a descending range may leave it out. Any
/// other bus has no entry.
pub(crate) fn bus_ranges(source: &str) -> Result<Vec<BusRange>, String> {
    let tokens = lex(source)?;
    let mut reader = Reader::new(&tokens);
    let mut ranges = Vec::new();
    while !reader.done() {
        let (name, _, body) = reader.group()?;
        if !name.eq_ignore_ascii_case("library") {
            continue;
        }
        let shared = types(body)?;
        let mut library = Reader::new(body);
        while !library.done() {
            let (name, cell, body) = library.group()?;
            if !name.eq_ignore_ascii_case("cell") {
                continue;
            }
            let own = types(body)?;
            let mut groups = Reader::new(body);
            while !groups.done() {
                let (name, pin, body) = groups.group()?;
                if !name.eq_ignore_ascii_case("bus") {
                    continue;
                }
                let Some(bus_type) = attribute(body, "bus_type")? else {
                    continue;
                };
                if let Some(&Some((from, to))) =
                    own.get(&bus_type).or_else(|| shared.get(&bus_type))
                {
                    ranges.push(BusRange {
                        cell: cell.trim().to_owned(),
                        pin: pin.trim().to_owned(),
                        from,
                        to,
                    });
                }
            }
        }
    }
    Ok(ranges)
}

/// A `type` group's `(bit_from, bit_to)`, or `None` when it states no range.
type Types = BTreeMap<String, Option<(u32, u32)>>;

/// The `type` groups among a group's direct statements.
fn types(body: &[Token]) -> Result<Types, String> {
    let mut reader = Reader::new(body);
    let mut types = Types::new();
    while !reader.done() {
        let (name, argument, body) = reader.group()?;
        if !name.eq_ignore_ascii_case("type") {
            continue;
        }
        let index = |key: &str| -> Result<Option<u32>, String> {
            Ok(attribute(body, key)?.and_then(|value| value.parse().ok()))
        };
        let range = index("bit_from")?.zip(index("bit_to")?);
        let downto = attribute(body, "downto")?.map(|value| value.eq_ignore_ascii_case("true"));
        // Yosys reads a type as ascending only from `downto : false`, so an
        // ascending range that does not say it is not established.
        let range = range.filter(|&(from, to)| from == to || downto.unwrap_or(true) == (from > to));
        types.insert(argument.trim().to_owned(), range);
    }
    Ok(types)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Punct(char),
    Word(String),
    Str(String),
}

const STATE_KINDS: [&str; 6] = [
    "ff",
    "latch",
    "memory",
    "statetable",
    "ff_bank",
    "latch_bank",
];
const PIN_KINDS: [&str; 3] = ["pin", "bus", "bundle"];

pub(crate) fn parse(source: &str) -> Result<Library, String> {
    let tokens = lex(source)?;
    let mut reader = Reader::new(&tokens);
    let mut cells = Vec::new();
    while !reader.done() {
        let (name, _, body) = reader.group()?;
        if name.eq_ignore_ascii_case("library") {
            cells.extend(read_library(body)?);
        }
    }
    Ok(Library { cells })
}

/// The cells of one `library` group. A `cell` anywhere else is not read.
fn read_library(body: &[Token]) -> Result<Vec<Cell>, String> {
    let mut reader = Reader::new(body);
    let mut cells = Vec::new();
    while !reader.done() {
        let (name, argument, body) = reader.group()?;
        if name.eq_ignore_ascii_case("cell") {
            cells.push(read_cell(argument.trim(), body)?);
        }
    }
    Ok(cells)
}

fn read_cell(name: &str, body: &[Token]) -> Result<Cell, String> {
    let mut reader = Reader::new(body);
    let mut pins = Vec::new();
    let mut state = None;
    while !reader.done() {
        let (keyword, argument, body) = reader.group()?;
        if PIN_KINDS
            .iter()
            .any(|kind| keyword.eq_ignore_ascii_case(kind))
        {
            // A pin whose direction does not parse is kept with an empty
            // one, so that it never makes its cell look physical-only.
            let direction = attribute(body, "direction")?.unwrap_or_default();
            pins.push((argument.trim().to_owned(), direction));
        } else if let Some(kind) = STATE_KINDS
            .iter()
            .copied()
            .find(|kind| keyword.eq_ignore_ascii_case(kind))
        {
            state = Some(State {
                kind,
                attributes: attributes(body)?,
                width: width(kind, &argument),
            });
        }
    }
    Ok(Cell {
        name: name.to_owned(),
        pins,
        state,
    })
}

/// The width of an `ff_bank` or `latch_bank` group, the third of its
/// arguments, or `None` for any other kind of state group and for a bank
/// that states none.
fn width(kind: &str, argument: &str) -> Option<String> {
    if !matches!(kind, "ff_bank" | "latch_bank") {
        return None;
    }
    let width = argument.split(',').nth(2)?.trim();
    (!width.is_empty()).then(|| width.to_owned())
}

/// The value of the attribute `wanted` among a group's direct statements.
fn attribute(body: &[Token], wanted: &str) -> Result<Option<String>, String> {
    let mut reader = Reader::new(body);
    while !reader.done() {
        let (name, _, Statement::Attribute(value)) = reader.statement()? else {
            continue;
        };
        if name.eq_ignore_ascii_case(wanted) {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// The attributes of a state group, by lowercased name. A complex attribute
/// keeps its argument list in place of a value.
fn attributes(body: &[Token]) -> Result<BTreeMap<String, String>, String> {
    let mut reader = Reader::new(body);
    let mut map = BTreeMap::new();
    while !reader.done() {
        let (name, argument, statement) = reader.statement()?;
        if let Statement::Attribute(value) = statement {
            map.insert(
                name.to_ascii_lowercase(),
                if value.is_empty() { argument } else { value },
            );
        }
    }
    Ok(map)
}

enum Statement<'a> {
    /// An attribute and its value: everything between `:` and `;`.
    Attribute(String),
    /// The tokens between a group's braces.
    Group(&'a [Token]),
}

struct Reader<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn done(&self) -> bool {
        self.pos >= self.tokens.len()
    }

    fn next(&mut self) -> Result<&Token, String> {
        let token = self
            .tokens
            .get(self.pos)
            .ok_or("unexpected end of the library")?;
        self.pos += 1;
        Ok(token)
    }

    fn at(&self, punct: char) -> bool {
        matches!(self.tokens.get(self.pos), Some(Token::Punct(c)) if *c == punct)
    }

    fn eat(&mut self, punct: char) -> bool {
        let found = self.at(punct);
        if found {
            self.pos += 1;
        }
        found
    }

    /// A group statement: its name, its `(...)` argument and its body. An
    /// attribute has an empty body.
    fn group(&mut self) -> Result<(String, String, &'a [Token]), String> {
        let (name, argument, statement) = self.statement()?;
        let body = match statement {
            Statement::Group(body) => body,
            Statement::Attribute(_) => &[],
        };
        Ok((name, argument, body))
    }

    /// `name`, its `(...)` argument and then the attribute value or the
    /// group body that follows it.
    fn statement(&mut self) -> Result<(String, String, Statement<'a>), String> {
        let mut argument = String::new();
        let head = match self.next()? {
            Token::Punct(c) => return Err(format!("expected a statement name, found {c}")),
            other => text(other.clone()),
        };
        if self.eat('(') {
            loop {
                match self.next()? {
                    Token::Punct(')') => break,
                    other => argument.push_str(&text(other.clone())),
                }
            }
        }
        let statement = if self.eat(':') {
            let mut value = String::new();
            loop {
                match self.next()? {
                    Token::Punct(';') => break,
                    other => value.push_str(&text(other.clone())),
                }
            }
            Statement::Attribute(value)
        } else if self.eat('{') {
            let start = self.pos;
            let mut depth = 1;
            while depth > 0 {
                match self.next()? {
                    Token::Punct('{') => depth += 1,
                    Token::Punct('}') => depth -= 1,
                    _ => {}
                }
            }
            Statement::Group(&self.tokens[start..self.pos - 1])
        } else {
            self.eat(';');
            Statement::Attribute(String::new())
        };
        Ok((head, argument, statement))
    }
}

fn text(token: Token) -> String {
    match token {
        Token::Punct(c) => c.to_string(),
        Token::Word(word) => word,
        Token::Str(string) => string,
    }
}

fn lex(source: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut rest = source;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let offset = source.len() - rest.len();
        let Some(first) = rest.chars().next() else {
            return Ok(tokens);
        };
        if rest.starts_with("/*") || rest.starts_with("//") {
            let end = comment_end(rest)
                .ok_or_else(|| format!("unterminated comment at byte {offset}"))?;
            rest = &rest[end..];
            continue;
        }
        let (token, len) = match first {
            '"' => {
                let end = string_end(rest)
                    .ok_or_else(|| format!("unterminated string at byte {offset}"))?;
                (Token::Str(unescape(&rest[1..end])), end + 1)
            }
            '{' | '}' | '(' | ')' | ':' | ';' | ',' => (Token::Punct(first), 1),
            _ => {
                let len = rest
                    .find(|c: char| {
                        c.is_ascii_whitespace()
                            || matches!(c, '{' | '}' | '(' | ')' | ':' | ';' | ',' | '"')
                    })
                    .unwrap_or(rest.len());
                (Token::Word(rest[..len].to_owned()), len)
            }
        };
        rest = &rest[len..];
        tokens.push(token);
    }
}

/// The length of a comment that starts at `rest`, or `None` when it never ends.
fn comment_end(rest: &str) -> Option<usize> {
    if rest.starts_with("/*") {
        rest.strip_prefix("/*")
            .and_then(|rest| rest.find("*/"))
            .map(|at| at + 4)
    } else {
        Some(rest.find('\n').unwrap_or(rest.len()))
    }
}

/// The offset of the quote that closes the string starting at `rest`.
fn string_end(rest: &str) -> Option<usize> {
    let mut chars = rest[1..].char_indices();
    while let Some((offset, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '"' => return Some(offset + 1),
            _ => {}
        }
    }
    None
}

/// The text between quotes, with each escape reduced to its character.
fn unescape(body: &str) -> String {
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.extend(chars.next());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cells_pins_and_state() {
        let library = parse(
            "library (L) {\n\
             cell (INV) { area : 1.0; pin (A) { direction : input; } pin (Y) { direction : output; function : \"A'\"; } }\n\
             cell (\"DFF_1\") { ff (IQ,IQN) { clocked_on : \"CK\"; next_state : D; }\n\
               pin (CK) { direction : input; timing () { related_pin : \"D\"; values( \"1 2\" ); } } }\n\
             cell (FILL) { /* none */ pg_pin (VPWR) { pg_type : primary_power; } }\n\
             cell (LATCH) { latch (IQ, IQN) { enable : \"EN\"; data_in : \"D\"; } pin (Q) { direction : output; } }\n\
             } // trailing comment\n",
        )
        .unwrap();
        assert_eq!(library.cells.len(), 4);
        let inv = library.get("INV").unwrap();
        assert_eq!(
            inv.pins,
            [
                ("A".to_owned(), "input".to_owned()),
                ("Y".to_owned(), "output".to_owned())
            ]
        );
        let dff = library.get("DFF_1").unwrap();
        let state = dff.state.as_ref().unwrap();
        assert_eq!(state.kind, "ff");
        assert_eq!(state.attributes["clocked_on"], "CK");
        assert_eq!(state.attributes["next_state"], "D");
        assert!(library.get("FILL").unwrap().physical_only());
        assert_eq!(
            library.get("LATCH").unwrap().state.as_ref().unwrap().kind,
            "latch"
        );
        assert!(!dff.physical_only());
        assert!(parse("cell (OUTSIDE) { }").unwrap().cells.is_empty());
    }

    #[test]
    fn rejects_truncated_input() {
        for text in [
            "library (L) {",
            "cell (A) { pin (Y) { direction : \"ou",
            "/* open",
            "library (L) { cell (A) { : ; } }",
        ] {
            assert!(parse(text).is_err(), "{text:?}");
        }
        let library = parse("library (L) { cell (A) { pin (Y) { direction input; } } }").unwrap();
        assert_eq!(
            library.get("A").unwrap().pins,
            [("Y".to_owned(), String::new())]
        );
        assert!(!library.get("A").unwrap().physical_only());
    }

    #[test]
    fn borrows_group_bodies_from_the_token_list() {
        let tokens = lex("a (x) { b () { s : \"} {\"; /* } */ } c () { } } // }\n\
             d : 1;\n\
             e () { f () { }")
        .unwrap();
        let mut reader = Reader::new(&tokens);
        let (name, argument, outer) = reader.group().unwrap();
        assert_eq!((name.as_str(), argument.as_str()), ("a", "x"));
        assert!(std::ptr::eq(outer, &tokens[5..19]));
        let mut inner = Reader::new(outer);
        let (name, _, body) = inner.group().unwrap();
        assert_eq!(name, "b");
        assert!(std::ptr::eq(body, &tokens[9..13]));
        assert_eq!(attribute(body, "s").unwrap().as_deref(), Some("} {"));
        let (name, _, body) = inner.group().unwrap();
        assert_eq!(name, "c");
        assert!(body.is_empty());
        assert!(inner.done());
        let (name, _, body) = reader.group().unwrap();
        assert_eq!(name, "d");
        assert!(body.is_empty());
        assert_eq!(
            reader.group().unwrap_err(),
            "unexpected end of the library",
            "a group that never closes has no body"
        );
    }

    #[test]
    fn reads_bus_and_bundle_groups_as_signal_pins() {
        let library = parse(
            "library (L) {\n\
             cell (BUS) { bus (A) { bus_type : T2; direction : input; } bus (Y) { bus_type : T2; direction : output; }\n\
               pg_pin (VPWR) { pg_type : primary_power; } }\n\
             cell (BUNDLE) { bundle (A) { members (A0, A1); direction : input; }\n\
               bundle (Y) { members (Y0, Y1); direction : output; } }\n\
             cell (BARE) { bus (A) { bus_type : T2; } }\n\
             cell (POWER) { pg_pin (VPWR) { pg_type : primary_power; } pg_pin (VGND) { pg_type : primary_ground; } }\n\
             }\n",
        )
        .unwrap();
        let pins = [
            ("A".to_owned(), "input".to_owned()),
            ("Y".to_owned(), "output".to_owned()),
        ];
        for name in ["BUS", "BUNDLE"] {
            let cell = library.get(name).unwrap();
            assert_eq!(cell.pins, pins, "{name}");
            assert!(!cell.physical_only(), "{name}");
        }
        assert_eq!(
            library.get("BARE").unwrap().pins,
            [("A".to_owned(), String::new())]
        );
        assert!(!library.get("BARE").unwrap().physical_only());
        assert!(library.get("POWER").unwrap().physical_only());
    }

    #[test]
    fn reads_the_declared_range_of_a_bus() {
        let ranges = bus_ranges(
            "library (L) {\n\
             type (up) { bit_from : 0; bit_to : 1; downto : false; }\n\
             type (bad) { bit_from : 0; bit_to : 1; downto : true; }\n\
             type (silent) { bit_from : 0; bit_to : 1; }\n\
             cell (A) { bus (D) { bus_type : up; } bus (E) { bus_type : bad; }\n\
               bus (H) { bus_type : silent; }\n\
               bus (F) { bus_type : none; } bus (G) { bus_type : own; }\n\
               type (own) { bit_from : 3; bit_to : 2; } } }\n",
        )
        .unwrap();
        let found: Vec<_> = ranges
            .iter()
            .map(|range| (range.pin.as_str(), range.from, range.to))
            .collect();
        assert_eq!(found, [("D", 0, 1), ("G", 3, 2)]);
    }

    #[test]
    fn reads_bank_groups_as_state_of_a_width() {
        let library = parse(
            "library (L) {\n\
             cell (FFB1) { ff_bank (IQ, IQN, 1) { clocked_on : \"CK\"; next_state : \"D\"; } pin (Q) { direction : output; } }\n\
             cell (FFB1_AGAIN) { ff_bank ( Q , QN , 1 ) { next_state : D; clocked_on : \"CK\"; } pin (Q) { direction : output; } }\n\
             cell (FFB2) { ff_bank (IQ, IQN, 2) { clocked_on : \"CK\"; next_state : \"D\"; } pin (Q) { direction : output; } }\n\
             cell (LATB1) { latch_bank (IQ, IQN, 1) { enable : \"EN\"; data_in : \"D\"; } pin (Q) { direction : output; } }\n\
             cell (LATB2) { latch_bank (IQ, IQN, 2) { enable : \"EN\"; data_in : \"D\"; } pin (Q) { direction : output; } }\n\
             cell (FF) { ff (IQ, IQN) { clocked_on : \"CK\"; next_state : \"D\"; } pin (Q) { direction : output; } }\n\
             cell (BANK_UNSAID) { ff_bank (IQ, IQN) { clocked_on : \"CK\"; next_state : \"D\"; } pin (Q) { direction : output; } }\n\
             }\n",
        )
        .unwrap();
        let state = |name: &str| library.get(name).unwrap().state.clone().unwrap();
        for (name, kind, width) in [
            ("FFB1", "ff_bank", Some("1")),
            ("FFB2", "ff_bank", Some("2")),
            ("LATB1", "latch_bank", Some("1")),
            ("FF", "ff", None),
            ("BANK_UNSAID", "ff_bank", None),
        ] {
            let found = state(name);
            assert_eq!(
                (found.kind, found.width.as_deref()),
                (kind, width),
                "{name}"
            );
        }
        assert_eq!(state("FFB1").attributes["next_state"], "D");
        assert_eq!(state("LATB1").attributes["data_in"], "D");
        assert_eq!(
            state("FFB1"),
            state("FFB1_AGAIN"),
            "the internal variable names are not part of the state"
        );
        assert_ne!(state("FFB1"), state("FFB2"), "the width is");
        assert_ne!(state("LATB1"), state("LATB2"), "the width is");
        assert_ne!(state("FFB1"), state("BANK_UNSAID"), "the width is");
        assert_ne!(state("FFB1"), state("FF"), "the kind is");
        assert_ne!(state("FFB1"), state("LATB1"), "the kind is");
    }
}
