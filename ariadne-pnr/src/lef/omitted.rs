//! Standard statements the reader accepts without modelling, and the record
//! it keeps of them.
//!
//! [`STATEMENTS`] gives each such statement its keyword, the blocks it is
//! legal in and its body, transcribed from the grammar of the *LEF/DEF 5.8
//! Language Reference*, “LEF Syntax”: “Bus Bit Characters”, “Clearance
//! Measure”, “Divider Character”, “No Wire Extension At Pin”, “Property
//! Definitions”, “Units”, “Use Min Spacing”, “Via”, “Layer (Cut)”, “Layer
//! (Masterslice or Overlap)”, “Layer (Routing)” and “Macro Pin”. The reader
//! consumes a statement through its own terminator, checking each keyword,
//! value position and separator against that body, and counts it in
//! [`Omissions`]. A value is checked to be a number, a name or a quoted
//! string, the cut count of `MINIMUMCUT` to be an integer, and the string of
//! a pin's `NETEXPR` to hold its property name and its default net name. It
//! is not scaled to database units, compared with its neighbours or kept. A
//! keyword
//! with no row for the block it stands in is a diagnostic: nothing is matched
//! by prefix or skipped to the next semicolon.
//!
//! The library-level `SPACING` block is read in the form the Nangate45
//! platform writes: `SAMENET layerName layerName minSpacing [STACK] ;`
//! entries, closed by `END SPACING`. Other entries the reference may give
//! the block are not read.

use crate::diagnostic::{Diagnostic, Span};
use crate::tokens::{valid_name, Token, Tokens};
use OmissionContext::{
    CutLayer, Library, MacroPin, MastersliceLayer, OverlapLayer, RoutingLayer, Units, Via,
};
use Part::{
    Delimiters, Either, Integer, Maybe, Name, NetExpression, Number, OneOf, Oxide, Quoted, Repeat,
    Sequence, Word,
};

/// The block an omitted statement was written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OmissionContext {
    /// Directly in the library, outside every block.
    Library,
    /// In the `UNITS` block.
    Units,
    /// In a `LAYER` of `TYPE ROUTING`.
    RoutingLayer,
    /// In a `LAYER` of `TYPE CUT`.
    CutLayer,
    /// In a `LAYER` of `TYPE MASTERSLICE`.
    MastersliceLayer,
    /// In a `LAYER` of `TYPE OVERLAP`.
    OverlapLayer,
    /// In a fixed `VIA`.
    Via,
    /// In a macro `PIN`, outside its `PORT` blocks.
    MacroPin,
}

/// The input an [`Omission`] span is a byte range of.
///
/// [`Span`](crate::diagnostic::Span) is a bare byte range, so the record
/// names the input it indexes. The technology file and the cell files are
/// read separately, and the same statement can stand in both at different
/// offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OmissionInput {
    /// The source given to [`parse`](super::parse).
    Technology,
    /// A source given to [`load_cells`](super::load_cells).
    Cells,
}

/// One kind of omitted statement: a keyword in one kind of block, in one
/// input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omission {
    /// The input `first` is a byte range of.
    pub input: OmissionInput,
    pub context: OmissionContext,
    /// The keyword that opens the statement, in upper case whatever the
    /// source spelled.
    pub keyword: &'static str,
    /// How many statements of this kind that input held.
    pub count: usize,
    /// Where the keyword of the first of them is, as a byte range of the
    /// input `input` names.
    pub first: Span,
}

/// Every standard statement [`parse`](super::parse) and
/// [`load_cells`](super::load_cells) consumed without modelling it: nothing
/// the reader accepts is dropped without a count here.
///
/// The record is deterministic. Statements aggregate by kind, a keyword in one
/// kind of block in one input, and the kinds are listed in the order the
/// inputs first used them: the technology file's kinds, then those of the cell
/// files in load order. A kind that the technology file and a cell file both
/// use is listed twice, once per input, each with its own count and first
/// span. It is also bounded: [`kinds`](Self::kinds) holds at most
/// [`MAX_KINDS`](Self::MAX_KINDS) entries however many statements and inputs
/// there are. The statements of any further kind are counted in
/// [`unlisted`](Self::unlisted) and in [`statements`](Self::statements), so a
/// nonzero `unlisted` tells the caller that the detail is incomplete while the
/// total stays exact. The kinds this reader recognises number fewer than the
/// bound, so `unlisted` is zero for every source it reads today.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Omissions {
    kinds: Vec<Omission>,
    unlisted: usize,
}

impl Omissions {
    /// The most kinds listed in detail.
    pub const MAX_KINDS: usize = 128;

    /// The kinds of omitted statement, in order of first use.
    pub fn kinds(&self) -> &[Omission] {
        &self.kinds
    }

    /// The number of omitted statements, of listed and unlisted kinds alike.
    pub fn statements(&self) -> usize {
        self.unlisted + self.kinds.iter().map(|kind| kind.count).sum::<usize>()
    }

    /// The number of omitted statements whose kind [`kinds`](Self::kinds)
    /// has no room for. Zero when the detail is complete.
    pub fn unlisted(&self) -> usize {
        self.unlisted
    }

    /// Whether the reader modelled every statement of the source.
    pub fn is_empty(&self) -> bool {
        self.kinds.is_empty() && self.unlisted == 0
    }

    pub(super) fn record(
        &mut self,
        input: OmissionInput,
        context: OmissionContext,
        keyword: &'static str,
        span: Span,
    ) {
        let listed = self
            .kinds
            .iter_mut()
            .find(|kind| kind.input == input && kind.context == context && kind.keyword == keyword);
        if let Some(kind) = listed {
            kind.count += 1;
        } else if self.kinds.len() < Self::MAX_KINDS {
            self.kinds.push(Omission {
                input,
                context,
                keyword,
                count: 1,
                first: span,
            });
        } else {
            self.unlisted += 1;
        }
    }

    /// Add the statements of `other` to this record. A kind both records
    /// list keeps this record's first span and takes the other's count; a
    /// kind only `other` lists follows this record's kinds.
    pub(super) fn absorb(&mut self, other: Self) {
        for kind in other.kinds {
            let listed = self.kinds.iter().position(|mine| {
                mine.input == kind.input
                    && mine.context == kind.context
                    && mine.keyword == kind.keyword
            });
            match listed {
                Some(index) => self.kinds[index].count += kind.count,
                None if self.kinds.len() < Self::MAX_KINDS => self.kinds.push(kind),
                None => self.unlisted += kind.count,
            }
        }
        self.unlisted += other.unlisted;
    }
}

/// One element of a statement body.
#[derive(Clone, Copy)]
enum Part {
    /// This keyword or punctuation mark. Keywords match in any ASCII case.
    Word(&'static str),
    /// One of these keywords.
    OneOf(&'static [&'static str]),
    /// A finite number, with or without a fraction and an exponent.
    Number,
    /// An integer: decimal digits after an optional sign, with no fraction
    /// and no exponent.
    Integer,
    /// An identifier.
    Name,
    /// A double-quoted string.
    Quoted,
    /// This many delimiter characters in double quotes.
    Delimiters(usize),
    /// An oxide model, from `OXIDE1` to the one this number names.
    Oxide(u8),
    /// A double-quoted string that holds a property name and a default net
    /// name: `"netExprPropName defaultNetName"`.
    NetExpression,
    /// All of these parts in order.
    Sequence(&'static [Part]),
    /// These parts, when the first of them comes next.
    Maybe(&'static [Part]),
    /// These parts once, then again for as long as the first of them comes
    /// next.
    Repeat(&'static [Part]),
    /// The first alternative whose first part comes next.
    Either(&'static [&'static [Part]]),
}

/// How a statement closes.
#[derive(Clone, Copy)]
enum Close {
    /// With `;`.
    Semicolon,
    /// With `END` and the keyword that opened it.
    End,
}

/// A statement the reader consumes without modelling.
pub(super) struct Statement {
    /// The keyword that opens the statement, as the reference spells it.
    pub keyword: &'static str,
    contexts: &'static [OmissionContext],
    body: &'static [Part],
    close: Close,
}

const fn statement(
    contexts: &'static [OmissionContext],
    keyword: &'static str,
    body: &'static [Part],
) -> Statement {
    Statement {
        keyword,
        contexts,
        body,
        close: Close::Semicolon,
    }
}

const IN_LIBRARY: &[OmissionContext] = &[Library];
const IN_UNITS: &[OmissionContext] = &[Units];
const IN_ROUTING: &[OmissionContext] = &[RoutingLayer];
const IN_CUT: &[OmissionContext] = &[CutLayer];
const IN_PIN: &[OmissionContext] = &[MacroPin];
const IN_ROUTING_OR_CUT: &[OmissionContext] = &[RoutingLayer, CutLayer];
const WITH_PROPERTIES: &[OmissionContext] =
    &[RoutingLayer, CutLayer, MastersliceLayer, OverlapLayer, Via];

const ONE_NUMBER: &[Part] = &[Number];
const RANGE: &[Part] = &[Word("RANGE"), Number, Number];
const POINT: &[Part] = &[Word("("), Number, Number, Word(")")];
/// `( ( x1 y1 ) ( x2 y2 ) ... )`
const POINT_LIST: &[Part] = &[Word("("), Sequence(POINT), Repeat(POINT), Word(")")];
/// `{value | PWL ( ( d1 r1 ) ( d2 r2 ) ... )}`
const RATIO: &[Part] = &[Either(&[ONE_NUMBER, &[Word("PWL"), Sequence(POINT_LIST)]])];
/// `value [DIFFUSEONLY]`
const FACTOR: &[Part] = &[Number, Maybe(&[Word("DIFFUSEONLY")])];
/// `value [LAYER layerName]`: a pin's antenna area, for one layer when
/// `LAYER` is named.
const PIN_AREA: &[Part] = &[Number, Maybe(&[Word("LAYER"), Name])];
const LIMIT: &[&str] = &["PEAK", "AVERAGE", "RMS"];
/// The last oxide model a layer's `ANTENNAMODEL` names.
const LAYER_OXIDES: u8 = 32;
/// The last oxide model a pin's `ANTENNAMODEL` names: “Macro Pin” lists
/// `OXIDE1` to `OXIDE4`.
const PIN_OXIDES: u8 = 4;

static STATEMENTS: &[Statement] = &[
    statement(IN_LIBRARY, "BUSBITCHARS", &[Delimiters(2)]),
    statement(IN_LIBRARY, "DIVIDERCHAR", &[Delimiters(1)]),
    statement(
        IN_LIBRARY,
        "CLEARANCEMEASURE",
        &[OneOf(&["MAXXY", "EUCLIDEAN"])],
    ),
    statement(IN_LIBRARY, "NOWIREEXTENSIONATPIN", &[OneOf(&["ON", "OFF"])]),
    statement(
        IN_LIBRARY,
        "USEMINSPACING",
        &[Word("OBS"), OneOf(&["ON", "OFF"])],
    ),
    // {objectType propName propType [RANGE min max] [value | "stringValue"] ;} ...
    // The reference limits RANGE to the numeric types.
    Statement {
        keyword: "PROPERTYDEFINITIONS",
        contexts: IN_LIBRARY,
        body: &[Maybe(&[Repeat(&[
            OneOf(&[
                "LAYER",
                "LIBRARY",
                "MACRO",
                "NONDEFAULTRULE",
                "PIN",
                "VIA",
                "VIARULE",
            ]),
            Name,
            Either(&[
                &[Word("STRING"), Maybe(&[Quoted])],
                &[OneOf(&["INTEGER", "REAL"]), Maybe(RANGE), Maybe(ONE_NUMBER)],
            ]),
            Word(";"),
        ])])],
        close: Close::End,
    },
    // The library-level SPACING block, as the Nangate45 platform writes it:
    // SAMENET entries, each closed by `;`, the block by END SPACING.
    Statement {
        keyword: "SPACING",
        contexts: IN_LIBRARY,
        body: &[Maybe(&[Repeat(&[
            Word("SAMENET"),
            Name,
            Name,
            Number,
            Maybe(&[Word("STACK")]),
            Word(";"),
        ])])],
        close: Close::End,
    },
    // Every UNITS entry but DATABASE MICRONS, which sets the scale.
    statement(IN_UNITS, "TIME", &[Word("NANOSECONDS"), Number]),
    statement(IN_UNITS, "CAPACITANCE", &[Word("PICOFARADS"), Number]),
    statement(IN_UNITS, "RESISTANCE", &[Word("OHMS"), Number]),
    statement(IN_UNITS, "POWER", &[Word("MILLIWATTS"), Number]),
    statement(IN_UNITS, "CURRENT", &[Word("MILLIAMPS"), Number]),
    statement(IN_UNITS, "VOLTAGE", &[Word("VOLTS"), Number]),
    statement(IN_UNITS, "FREQUENCY", &[Word("MEGAHERTZ"), Number]),
    // The reader keeps `SPACING minSpacing ;` and sends the qualified forms
    // here.
    statement(
        IN_ROUTING,
        "SPACING",
        &[
            Number,
            Either(&[
                &[
                    Word("RANGE"),
                    Number,
                    Number,
                    Maybe(&[Either(&[
                        &[Word("USELENGTHTHRESHOLD")],
                        &[Word("INFLUENCE"), Number, Maybe(RANGE)],
                        RANGE,
                    ])]),
                ],
                &[Word("LENGTHTHRESHOLD"), Number, Maybe(RANGE)],
                &[
                    Word("ENDOFLINE"),
                    Number,
                    Word("WITHIN"),
                    Number,
                    Maybe(&[
                        Word("PARALLELEDGE"),
                        Number,
                        Word("WITHIN"),
                        Number,
                        Maybe(&[Word("TWOEDGES")]),
                    ]),
                ],
                &[Word("SAMENET"), Maybe(&[Word("PGONLY")])],
                &[Word("NOTCHLENGTH"), Number],
                &[
                    Word("ENDOFNOTCHWIDTH"),
                    Number,
                    Word("NOTCHSPACING"),
                    Number,
                    Word("NOTCHLENGTH"),
                    Number,
                ],
            ]),
        ],
    ),
    // Each of the three tables is a statement of its own.
    statement(
        IN_ROUTING,
        "SPACINGTABLE",
        &[Either(&[
            &[
                Word("PARALLELRUNLENGTH"),
                Repeat(ONE_NUMBER),
                Repeat(&[Word("WIDTH"), Number, Repeat(ONE_NUMBER)]),
            ],
            &[
                Word("INFLUENCE"),
                Repeat(&[
                    Word("WIDTH"),
                    Number,
                    Word("WITHIN"),
                    Number,
                    Word("SPACING"),
                    Number,
                ]),
            ],
            &[
                Word("TWOWIDTHS"),
                Repeat(&[
                    Word("WIDTH"),
                    Number,
                    Maybe(&[Word("PRL"), Number]),
                    Repeat(ONE_NUMBER),
                ]),
            ],
        ])],
    ),
    statement(IN_ROUTING, "MINWIDTH", ONE_NUMBER),
    statement(IN_ROUTING, "MAXWIDTH", ONE_NUMBER),
    statement(IN_ROUTING, "AREA", ONE_NUMBER),
    statement(
        IN_ROUTING,
        "MINENCLOSEDAREA",
        &[Number, Maybe(&[Word("WIDTH"), Number])],
    ),
    // numCuts is an integer. The width, distances and length are numbers.
    statement(
        IN_ROUTING,
        "MINIMUMCUT",
        &[
            Integer,
            Word("WIDTH"),
            Number,
            Maybe(&[Word("WITHIN"), Number]),
            Maybe(&[OneOf(&["FROMABOVE", "FROMBELOW"])]),
            Maybe(&[Word("LENGTH"), Number, Word("WITHIN"), Number]),
        ],
    ),
    statement(IN_ROUTING, "THICKNESS", ONE_NUMBER),
    statement(IN_ROUTING, "HEIGHT", ONE_NUMBER),
    statement(IN_ROUTING, "RESISTANCE", &[Word("RPERSQ"), Number]),
    statement(IN_ROUTING, "CAPACITANCE", &[Word("CPERSQDIST"), Number]),
    statement(IN_ROUTING, "EDGECAPACITANCE", ONE_NUMBER),
    statement(IN_ROUTING, "MINIMUMDENSITY", ONE_NUMBER),
    statement(IN_ROUTING, "MAXIMUMDENSITY", ONE_NUMBER),
    statement(IN_ROUTING, "DENSITYCHECKWINDOW", &[Number, Number]),
    statement(IN_ROUTING, "DENSITYCHECKSTEP", ONE_NUMBER),
    statement(IN_ROUTING, "FILLACTIVESPACING", ONE_NUMBER),
    // The inner semicolons close the FREQUENCY and WIDTH headings. The
    // statement closes after the table entries.
    statement(
        IN_ROUTING,
        "ACCURRENTDENSITY",
        &[
            OneOf(LIMIT),
            Either(&[
                ONE_NUMBER,
                &[
                    Word("FREQUENCY"),
                    Repeat(ONE_NUMBER),
                    Word(";"),
                    Maybe(&[Word("WIDTH"), Repeat(ONE_NUMBER), Word(";")]),
                    Word("TABLEENTRIES"),
                    Repeat(ONE_NUMBER),
                ],
            ]),
        ],
    ),
    statement(
        IN_ROUTING,
        "DCCURRENTDENSITY",
        &[
            Word("AVERAGE"),
            Either(&[
                ONE_NUMBER,
                &[
                    Word("WIDTH"),
                    Repeat(ONE_NUMBER),
                    Word(";"),
                    Word("TABLEENTRIES"),
                    Repeat(ONE_NUMBER),
                ],
            ]),
        ],
    ),
    // The reader keeps `SPACING cutSpacing [CENTERTOCENTER] [SAMENET] ;` and
    // sends the forms with a further qualifier here.
    statement(
        IN_CUT,
        "SPACING",
        &[
            Number,
            Maybe(&[Word("CENTERTOCENTER")]),
            Maybe(&[Word("SAMENET")]),
            Either(&[
                &[Word("LAYER"), Name, Maybe(&[Word("STACK")])],
                &[
                    Word("ADJACENTCUTS"),
                    OneOf(&["2", "3", "4"]),
                    Word("WITHIN"),
                    Number,
                    Maybe(&[Word("EXCEPTSAMEPGNET")]),
                ],
                &[Word("PARALLELOVERLAP")],
                &[Word("AREA"), Number],
            ]),
        ],
    ),
    statement(
        IN_CUT,
        "SPACINGTABLE",
        &[
            Word("ORTHOGONAL"),
            Repeat(&[Word("WITHIN"), Number, Word("SPACING"), Number]),
        ],
    ),
    statement(
        IN_CUT,
        "ARRAYSPACING",
        &[
            Maybe(&[Word("LONGARRAY")]),
            Maybe(&[Word("WIDTH"), Number]),
            Word("CUTSPACING"),
            Number,
            Repeat(&[Word("ARRAYCUTS"), Number, Word("SPACING"), Number]),
        ],
    ),
    statement(
        IN_CUT,
        "PREFERENCLOSURE",
        &[
            Maybe(&[OneOf(&["ABOVE", "BELOW"])]),
            Number,
            Number,
            Maybe(&[Word("WIDTH"), Number]),
        ],
    ),
    statement(IN_CUT, "RESISTANCE", ONE_NUMBER),
    statement(
        IN_CUT,
        "ACCURRENTDENSITY",
        &[
            OneOf(LIMIT),
            Either(&[
                ONE_NUMBER,
                &[
                    Word("FREQUENCY"),
                    Repeat(ONE_NUMBER),
                    Word(";"),
                    Maybe(&[Word("CUTAREA"), Repeat(ONE_NUMBER), Word(";")]),
                    Word("TABLEENTRIES"),
                    Repeat(ONE_NUMBER),
                ],
            ]),
        ],
    ),
    statement(
        IN_CUT,
        "DCCURRENTDENSITY",
        &[
            Word("AVERAGE"),
            Either(&[
                ONE_NUMBER,
                &[
                    Word("CUTAREA"),
                    Repeat(ONE_NUMBER),
                    Word(";"),
                    Word("TABLEENTRIES"),
                    Repeat(ONE_NUMBER),
                ],
            ]),
        ],
    ),
    // The process antenna statements, each by its own keyword. The side
    // area ones belong to routing layers alone.
    statement(IN_ROUTING_OR_CUT, "ANTENNAMODEL", &[Oxide(LAYER_OXIDES)]),
    statement(IN_ROUTING_OR_CUT, "ANTENNAAREARATIO", ONE_NUMBER),
    statement(IN_ROUTING_OR_CUT, "ANTENNADIFFAREARATIO", RATIO),
    statement(IN_ROUTING_OR_CUT, "ANTENNACUMAREARATIO", ONE_NUMBER),
    statement(IN_ROUTING_OR_CUT, "ANTENNACUMDIFFAREARATIO", RATIO),
    statement(IN_ROUTING_OR_CUT, "ANTENNAAREAFACTOR", FACTOR),
    statement(IN_ROUTING, "ANTENNASIDEAREARATIO", ONE_NUMBER),
    statement(IN_ROUTING, "ANTENNADIFFSIDEAREARATIO", RATIO),
    statement(IN_ROUTING, "ANTENNACUMSIDEAREARATIO", ONE_NUMBER),
    statement(IN_ROUTING, "ANTENNACUMDIFFSIDEAREARATIO", RATIO),
    statement(IN_ROUTING, "ANTENNASIDEAREAFACTOR", FACTOR),
    statement(IN_ROUTING_OR_CUT, "ANTENNACUMROUTINGPLUSCUT", &[]),
    statement(IN_ROUTING_OR_CUT, "ANTENNAGATEPLUSDIFF", ONE_NUMBER),
    statement(IN_ROUTING_OR_CUT, "ANTENNAAREAMINUSDIFF", ONE_NUMBER),
    statement(IN_ROUTING_OR_CUT, "ANTENNAAREADIFFREDUCEPWL", POINT_LIST),
    // PROPERTY propName propVal ; with a number or a quoted string as value.
    statement(
        WITH_PROPERTIES,
        "PROPERTY",
        &[Name, Either(&[&[Quoted], ONE_NUMBER])],
    ),
    // “Macro Pin”: the antenna areas of the pin, its oxide model, its shape
    // and the expression that names its net. The antenna rules themselves
    // belong to the layers. A pin names one of four oxide models, and
    // NETEXPR "netExprPropName defaultNetName" holds both names inside its
    // quotes, with the semicolon straight after them.
    statement(IN_PIN, "ANTENNAPARTIALMETALAREA", PIN_AREA),
    statement(IN_PIN, "ANTENNAPARTIALMETALSIDEAREA", PIN_AREA),
    statement(IN_PIN, "ANTENNAGATEAREA", PIN_AREA),
    statement(IN_PIN, "ANTENNADIFFAREA", PIN_AREA),
    statement(IN_PIN, "ANTENNAMODEL", &[Oxide(PIN_OXIDES)]),
    statement(IN_PIN, "SHAPE", &[OneOf(&["ABUTMENT", "RING", "FEEDTHRU"])]),
    statement(IN_PIN, "NETEXPR", &[NetExpression]),
];

/// The statement `key` opens when it stands in `context`, if it is one the
/// reader consumes without modelling.
pub(super) fn find(context: OmissionContext, key: Token<'_>) -> Option<&'static Statement> {
    STATEMENTS.iter().find(|statement| {
        key.is_keyword(statement.keyword) && statement.contexts.contains(&context)
    })
}

impl Statement {
    /// Consume the statement after its keyword, through its terminator.
    pub(super) fn consume(&self, tokens: &mut Tokens<'_>) -> Result<(), Diagnostic> {
        consume(tokens, self.body)?;
        match self.close {
            Close::Semicolon => tokens.expect(";"),
            Close::End => {
                tokens.expect("END")?;
                tokens.expect(self.keyword)
            }
        }
    }
}

fn consume(tokens: &mut Tokens<'_>, parts: &[Part]) -> Result<(), Diagnostic> {
    for part in parts {
        match part {
            Sequence(inner) => consume(tokens, inner)?,
            Maybe(inner) => {
                if comes_next(tokens, &inner[0]) {
                    consume(tokens, inner)?;
                }
            }
            Repeat(inner) => loop {
                consume(tokens, inner)?;
                if !comes_next(tokens, &inner[0]) {
                    break;
                }
            },
            Either(alternatives) => {
                let alternative = alternatives
                    .iter()
                    .find(|parts| comes_next(tokens, &parts[0]))
                    .ok_or_else(|| expected(tokens, part))?;
                consume(tokens, alternative)?;
            }
            Name => {
                tokens.name()?;
            }
            Quoted => {
                tokens.quoted(None)?;
            }
            Delimiters(count) => {
                tokens.quoted(Some(*count))?;
            }
            NetExpression => {
                let expression = tokens.quoted(None)?;
                if !is_net_expression(expression.text) {
                    return Err(expression.span.error(
                        "expected an alphanumeric property name and a default net name in the quotes",
                    ));
                }
            }
            Word(_) | OneOf(_) | Number | Integer | Oxide(_) => {
                if !comes_next(tokens, part) {
                    return Err(expected(tokens, part));
                }
                tokens.next();
            }
        }
    }
    Ok(())
}

/// Whether the next token can open `part`. A sequence is judged by its first
/// part, so no sequence in [`STATEMENTS`] opens with an optional one.
fn comes_next(tokens: &Tokens<'_>, part: &Part) -> bool {
    let next = tokens.peek();
    match part {
        Word(word) => next.is_keyword(word),
        OneOf(words) => words.iter().any(|word| next.is_keyword(word)),
        Number => is_number(next.text),
        Integer => is_integer(next.text),
        Name => !next.text.is_empty() && next.text != ";",
        Quoted | Delimiters(_) | NetExpression => next.text.starts_with('"'),
        Oxide(last) => is_oxide(next.text, *last),
        Sequence(parts) | Maybe(parts) | Repeat(parts) => comes_next(tokens, &parts[0]),
        Either(alternatives) => alternatives
            .iter()
            .any(|parts| comes_next(tokens, &parts[0])),
    }
}

fn expected(tokens: &Tokens<'_>, part: &Part) -> Diagnostic {
    tokens
        .peek()
        .span
        .error(format_args!("expected {}", describe(part)))
}

fn describe(part: &Part) -> String {
    match part {
        Word(word) => (*word).into(),
        OneOf(words) => words.join(" or "),
        Number => "a number".into(),
        Integer => "an integer".into(),
        Name => "a name".into(),
        Quoted | NetExpression => "a quoted string".into(),
        Delimiters(count) => format!("{count} quoted delimiter characters"),
        Oxide(last) => format!("OXIDE1 to OXIDE{last}"),
        Sequence(parts) | Maybe(parts) | Repeat(parts) => describe(&parts[0]),
        Either(alternatives) => alternatives
            .iter()
            .map(|parts| describe(&parts[0]))
            .collect::<Vec<_>>()
            .join(" or "),
    }
}

fn is_number(text: &str) -> bool {
    text.parse::<f64>().is_ok_and(f64::is_finite)
}

fn is_integer(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|digit| digit.is_ascii_digit())
}

/// Whether `text` names an oxide model from `OXIDE1` to `OXIDE` and `last`.
fn is_oxide(text: &str, last: u8) -> bool {
    let Some((head, number)) = text.split_at_checked(5) else {
        return false;
    };
    head.eq_ignore_ascii_case("OXIDE")
        && !number.starts_with(['0', '+'])
        && number.parse::<u8>().is_ok_and(|n| (1..=last).contains(&n))
}

/// Whether `quoted`, a string with both of its quotes, holds a property name
/// and a default net name and nothing more. White space separates the two.
/// “Macro Pin” makes the property name a simple identifier, alphanumeric
/// characters of which the first is not a digit, and the default net name
/// any legal net name.
fn is_net_expression(quoted: &str) -> bool {
    let mut names = quoted[1..quoted.len() - 1].split_ascii_whitespace();
    let (Some(property), Some(net), None) = (names.next(), names.next(), names.next()) else {
        return false;
    };
    property
        .bytes()
        .all(|letter| letter.is_ascii_alphanumeric())
        && !property.starts_with(|first: char| first.is_ascii_digit())
        && valid_name(net)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTEXTS: [OmissionContext; 8] = [
        Library,
        Units,
        RoutingLayer,
        CutLayer,
        MastersliceLayer,
        OverlapLayer,
        Via,
        MacroPin,
    ];

    fn span(start: usize) -> Span {
        Span {
            start,
            end: start + 1,
        }
    }

    #[test]
    fn repeated_kinds_aggregate_and_keep_their_first_span() {
        let mut omitted = Omissions::default();
        assert!(omitted.is_empty());
        omitted.record(
            OmissionInput::Technology,
            RoutingLayer,
            "RESISTANCE",
            span(10),
        );
        omitted.record(OmissionInput::Technology, CutLayer, "RESISTANCE", span(20));
        omitted.record(
            OmissionInput::Technology,
            RoutingLayer,
            "RESISTANCE",
            span(30),
        );
        assert!(!omitted.is_empty());
        let kinds: Vec<_> = omitted
            .kinds()
            .iter()
            .map(|kind| (kind.context, kind.keyword, kind.count, kind.first.start))
            .collect();
        assert_eq!(
            kinds,
            [
                (RoutingLayer, "RESISTANCE", 2, 10),
                (CutLayer, "RESISTANCE", 1, 20)
            ]
        );
        assert_eq!(omitted.statements(), 3);
        assert_eq!(omitted.unlisted(), 0);
    }

    #[test]
    fn detail_stops_at_the_bound_and_the_overflow_is_still_counted() {
        // More kinds than the reader can produce: every keyword in every block.
        let mut keywords: Vec<_> = STATEMENTS.iter().map(|row| row.keyword).collect();
        keywords.sort_unstable();
        keywords.dedup();
        let kinds: Vec<_> = CONTEXTS
            .iter()
            .flat_map(|&context| keywords.iter().map(move |&keyword| (context, keyword)))
            .collect();
        let extra = kinds.len() - Omissions::MAX_KINDS;
        assert!(extra > 1);
        let mut omitted = Omissions::default();
        for (start, &(context, keyword)) in kinds.iter().enumerate() {
            omitted.record(OmissionInput::Technology, context, keyword, span(start));
            assert_eq!(omitted.statements(), start + 1);
        }
        assert_eq!(omitted.kinds().len(), Omissions::MAX_KINDS);
        assert_eq!(omitted.unlisted(), extra);
        for (kind, &(context, keyword)) in omitted.kinds().iter().zip(&kinds) {
            assert_eq!(
                (kind.context, kind.keyword, kind.count),
                (context, keyword, 1)
            );
        }
        // A listed kind still aggregates. A kind past the bound stays unlisted.
        let (context, keyword) = kinds[0];
        omitted.record(OmissionInput::Technology, context, keyword, span(0));
        assert_eq!(omitted.kinds()[0].count, 2);
        assert_eq!(omitted.unlisted(), extra);
        let (context, keyword) = kinds[kinds.len() - 1];
        omitted.record(OmissionInput::Technology, context, keyword, span(0));
        assert_eq!(omitted.kinds().len(), Omissions::MAX_KINDS);
        assert_eq!(omitted.unlisted(), extra + 1);
        assert_eq!(omitted.statements(), kinds.len() + 2);
        assert!(!omitted.is_empty());
    }

    #[test]
    fn a_kind_in_two_inputs_is_listed_once_per_input() {
        let mut omitted = Omissions::default();
        omitted.record(OmissionInput::Technology, Library, "DIVIDERCHAR", span(4));
        omitted.record(OmissionInput::Cells, Library, "DIVIDERCHAR", span(90));
        omitted.record(OmissionInput::Cells, MacroPin, "SHAPE", span(30));
        omitted.record(OmissionInput::Technology, Library, "DIVIDERCHAR", span(7));
        let kinds: Vec<_> = omitted
            .kinds()
            .iter()
            .map(|kind| (kind.input, kind.keyword, kind.count, kind.first.start))
            .collect();
        assert_eq!(
            kinds,
            [
                (OmissionInput::Technology, "DIVIDERCHAR", 2, 4),
                (OmissionInput::Cells, "DIVIDERCHAR", 1, 90),
                (OmissionInput::Cells, "SHAPE", 1, 30),
            ]
        );
        assert_eq!(omitted.statements(), 4);
    }

    #[test]
    fn absorbing_another_record_adds_counts_and_appends_new_kinds() {
        let mut technology = Omissions::default();
        technology.record(OmissionInput::Technology, Library, "BUSBITCHARS", span(3));
        technology.record(
            OmissionInput::Technology,
            RoutingLayer,
            "THICKNESS",
            span(8),
        );
        let before = technology.clone();

        let mut cells = Omissions::default();
        cells.record(OmissionInput::Cells, Library, "BUSBITCHARS", span(40));
        cells.record(OmissionInput::Cells, MacroPin, "NETEXPR", span(60));
        technology.absorb(cells.clone());
        assert_eq!(
            technology.statements(),
            before.statements() + cells.statements()
        );
        let kinds: Vec<_> = technology
            .kinds()
            .iter()
            .map(|kind| (kind.input, kind.keyword, kind.count, kind.first.start))
            .collect();
        assert_eq!(
            kinds,
            [
                (OmissionInput::Technology, "BUSBITCHARS", 1, 3),
                (OmissionInput::Technology, "THICKNESS", 1, 8),
                (OmissionInput::Cells, "BUSBITCHARS", 1, 40),
                (OmissionInput::Cells, "NETEXPR", 1, 60),
            ]
        );

        // A later cell file that repeats a kind adds to its count alone.
        let mut again = Omissions::default();
        again.record(OmissionInput::Cells, MacroPin, "NETEXPR", span(100));
        technology.absorb(again);
        let kinds: Vec<_> = technology
            .kinds()
            .iter()
            .map(|kind| (kind.input, kind.keyword, kind.count, kind.first.start))
            .collect();
        assert_eq!(kinds[3], (OmissionInput::Cells, "NETEXPR", 2, 60));
        assert_eq!(technology.statements(), 5);
        assert_eq!(technology.unlisted(), 0);
    }

    #[test]
    fn the_statements_the_reader_recognises_fit_within_the_bound() {
        let kinds: usize = STATEMENTS.iter().map(|row| row.contexts.len()).sum();
        assert_eq!(kinds, 76);
        assert!(kinds <= Omissions::MAX_KINDS);
        for (index, row) in STATEMENTS.iter().enumerate() {
            assert_eq!(row.keyword, row.keyword.to_ascii_uppercase());
            for &context in row.contexts {
                let twin = STATEMENTS[index + 1..]
                    .iter()
                    .any(|other| other.keyword == row.keyword && other.contexts.contains(&context));
                assert!(!twin, "{} is listed twice for {context:?}", row.keyword);
            }
        }
    }

    #[test]
    fn an_integer_is_decimal_digits_after_an_optional_sign() {
        // The last is past the 64-bit range: the value is not kept.
        for text in ["0", "2", "+2", "-2", "007", "99999999999999999999"] {
            assert!(is_integer(text), "{text:?}");
            assert!(is_number(text), "{text:?}");
        }
        for text in [
            "", "+", "-", "+-2", "1.5", "2.0", "2.", ".5", "2e0", "0x2", "two",
        ] {
            assert!(!is_integer(text), "{text:?}");
        }
    }

    #[test]
    fn an_oxide_model_is_numbered_from_one_to_the_last_of_its_block() {
        for (last, inside, outside) in [
            (
                PIN_OXIDES,
                ["OXIDE1", "oxide2", "Oxide3", "OXIDE4"],
                "OXIDE5",
            ),
            (
                LAYER_OXIDES,
                ["OXIDE1", "OXIDE4", "OXIDE5", "OXIDE32"],
                "OXIDE33",
            ),
        ] {
            for text in inside {
                assert!(is_oxide(text, last), "{text:?} of {last}");
            }
            for text in [
                outside, "OXIDE0", "OXIDE01", "OXIDE+1", "OXIDE", "OXIDE1.0", "OXIDE256",
                "NITRIDE1", "",
            ] {
                assert!(!is_oxide(text, last), "{text:?} of {last}");
            }
        }
        assert!(!is_oxide("OXIDE32", PIN_OXIDES));
    }

    #[test]
    fn a_net_expression_is_a_property_name_and_a_net_name_between_the_quotes() {
        for text in [
            "\"rail VDD\"",
            "\"Rail2 VDD1\"",
            "\"  rail\tVDD \"",
            "\"rail\nVDD\"",
            "\"rail core/VDD[3]\"",
            "\"r 2\"",
        ] {
            assert!(is_net_expression(text), "{text:?}");
        }
        for text in [
            // Not two names.
            "\"\"",
            "\" \"",
            "\"VDD\"",
            "\"rail \"",
            "\"rail VDD VSS\"",
            "\"rail VDD PINITNAME\"",
            // A property name that is not a simple identifier.
            "\"2rail VDD\"",
            "\"rail$ VDD\"",
            "\"rail! VDD\"",
            "\"rail_1 VDD\"",
            "\"r\u{e9}seau VDD\"",
            // A net name that is not a name.
            "\"rail VD\u{7f}\"",
        ] {
            assert!(!is_net_expression(text), "{text:?}");
        }
    }

    /// `comes_next` judges a sequence by its first part alone.
    #[test]
    fn no_sequence_opens_with_an_optional_part() {
        fn check(parts: &[Part], keyword: &str) {
            for part in parts {
                match part {
                    Sequence(inner) | Maybe(inner) | Repeat(inner) => {
                        assert!(!matches!(inner[0], Maybe(_)), "{keyword}");
                        check(inner, keyword);
                    }
                    Either(alternatives) => {
                        for inner in *alternatives {
                            assert!(!matches!(inner[0], Maybe(_)), "{keyword}");
                            check(inner, keyword);
                        }
                    }
                    Word(_) | OneOf(_) | Number | Integer | Name | Quoted | Delimiters(_)
                    | Oxide(_) | NetExpression => {}
                }
            }
        }
        for row in STATEMENTS {
            check(row.body, row.keyword);
        }
    }
}
