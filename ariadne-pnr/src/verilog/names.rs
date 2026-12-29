//! Verilog identifiers (IEEE 1364-2005, “Identifiers” and “Keywords”) and
//! the bus bits DEF spells in names.
use std::borrow::Cow;

/// The reserved words of IEEE 1364-2005, Annex B, in byte order.
const KEYWORDS: &[&str] = &[
    "always",
    "and",
    "assign",
    "automatic",
    "begin",
    "buf",
    "bufif0",
    "bufif1",
    "case",
    "casex",
    "casez",
    "cell",
    "cmos",
    "config",
    "deassign",
    "default",
    "defparam",
    "design",
    "disable",
    "edge",
    "else",
    "end",
    "endcase",
    "endconfig",
    "endfunction",
    "endgenerate",
    "endmodule",
    "endprimitive",
    "endspecify",
    "endtable",
    "endtask",
    "event",
    "for",
    "force",
    "forever",
    "fork",
    "function",
    "generate",
    "genvar",
    "highz0",
    "highz1",
    "if",
    "ifnone",
    "incdir",
    "include",
    "initial",
    "inout",
    "input",
    "instance",
    "integer",
    "join",
    "large",
    "liblist",
    "library",
    "localparam",
    "macromodule",
    "medium",
    "module",
    "nand",
    "negedge",
    "nmos",
    "nor",
    "noshowcancelled",
    "not",
    "notif0",
    "notif1",
    "or",
    "output",
    "parameter",
    "pmos",
    "posedge",
    "primitive",
    "pull0",
    "pull1",
    "pulldown",
    "pullup",
    "pulsestyle_ondetect",
    "pulsestyle_onevent",
    "rcmos",
    "real",
    "realtime",
    "reg",
    "release",
    "repeat",
    "rnmos",
    "rpmos",
    "rtran",
    "rtranif0",
    "rtranif1",
    "scalared",
    "showcancelled",
    "signed",
    "small",
    "specify",
    "specparam",
    "strong0",
    "strong1",
    "supply0",
    "supply1",
    "table",
    "task",
    "time",
    "tran",
    "tranif0",
    "tranif1",
    "tri",
    "tri0",
    "tri1",
    "triand",
    "trior",
    "trireg",
    "unsigned",
    "use",
    "uwire",
    "vectored",
    "wait",
    "wand",
    "weak0",
    "weak1",
    "while",
    "wire",
    "wor",
    "xnor",
    "xor",
];

/// Whether an identifier, simple or escaped, can spell `name`: an escaped
/// identifier holds printable ASCII characters and no white space.
pub(super) fn writable(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_graphic())
}

/// A writable name as it stands in the source: bare when it is a simple
/// identifier, else escaped, with the space that ends an escaped identifier.
/// Every character of the name is kept, backslashes included.
pub(super) fn identifier(name: &str) -> Cow<'_, str> {
    let mut bytes = name.bytes();
    let simple = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
        && KEYWORDS.binary_search(&name).is_err();
    if simple {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(format!("\\{name} "))
    }
}

/// `name` as bit `index` of the bus `stem`, by the bus bit characters
/// `(open, close)`: `stem<index>` with a canonical decimal index. A name whose
/// opening character is escaped by a backslash is not a bus bit.
pub(super) fn bus_bit(name: &str, (open, close): (char, char)) -> Option<(&str, u32)> {
    let (stem, index) = name.strip_suffix(close)?.rsplit_once(open)?;
    let canonical = !index.is_empty()
        && index.bytes().all(|b| b.is_ascii_digit())
        && (index == "0" || !index.starts_with('0'));
    if stem.is_empty() || stem.ends_with('\\') || !canonical {
        return None;
    }
    Some((stem, index.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keywords_are_sorted() {
        assert!(KEYWORDS.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn a_name_is_escaped_only_when_it_must_be() {
        assert_eq!(identifier("u0_a$1"), "u0_a$1");
        for name in ["wire", "0u", "$abc", "a/b", "a.b", "d[0]", "a\\[0\\]"] {
            assert_eq!(identifier(name), format!("\\{name} "));
        }
    }

    #[test]
    fn a_bus_bit_has_a_canonical_index() {
        assert_eq!(bus_bit("d[10]", ('[', ']')), Some(("d", 10)));
        assert_eq!(bus_bit("a[0][1]", ('[', ']')), Some(("a[0]", 1)));
        assert_eq!(bus_bit("d<2>", ('<', '>')), Some(("d", 2)));
        for name in ["d", "d[x]", "d[01]", "d[-1]", "[0]", "q\\[0]", "q\\[0\\]"] {
            assert_eq!(bus_bit(name, ('[', ']')), None, "{name}");
        }
    }
}
