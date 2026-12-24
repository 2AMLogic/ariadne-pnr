//! Deterministic, zero-dependency JSON writer for the WebAssembly workbench.
use std::fmt::Write as _;

pub struct JsonWriter<'a> {
    out: &'a mut String,
    commas: Vec<bool>,
}

impl<'a> JsonWriter<'a> {
    pub fn new(out: &'a mut String) -> Self {
        Self {
            out,
            commas: vec![false],
        }
    }

    fn separate(&mut self) {
        if let Some(need) = self.commas.last_mut() {
            if *need {
                self.out.push(',');
            }
            *need = true;
        }
    }

    pub fn begin_object(&mut self) {
        self.separate();
        self.out.push('{');
        self.commas.push(false);
    }

    pub fn end_object(&mut self) {
        self.commas.pop();
        self.out.push('}');
    }

    pub fn begin_array(&mut self) {
        self.separate();
        self.out.push('[');
        self.commas.push(false);
    }

    pub fn end_array(&mut self) {
        self.commas.pop();
        self.out.push(']');
    }

    pub fn key(&mut self, name: &str) {
        self.separate();
        self.write_escaped(name);
        self.out.push(':');
        if let Some(need) = self.commas.last_mut() {
            *need = false;
        }
    }

    pub fn string(&mut self, value: &str) {
        self.separate();
        self.write_escaped(value);
    }

    pub fn optional_string(&mut self, value: Option<&str>) {
        match value {
            Some(text) => self.string(text),
            None => self.null(),
        }
    }

    pub fn null(&mut self) {
        self.separate();
        self.out.push_str("null");
    }

    pub fn boolean(&mut self, value: bool) {
        self.separate();
        self.out.push_str(if value { "true" } else { "false" });
    }

    pub fn int(&mut self, value: i64) {
        self.separate();
        write!(self.out, "{value}").expect("writing to String succeeds");
    }

    pub fn usize(&mut self, value: usize) {
        self.separate();
        write!(self.out, "{value}").expect("writing to String succeeds");
    }

    pub fn float(&mut self, value: f64) {
        self.separate();
        if value.is_finite() {
            // Avoid "-0" in JSON output.
            let clean = if value == 0.0 { 0.0 } else { value };
            write!(self.out, "{clean}").expect("writing to String succeeds");
        } else {
            self.out.push_str("null");
        }
    }

    pub fn raw_json(&mut self, raw: &str) {
        self.separate();
        self.out.push_str(raw);
    }

    fn write_escaped(&mut self, value: &str) {
        self.out.push('"');
        for ch in value.chars() {
            match ch {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                '\u{8}' => self.out.push_str("\\b"),
                '\u{c}' => self.out.push_str("\\f"),
                control if control.is_control() => {
                    let code = u32::from(control);
                    write!(self.out, "\\u{code:04x}").expect("writing to String succeeds");
                }
                other => self.out.push(other),
            }
        }
        self.out.push('"');
    }
}
