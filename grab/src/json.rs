//! Minimal JSON support for crawl events and Chromium cookie snapshots.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(values) => Some(values),
            _ => None,
        }
    }
}

pub fn parse(input: &str) -> Result<Value, String> {
    let mut parser = Parser {
        bytes: input.as_bytes(),
        position: 0,
    };
    let value = parser.value()?;
    parser.whitespace();
    if parser.position != parser.bytes.len() {
        return Err("trailing characters after JSON value".into());
    }
    Ok(value)
}

pub fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

struct Parser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn whitespace(&mut self) {
        while self
            .bytes
            .get(self.position)
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
        {
            self.position += 1;
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        self.whitespace();
        match self.bytes.get(self.position).copied() {
            Some(b'n') => self.keyword("null", Value::Null),
            Some(b't') => self.keyword("true", Value::Bool(true)),
            Some(b'f') => self.keyword("false", Value::Bool(false)),
            Some(b'"') => self.string().map(Value::String),
            Some(b'[') => self.array(),
            Some(b'{') => self.object(),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err("invalid JSON value".into()),
        }
    }

    fn keyword(&mut self, word: &str, value: Value) -> Result<Value, String> {
        let end = self.position + word.len();
        if self.bytes.get(self.position..end) == Some(word.as_bytes()) {
            self.position = end;
            Ok(value)
        } else {
            Err("invalid JSON keyword".into())
        }
    }

    fn string(&mut self) -> Result<String, String> {
        if self.bytes.get(self.position) != Some(&b'"') {
            return Err("expected JSON string".into());
        }
        self.position += 1;
        let mut out = String::new();
        loop {
            let byte = *self
                .bytes
                .get(self.position)
                .ok_or_else(|| "unterminated JSON string".to_string())?;
            self.position += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let escape = *self
                        .bytes
                        .get(self.position)
                        .ok_or_else(|| "unterminated JSON escape".to_string())?;
                    self.position += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.position..self.position + 4)
                                .ok_or_else(|| "short JSON unicode escape".to_string())?;
                            let text = std::str::from_utf8(hex)
                                .map_err(|_| "invalid JSON unicode escape".to_string())?;
                            let code = u32::from_str_radix(text, 16)
                                .map_err(|_| "invalid JSON unicode escape".to_string())?;
                            self.position += 4;
                            let ch = if (0xD800..=0xDBFF).contains(&code) {
                                let low_escape = self
                                    .bytes
                                    .get(self.position..self.position + 2)
                                    .ok_or_else(|| "short JSON surrogate pair".to_string())?;
                                if low_escape != b"\\u" {
                                    return Err("invalid JSON surrogate pair".into());
                                }
                                let low_hex = self
                                    .bytes
                                    .get(self.position + 2..self.position + 6)
                                    .ok_or_else(|| "short JSON surrogate pair".to_string())?;
                                let low_text = std::str::from_utf8(low_hex)
                                    .map_err(|_| "invalid JSON surrogate pair".to_string())?;
                                let low = u32::from_str_radix(low_text, 16)
                                    .map_err(|_| "invalid JSON surrogate pair".to_string())?;
                                self.position += 6;
                                char::from_u32(0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00))
                                    .ok_or_else(|| "invalid JSON surrogate pair".to_string())?
                            } else {
                                char::from_u32(code)
                                    .ok_or_else(|| "invalid JSON unicode escape".to_string())?
                            };
                            out.push(ch);
                        }
                        _ => return Err("invalid JSON escape".into()),
                    }
                }
                byte if byte < 0x20 => return Err("control character in JSON string".into()),
                _ => {
                    let start = self.position - 1;
                    let rest = std::str::from_utf8(&self.bytes[start..])
                        .map_err(|_| "invalid UTF-8 in JSON string".to_string())?;
                    let ch = rest.chars().next().ok_or_else(|| "invalid JSON string".to_string())?;
                    out.push(ch);
                    self.position = start + ch.len_utf8();
                }
            }
        }
    }

    fn array(&mut self) -> Result<Value, String> {
        self.position += 1;
        let mut values = Vec::new();
        loop {
            self.whitespace();
            if self.bytes.get(self.position) == Some(&b']') {
                self.position += 1;
                return Ok(Value::Array(values));
            }
            values.push(self.value()?);
            self.whitespace();
            match self.bytes.get(self.position) {
                Some(b',') => self.position += 1,
                Some(b']') => {
                    self.position += 1;
                    return Ok(Value::Array(values));
                }
                _ => return Err("invalid JSON array".into()),
            }
        }
    }

    fn object(&mut self) -> Result<Value, String> {
        self.position += 1;
        let mut map = BTreeMap::new();
        loop {
            self.whitespace();
            if self.bytes.get(self.position) == Some(&b'}') {
                self.position += 1;
                return Ok(Value::Object(map));
            }
            let key = self.string()?;
            self.whitespace();
            if self.bytes.get(self.position) != Some(&b':') {
                return Err("invalid JSON object".into());
            }
            self.position += 1;
            let value = self.value()?;
            map.insert(key, value);
            self.whitespace();
            match self.bytes.get(self.position) {
                Some(b',') => self.position += 1,
                Some(b'}') => {
                    self.position += 1;
                    return Ok(Value::Object(map));
                }
                _ => return Err("invalid JSON object".into()),
            }
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.position;
        while self
            .bytes
            .get(self.position)
            .is_some_and(|byte| matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'))
        {
            self.position += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.position])
            .map_err(|_| "invalid JSON number".to_string())?;
        let value = text
            .parse::<f64>()
            .map_err(|_| "invalid JSON number".to_string())?;
        Ok(Value::Number(value))
    }
}
