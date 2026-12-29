//! A reader of flat structural Verilog: the subset of IEEE Std 1364-2005 a
//! mapped netlist needs. Written from the standard: clause 3 (lexical
//! conventions, escaped identifiers, attributes), clause 4 (net
//! declarations, vectors and continuous assignments) and clause 12 (modules,
//! ports and named port connections).
//!
//! It is the engine's own reader. The checker ([`crate::check`]) reads a
//! netlist through Yosys and shares no code with this one.
//!
//! Everything outside the subset is refused with [`InitError::Unsupported`]
//! rather than skipped, so that no connection is silently dropped. Only the
//! `` `timescale `` directive is passed over, since it changes no connection.
//!
//! An `assign` whose two sides are nets alone (clause 4.3: a whole net, a bit
//! or a part select, and a concatenation of those on the right) ties its
//! left bits to the nets of its right ones: a flattened netlist names one net once per level
//! of hierarchy it crossed, and Yosys keeps the other spellings as such
//! assignments. The DEF holds one name per net, so every bit of a tied
//! group takes the net's name: the smallest of its port bits, else its
//! smallest name. An `assign` of a constant or an expression is refused.
//!
//! An `assign` drives one way (clause 6.1), so its two bits are one conductor
//! only when nothing else drives the left one. An `assign` to an `input` or
//! `inout` port bit, a second source for an assigned bit, and (checked against
//! the library, in [`super`]) a cell output on an assigned bit are refused.

use super::InitError;
use crate::def::PinDirection;
use std::collections::{HashMap, HashSet};

/// The widest vector a declaration may have.
const MAX_WIDTH: u64 = 1 << 16;

/// A declared range `[msb:lsb]`, or `None` for a scalar.
pub(super) type Range = Option<(i64, i64)>;

#[derive(Debug)]
pub(super) struct Port {
    pub name: String,
    pub direction: PinDirection,
    pub range: Range,
}

#[derive(Debug)]
pub(super) struct Instance {
    pub cell: String,
    pub name: String,
    /// Each named connection in source order; `None` for `.pin()`. The net is
    /// that of the bit named: `net` or `net[i]`, before the `assign`s; see
    /// [`Aliases::net`].
    pub connections: Vec<(String, Option<String>)>,
}

#[derive(Debug)]
pub(super) struct Module {
    /// In the order of the module header.
    pub ports: Vec<Port>,
    pub instances: Vec<Instance>,
    /// The names of the other modules of the file.
    pub others: HashSet<String>,
    /// The net of every bit an `assign` tied to another bit.
    pub aliases: Aliases,
}

/// The nets of the bits the `assign`s of a module tie together.
#[derive(Debug, Default)]
pub(super) struct Aliases {
    /// Each tied bit and its net.
    nets: HashMap<String, String>,
    /// Each bit an `assign` drives from another, and the line of the `assign`.
    assigned: HashMap<String, usize>,
}

impl Aliases {
    /// The nets of `pairs`, each a bit of an `assign`'s left side and the
    /// bit of its right side it is tied to. A port bit names its net before
    /// any other bit does.
    ///
    /// Refused unless the right bit is all that drives the left one, as far as
    /// the netlist alone tells: `driven` holds the `input` and `inout` port
    /// bits.
    fn new(
        pairs: &[(String, String, usize)],
        ports: &HashSet<String>,
        driven: &HashSet<String>,
    ) -> Result<Self, InitError> {
        let mut sources: HashMap<&str, &str> = HashMap::new();
        let mut assigned = HashMap::new();
        for (left, right, line) in pairs {
            // A bit assigned to itself adds no driver.
            if left == right {
                continue;
            }
            if driven.contains(left) {
                return Err(unsupported(
                    *line,
                    format!("an assign to the input or inout port bit {left}"),
                ));
            }
            if sources
                .insert(left, right)
                .is_some_and(|earlier| earlier != right)
            {
                return Err(unsupported(
                    *line,
                    format!("a second source assigned to {left}"),
                ));
            }
            assigned.insert(left.clone(), *line);
        }
        let mut bits: Vec<&str> = pairs
            .iter()
            .flat_map(|(left, right, _)| [left.as_str(), right.as_str()])
            .collect();
        bits.sort_unstable();
        bits.dedup();
        let at = |bit: &str| bits.binary_search(&bit).expect("a listed bit");
        let mut parent: Vec<usize> = (0..bits.len()).collect();
        fn root(parent: &[usize], mut at: usize) -> usize {
            while parent[at] != at {
                at = parent[at];
            }
            at
        }
        for (left, right, _) in pairs {
            let (a, b) = (root(&parent, at(left)), root(&parent, at(right)));
            parent[a] = b;
        }
        let mut names: Vec<Option<usize>> = vec![None; bits.len()];
        for (index, bit) in bits.iter().enumerate() {
            let top = root(&parent, index);
            let better = names[top].is_none_or(|held| {
                (!ports.contains(*bit), *bit) < (!ports.contains(bits[held]), bits[held])
            });
            if better {
                names[top] = Some(index);
            }
        }
        let nets = bits
            .iter()
            .enumerate()
            .map(|(index, &bit)| {
                let name = bits[names[root(&parent, index)].expect("a net has a name")];
                (bit.to_owned(), name.to_owned())
            })
            .collect();
        Ok(Self { nets, assigned })
    }

    /// The line of the `assign` that drives the bit `bit`, if one does.
    pub fn assigned(&self, bit: &str) -> Option<usize> {
        self.assigned.get(bit).copied()
    }

    /// The net the bit `bit` belongs to: its own name unless an `assign`
    /// tied it to another.
    pub fn net<'a>(&'a self, bit: &'a str) -> &'a str {
        self.nets.get(bit).map_or(bit, String::as_str)
    }
}

/// The names of the bits of `name`, from the least index up.
pub(super) fn bit_names(name: &str, range: Range) -> Vec<String> {
    match range {
        None => vec![name.to_owned()],
        Some((a, b)) => (a.min(b)..=a.max(b))
            .map(|index| format!("{name}[{index}]"))
            .collect(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A simple identifier or keyword.
    Word,
    /// An escaped identifier, without its backslash; never a keyword.
    Escaped,
    /// A number, sized and based forms included.
    Number,
    Punct,
    End,
}

#[derive(Clone, Copy)]
struct Token<'a> {
    kind: Kind,
    text: &'a str,
    line: usize,
}

impl Token<'_> {
    fn is(&self, text: &str) -> bool {
        matches!(self.kind, Kind::Word | Kind::Punct) && self.text == text
    }
}

fn syntax(line: usize, message: impl Into<String>) -> InitError {
    InitError::Syntax {
        line,
        message: message.into(),
    }
}

fn unsupported(line: usize, what: impl Into<String>) -> InitError {
    InitError::Unsupported {
        line,
        what: what.into(),
    }
}

fn tokenize(source: &str) -> Result<Vec<Token<'_>>, InitError> {
    let mut tokens = Vec::new();
    let mut rest = source;
    let mut line = 1;
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    while let Some(first) = rest.chars().next() {
        let (kind, length, skip) = if first.is_ascii_whitespace() {
            (None, 1, 0)
        } else if rest.starts_with("//") || rest.starts_with("`timescale") {
            (None, rest.find('\n').unwrap_or(rest.len()), 0)
        } else if let Some(comment) = rest.strip_prefix("/*") {
            let end = comment
                .find("*/")
                .ok_or_else(|| syntax(line, "unterminated comment"))?;
            (None, end + 4, 0)
        } else if rest.starts_with("(*") && !rest[2..].trim_start().starts_with(')') {
            let end = attribute_end(rest).ok_or_else(|| syntax(line, "unterminated attribute"))?;
            (None, end, 0)
        } else if first == '\\' {
            let end = rest
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(rest.len());
            (Some(Kind::Escaped), end, 1)
        } else if first.is_ascii_alphabetic() || first == '_' || first == '$' {
            let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
            (Some(Kind::Word), end, 0)
        } else if first.is_ascii_digit() || first == '\'' {
            let end = rest
                .find(|c| !(word(c) || c == '\'' || c == '?'))
                .unwrap_or(rest.len());
            (Some(Kind::Number), end, 0)
        } else if first == '`' {
            return Err(unsupported(line, "a compiler directive"));
        } else if first == '"' {
            return Err(unsupported(line, "a string"));
        } else {
            (Some(Kind::Punct), first.len_utf8(), 0)
        };
        if let Some(kind) = kind {
            tokens.push(Token {
                kind,
                text: &rest[skip..length],
                line,
            });
        }
        line += rest[..length].matches('\n').count();
        rest = &rest[length..];
    }
    tokens.push(Token {
        kind: Kind::End,
        text: "",
        line,
    });
    Ok(tokens)
}

/// The length of the attribute instance `rest` starts with. A `*)` inside a
/// string does not close it.
fn attribute_end(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let (mut at, mut quoted) = (2, false);
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if quoted => at += 1,
            b'"' => quoted = !quoted,
            b'*' if !quoted && bytes.get(at + 1) == Some(&b')') => return Some(at + 2),
            _ => {}
        }
        at += 1;
    }
    None
}

struct Cursor<'a> {
    tokens: Vec<Token<'a>>,
    at: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Token<'a> {
        self.tokens[self.at]
    }

    fn next(&mut self) -> Token<'a> {
        let token = self.peek();
        if token.kind != Kind::End {
            self.at += 1;
        }
        token
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.peek().is(text);
        if found {
            self.next();
        }
        found
    }

    fn expect(&mut self, text: &str) -> Result<(), InitError> {
        let token = self.next();
        if token.is(text) {
            Ok(())
        } else {
            Err(syntax(
                token.line,
                format!("expected {text}, found {}", describe(token)),
            ))
        }
    }

    /// An identifier. An escaped one is kept without its backslash, and only
    /// when what remains needs no escaping in a DEF name.
    fn name(&mut self) -> Result<&'a str, InitError> {
        let token = self.next();
        match token.kind {
            Kind::Word => Ok(token.text),
            Kind::Escaped
                if !token.text.is_empty()
                    && token
                        .text
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_$.".contains(c)) =>
            {
                Ok(token.text)
            }
            Kind::Escaped => Err(unsupported(
                token.line,
                format!("the escaped identifier \\{}", token.text),
            )),
            _ => Err(syntax(
                token.line,
                format!("expected a name, found {}", describe(token)),
            )),
        }
    }

    fn integer(&mut self) -> Result<i64, InitError> {
        let negative = self.eat("-");
        let token = self.next();
        let value: i64 = token
            .text
            .parse()
            .ok()
            .filter(|_| token.kind == Kind::Number)
            .ok_or_else(|| unsupported(token.line, "an index that is not an integer"))?;
        Ok(if negative { -value } else { value })
    }

    /// `[msb:lsb]`, if one is next.
    fn range(&mut self) -> Result<Range, InitError> {
        let line = self.peek().line;
        if !self.eat("[") {
            return Ok(None);
        }
        let msb = self.integer()?;
        self.expect(":")?;
        let lsb = self.integer()?;
        self.expect("]")?;
        if msb.abs_diff(lsb) >= MAX_WIDTH {
            return Err(unsupported(line, "a vector this wide"));
        }
        Ok(Some((msb, lsb)))
    }
}

fn describe(token: Token<'_>) -> String {
    match token.kind {
        Kind::End => "the end of the file".to_owned(),
        _ => format!("`{}`", token.text),
    }
}

fn direction(token: Token<'_>) -> Option<PinDirection> {
    if token.is("input") {
        Some(PinDirection::Input)
    } else if token.is("output") {
        Some(PinDirection::Output)
    } else if token.is("inout") {
        Some(PinDirection::Inout)
    } else {
        None
    }
}

/// Reads the module `top` of `source`.
pub(super) fn read(source: &str, top: &str) -> Result<Module, InitError> {
    let mut cursor = Cursor {
        tokens: tokenize(source)?,
        at: 0,
    };
    let mut found = None;
    let mut names = HashSet::new();
    while cursor.peek().kind != Kind::End {
        let keyword = cursor.next();
        if !(keyword.is("module") || keyword.is("macromodule")) {
            return Err(unsupported(
                keyword.line,
                format!("{} outside a module", describe(keyword)),
            ));
        }
        let name_token = cursor.peek();
        // Another module may have a name this reader would not take.
        let name = name_token.text;
        if !names.insert(name.to_owned()) {
            return Err(syntax(
                name_token.line,
                format!("module {name} is defined twice"),
            ));
        }
        if name == top {
            cursor.name()?;
            found = Some(body(&mut cursor)?);
        } else {
            loop {
                let token = cursor.next();
                if token.is("endmodule") {
                    break;
                }
                if token.kind == Kind::End {
                    return Err(syntax(token.line, "missing endmodule"));
                }
            }
        }
    }
    let mut module = found.ok_or_else(|| InitError::MissingTop(top.to_owned()))?;
    names.remove(top);
    module.others = names;
    Ok(module)
}

#[derive(Default)]
struct Declarations<'a> {
    /// The header's port names, in order.
    header: Vec<&'a str>,
    ports: HashMap<&'a str, (PinDirection, Range)>,
    /// Every declared net, ports included.
    nets: HashMap<&'a str, Range>,
    wires: HashSet<&'a str>,
    /// Each bit of an `assign`'s left side with the bit of its right side,
    /// and the line of the `assign`.
    assigns: Vec<(String, String, usize)>,
}

impl<'a> Declarations<'a> {
    fn net(&mut self, line: usize, name: &'a str, range: Range) -> Result<(), InitError> {
        match self.nets.insert(name, range) {
            Some(earlier) if earlier != range => Err(syntax(
                line,
                format!("{name} is declared with two different ranges"),
            )),
            _ => Ok(()),
        }
    }

    fn port(
        &mut self,
        line: usize,
        name: &'a str,
        direction: PinDirection,
        range: Range,
    ) -> Result<(), InitError> {
        if self.ports.insert(name, (direction, range)).is_some() {
            return Err(syntax(line, format!("port {name} is declared twice")));
        }
        self.net(line, name, range)
    }

    /// The bit a connection names, after its identifier.
    fn bit(&self, cursor: &mut Cursor<'a>) -> Result<String, InitError> {
        let line = cursor.peek().line;
        if cursor.peek().kind == Kind::Number {
            return Err(unsupported(line, "a constant connection"));
        }
        if cursor.peek().is("{") {
            return Err(unsupported(line, "a concatenation"));
        }
        let name = cursor.name()?;
        let range = *self
            .nets
            .get(name)
            .ok_or_else(|| unsupported(line, format!("the undeclared net {name}")))?;
        if cursor.eat("[") {
            let index = cursor.integer()?;
            if cursor.peek().is(":") {
                return Err(unsupported(line, "a part select"));
            }
            cursor.expect("]")?;
            match range {
                Some((a, b)) if (a.min(b)..=a.max(b)).contains(&index) => {
                    Ok(format!("{name}[{index}]"))
                }
                _ => Err(syntax(
                    line,
                    format!("{name}[{index}] is outside the declaration of {name}"),
                )),
            }
        } else {
            let mut bits = bit_names(name, range);
            match bits.len() {
                1 => Ok(bits.remove(0)),
                width => Err(unsupported(
                    line,
                    format!("the {width}-bit {name} on one pin"),
                )),
            }
        }
    }

    /// The bits, the declaration's left index first, of a net, a bit select or a part
    /// select of a declared net: one side of an `assign`.
    fn operand(&self, cursor: &mut Cursor<'a>) -> Result<Vec<String>, InitError> {
        let line = cursor.peek().line;
        if cursor.peek().kind == Kind::Number {
            return Err(unsupported(line, "a constant assignment"));
        }
        let name = cursor.name()?;
        let range = *self
            .nets
            .get(name)
            .ok_or_else(|| unsupported(line, format!("the undeclared net {name}")))?;
        // Bits pair off by position, so both forms of operand list them in
        // the declaration's order: its left index first.
        let ascending = range.is_some_and(|(left, right)| left < right);
        if !cursor.eat("[") {
            let mut bits = bit_names(name, range);
            if !ascending {
                bits.reverse();
            }
            return Ok(bits);
        }
        let first = cursor.integer()?;
        let second = if cursor.eat(":") {
            Some(cursor.integer()?)
        } else {
            None
        };
        cursor.expect("]")?;
        let last = second.unwrap_or(first);
        let (low, high) = (first.min(last), first.max(last));
        let (a, b) = match range {
            Some((a, b)) => (a, b),
            None => return Err(syntax(line, format!("{name}[{high}:{low}] is a scalar"))),
        };
        if !(a.min(b)..=a.max(b)).contains(&low) || !(a.min(b)..=a.max(b)).contains(&high) {
            return Err(syntax(
                line,
                format!("{name}[{high}:{low}] is outside the declaration of {name}"),
            ));
        }
        // Clause 4.2.1: a part select is written the way its net is declared.
        if first != last && (first < last) != ascending {
            return Err(syntax(
                line,
                format!("{name}[{first}:{last}] runs against the declaration of {name}"),
            ));
        }
        let mut bits: Vec<String> = (low..=high)
            .map(|index| format!("{name}[{index}]"))
            .collect();
        if !ascending {
            bits.reverse();
        }
        Ok(bits)
    }
}

/// A module from its name to its `endmodule`.
fn body<'a>(cursor: &mut Cursor<'a>) -> Result<Module, InitError> {
    let mut declared = Declarations::default();
    if cursor.peek().is("#") {
        return Err(unsupported(cursor.peek().line, "a module parameter"));
    }
    if cursor.eat("(") && !cursor.eat(")") {
        // A direction and range in the header carry to the names after them.
        let mut carried = None;
        loop {
            let line = cursor.peek().line;
            if let Some(direction) = direction(cursor.peek()) {
                cursor.next();
                cursor.eat("wire");
                carried = Some((direction, cursor.range()?));
            }
            let name = cursor.name()?;
            declared.header.push(name);
            if let Some((direction, range)) = carried {
                declared.port(line, name, direction, range)?;
            }
            if !cursor.eat(",") {
                break;
            }
        }
        cursor.expect(")")?;
    }
    cursor.expect(";")?;

    let mut instances: Vec<Instance> = Vec::new();
    let mut instance_names = HashSet::new();
    loop {
        let token = cursor.peek();
        if cursor.eat("endmodule") {
            break;
        }
        if token.kind == Kind::End {
            return Err(syntax(token.line, "missing endmodule"));
        }
        if let Some(direction) = direction(token) {
            cursor.next();
            cursor.eat("wire");
            let range = cursor.range()?;
            loop {
                let name = cursor.name()?;
                if !declared.header.contains(&name) {
                    return Err(syntax(
                        token.line,
                        format!("{name} is not in the port list"),
                    ));
                }
                declared.port(token.line, name, direction, range)?;
                if !cursor.eat(",") {
                    break;
                }
            }
            cursor.expect(";")?;
        } else if cursor.eat("wire") {
            let range = cursor.range()?;
            loop {
                let name = cursor.name()?;
                if !declared.wires.insert(name) {
                    return Err(syntax(token.line, format!("{name} is declared twice")));
                }
                declared.net(token.line, name, range)?;
                if cursor.peek().is("=") {
                    return Err(unsupported(token.line, "a net declaration assignment"));
                }
                if !cursor.eat(",") {
                    break;
                }
            }
            cursor.expect(";")?;
        } else if cursor.eat("assign") {
            let left = declared.operand(cursor)?;
            cursor.expect("=")?;
            let mut right = Vec::new();
            let mut sides = |cursor: &mut Cursor<'a>, end: &[&str]| -> Result<(), InitError> {
                right.extend(declared.operand(cursor)?);
                if !end.iter().any(|end| cursor.peek().is(end)) {
                    return Err(unsupported(token.line, "an assignment of an expression"));
                }
                Ok(())
            };
            if cursor.eat("{") {
                loop {
                    sides(cursor, &[",", "}"])?;
                    if !cursor.eat(",") {
                        break;
                    }
                }
                cursor.expect("}")?;
            } else {
                sides(cursor, &[";"])?;
            }
            cursor.expect(";")?;
            if left.len() != right.len() {
                return Err(syntax(
                    token.line,
                    format!("an assign of {} bits to {}", right.len(), left.len()),
                ));
            }
            declared.assigns.extend(
                left.into_iter()
                    .zip(right)
                    .map(|(left, right)| (left, right, token.line)),
            );
        } else {
            let instance = instance(cursor, &declared)?;
            if !instance_names.insert(instance.name.clone()) {
                return Err(syntax(
                    token.line,
                    format!("instance {} is defined twice", instance.name),
                ));
            }
            instances.push(instance);
        }
    }

    let mut ports = Vec::new();
    for name in &declared.header {
        let (direction, range) = declared.ports.remove(name).ok_or_else(|| {
            syntax(
                cursor.peek().line,
                format!("port {name} has no direction or is listed twice"),
            )
        })?;
        ports.push(Port {
            name: (*name).to_owned(),
            direction,
            range,
        });
    }
    let mut port_bits = HashSet::new();
    let mut driven = HashSet::new();
    for port in &ports {
        for bit in bit_names(&port.name, port.range) {
            if port.direction != PinDirection::Output {
                driven.insert(bit.clone());
            }
            port_bits.insert(bit);
        }
    }
    let aliases = Aliases::new(&declared.assigns, &port_bits, &driven)?;
    Ok(Module {
        ports,
        instances,
        others: HashSet::new(),
        aliases,
    })
}

/// Words that begin a module item this reader does not take.
const UNSUPPORTED_ITEMS: &[&str] = &[
    "always",
    "and",
    "buf",
    "bufif0",
    "bufif1",
    "defparam",
    "event",
    "for",
    "function",
    "generate",
    "genvar",
    "initial",
    "integer",
    "localparam",
    "nand",
    "nmos",
    "nor",
    "not",
    "notif0",
    "notif1",
    "or",
    "parameter",
    "pmos",
    "pulldown",
    "pullup",
    "real",
    "reg",
    "specify",
    "supply0",
    "supply1",
    "task",
    "time",
    "tran",
    "tri",
    "tri0",
    "tri1",
    "triand",
    "trior",
    "trireg",
    "wand",
    "wor",
    "xnor",
    "xor",
];

/// `cell name ( .pin(net), ... ) ;`
fn instance<'a>(
    cursor: &mut Cursor<'a>,
    declared: &Declarations<'a>,
) -> Result<Instance, InitError> {
    let token = cursor.peek();
    if token.kind == Kind::Word && UNSUPPORTED_ITEMS.contains(&token.text) {
        return Err(unsupported(token.line, format!("`{}`", token.text)));
    }
    let cell = cursor.name()?.to_owned();
    if cursor.peek().is("#") {
        return Err(unsupported(token.line, "a parameter value assignment"));
    }
    let name = cursor.name()?.to_owned();
    if cursor.peek().is("[") {
        return Err(unsupported(token.line, "an array of instances"));
    }
    cursor.expect("(")?;
    let mut connections: Vec<(String, Option<String>)> = Vec::new();
    let mut pins = HashSet::new();
    if !cursor.eat(")") {
        loop {
            let line = cursor.peek().line;
            if !cursor.eat(".") {
                return Err(unsupported(line, "a positional port connection"));
            }
            let pin = cursor.name()?.to_owned();
            cursor.expect("(")?;
            let net = if cursor.peek().is(")") {
                None
            } else {
                Some(declared.bit(cursor)?)
            };
            cursor.expect(")")?;
            if !pins.insert(pin.clone()) {
                return Err(syntax(
                    line,
                    format!("instance {name} connects pin {pin} twice"),
                ));
            }
            connections.push((pin, net));
            if !cursor.eat(",") {
                break;
            }
        }
        cursor.expect(")")?;
    }
    if cursor.peek().is(",") {
        return Err(unsupported(
            token.line,
            "several instances in one statement",
        ));
    }
    cursor.expect(";")?;
    Ok(Instance {
        cell,
        name,
        connections,
    })
}
