// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A token reader that behaves as Go's `json.Decoder.Token` does, including where it says an error
//! is. Settings files report mistakes at a line and column, and those positions came from Go's
//! reader, so this one keeps its states and its offsets.

/// One token.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    /// `{`, `}`, `[` or `]`.
    Delim(u8),
    /// A string, with escapes read.
    Str(String),
    /// A number, as written.
    Num(String),
    /// `true` or `false`.
    Bool(bool),
    /// `null`.
    Null,
}

/// Why a token couldn't be read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DecErr {
    /// The input ended (Go's `io.EOF`, or `io.ErrUnexpectedEOF` inside a value).
    Eof,
    /// A mistake; `offset` counts the bytes read, the bad one included, as Go's `SyntaxError` does.
    Syntax { offset: usize, msg: String },
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    TopValue,
    ArrayStart,
    ArrayValue,
    ArrayComma,
    ObjectStart,
    ObjectKey,
    ObjectColon,
    ObjectValue,
    ObjectComma,
}

pub(crate) struct Decoder<'a> {
    src: &'a [u8],
    pos: usize,
    state: State,
    stack: Vec<State>,
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

/// Go's `quoteChar`.
fn quote_char(c: u8) -> String {
    match c {
        b'\'' => "'\\''".into(),
        b'"' => "'\"'".into(),
        _ => {
            let ch = c as char;
            let inner = match ch {
                '\x07' => "\\a".to_string(),
                '\x08' => "\\b".to_string(),
                '\x0c' => "\\f".to_string(),
                '\n' => "\\n".to_string(),
                '\r' => "\\r".to_string(),
                '\t' => "\\t".to_string(),
                '\x0b' => "\\v".to_string(),
                '\\' => "\\\\".to_string(),
                c if (c as u32) < 0x20 || c as u32 == 0x7f => format!("\\x{:02x}", c as u32),
                c if (0x80..0xa0).contains(&(c as u32)) => format!("\\u{:04x}", c as u32),
                c => c.to_string(),
            };
            format!("'{inner}'")
        }
    }
}

impl<'a> Decoder<'a> {
    pub(crate) fn new(src: &'a [u8]) -> Self {
        Decoder { src, pos: 0, state: State::TopValue, stack: Vec::new() }
    }

    /// Bytes consumed so far.
    pub(crate) fn input_offset(&self) -> usize {
        self.pos
    }

    fn peek(&mut self) -> Result<u8, DecErr> {
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            if !is_space(c) {
                return Ok(c);
            }
            self.pos += 1;
        }
        Err(DecErr::Eof)
    }

    /// Whether another element follows in the current array or object.
    pub(crate) fn more(&mut self) -> bool {
        matches!(self.peek(), Ok(c) if c != b']' && c != b'}')
    }

    fn value_allowed(&self) -> bool {
        matches!(self.state, State::TopValue | State::ArrayStart | State::ArrayValue | State::ObjectValue)
    }

    fn value_end(&mut self) {
        match self.state {
            State::ArrayStart | State::ArrayValue => self.state = State::ArrayComma,
            State::ObjectValue => self.state = State::ObjectComma,
            _ => {}
        }
    }

    fn token_error(&self, c: u8) -> DecErr {
        let context = match self.state {
            State::TopValue | State::ArrayStart | State::ArrayValue | State::ObjectValue => "looking for beginning of value",
            State::ArrayComma => "after array element",
            State::ObjectKey => "looking for beginning of object key string",
            State::ObjectColon => "after object key",
            State::ObjectComma => "after object key:value pair",
            State::ObjectStart => "looking for beginning of object key string",
        };
        DecErr::Syntax { offset: self.pos, msg: format!("invalid character {} {}", quote_char(c), context) }
    }

    fn bad(&self, at: usize, context: &str) -> DecErr {
        DecErr::Syntax { offset: at + 1, msg: format!("invalid character {} {}", quote_char(self.src[at]), context) }
    }

    /// Reads the next token.
    pub(crate) fn token(&mut self) -> Result<Tok, DecErr> {
        loop {
            let c = self.peek()?;
            match c {
                b'[' | b'{' => {
                    if !self.value_allowed() {
                        return Err(self.token_error(c));
                    }
                    self.pos += 1;
                    self.stack.push(self.state);
                    self.state = if c == b'[' { State::ArrayStart } else { State::ObjectStart };
                    return Ok(Tok::Delim(c));
                }
                b']' => {
                    if self.state != State::ArrayStart && self.state != State::ArrayComma {
                        return Err(self.token_error(c));
                    }
                    self.pos += 1;
                    self.state = self.stack.pop().unwrap_or(State::TopValue);
                    self.value_end();
                    return Ok(Tok::Delim(c));
                }
                b'}' => {
                    if self.state != State::ObjectStart && self.state != State::ObjectComma {
                        return Err(self.token_error(c));
                    }
                    self.pos += 1;
                    self.state = self.stack.pop().unwrap_or(State::TopValue);
                    self.value_end();
                    return Ok(Tok::Delim(c));
                }
                b':' => {
                    if self.state != State::ObjectColon {
                        return Err(self.token_error(c));
                    }
                    self.pos += 1;
                    self.state = State::ObjectValue;
                }
                b',' => match self.state {
                    State::ArrayComma => {
                        self.pos += 1;
                        self.state = State::ArrayValue;
                    }
                    State::ObjectComma => {
                        self.pos += 1;
                        self.state = State::ObjectKey;
                    }
                    _ => return Err(self.token_error(c)),
                },
                b'"' if self.state == State::ObjectStart || self.state == State::ObjectKey => {
                    let s = self.scan_string()?;
                    self.state = State::ObjectColon;
                    return Ok(Tok::Str(s));
                }
                _ => {
                    if !self.value_allowed() {
                        return Err(self.token_error(c));
                    }
                    let t = self.scan_value(c)?;
                    self.value_end();
                    return Ok(t);
                }
            }
        }
    }

    fn scan_value(&mut self, c: u8) -> Result<Tok, DecErr> {
        match c {
            b'"' => Ok(Tok::Str(self.scan_string()?)),
            b'-' | b'0'..=b'9' => self.scan_number(),
            b't' => self.scan_literal(b"true", Tok::Bool(true)),
            b'f' => self.scan_literal(b"false", Tok::Bool(false)),
            b'n' => self.scan_literal(b"null", Tok::Null),
            _ => Err(self.bad(self.pos, "looking for beginning of value")),
        }
    }

    fn scan_literal(&mut self, word: &[u8], tok: Tok) -> Result<Tok, DecErr> {
        let name = std::str::from_utf8(word).unwrap_or_default();
        for (i, want) in word.iter().enumerate().skip(1) {
            let at = self.pos + i;
            let Some(&got) = self.src.get(at) else { return Err(DecErr::Eof) };
            if got != *want {
                return Err(self.bad(at, &format!("in literal {} (expecting {})", name, quote_char(*want))));
            }
        }
        self.pos += word.len();
        Ok(tok)
    }

    fn scan_number(&mut self) -> Result<Tok, DecErr> {
        let start = self.pos;
        let mut i = start;
        let at = |i: usize| self.src.get(i).copied();
        if at(i) == Some(b'-') {
            i += 1;
            match at(i) {
                None => return Err(DecErr::Eof),
                Some(b'0'..=b'9') => {}
                Some(_) => return Err(self.bad(i, "in numeric literal")),
            }
        }
        if at(i) == Some(b'0') {
            i += 1;
        } else {
            while matches!(at(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        if at(i) == Some(b'.') {
            i += 1;
            match at(i) {
                None => return Err(DecErr::Eof),
                Some(b'0'..=b'9') => {}
                Some(_) => return Err(self.bad(i, "after decimal point in numeric literal")),
            }
            while matches!(at(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        if matches!(at(i), Some(b'e' | b'E')) {
            i += 1;
            if matches!(at(i), Some(b'+' | b'-')) {
                i += 1;
            }
            match at(i) {
                None => return Err(DecErr::Eof),
                Some(b'0'..=b'9') => {}
                Some(_) => return Err(self.bad(i, "in exponent of numeric literal")),
            }
            while matches!(at(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        self.pos = i;
        Ok(Tok::Num(String::from_utf8_lossy(&self.src[start..i]).into_owned()))
    }

    fn scan_string(&mut self) -> Result<String, DecErr> {
        let mut i = self.pos + 1;
        let mut out: Vec<u8> = Vec::new();
        let mut high: Option<u32> = None;
        loop {
            let Some(&c) = self.src.get(i) else { return Err(DecErr::Eof) };
            match c {
                b'"' => {
                    if high.is_some() {
                        out.extend_from_slice("\u{fffd}".as_bytes());
                    }
                    self.pos = i + 1;
                    return Ok(String::from_utf8_lossy(&out).into_owned());
                }
                b'\\' => {
                    let Some(&e) = self.src.get(i + 1) else { return Err(DecErr::Eof) };
                    let plain = match e {
                        b'b' => Some(8u8),
                        b'f' => Some(12),
                        b'n' => Some(b'\n'),
                        b'r' => Some(b'\r'),
                        b't' => Some(b'\t'),
                        b'\\' => Some(b'\\'),
                        b'/' => Some(b'/'),
                        b'"' => Some(b'"'),
                        _ => None,
                    };
                    if let Some(b) = plain {
                        if high.take().is_some() {
                            out.extend_from_slice("\u{fffd}".as_bytes());
                        }
                        out.push(b);
                        i += 2;
                    } else if e == b'u' {
                        let mut v = 0u32;
                        for k in 0..4 {
                            let Some(&h) = self.src.get(i + 2 + k) else { return Err(DecErr::Eof) };
                            let d = match h {
                                b'0'..=b'9' => h - b'0',
                                b'a'..=b'f' => h - b'a' + 10,
                                b'A'..=b'F' => h - b'A' + 10,
                                _ => return Err(self.bad(i + 2 + k, "in \\u hexadecimal character escape")),
                            };
                            v = v * 16 + d as u32;
                        }
                        i += 6;
                        match (high.take(), v) {
                            (Some(h), 0xDC00..=0xDFFF) => {
                                let cp = 0x10000 + ((h - 0xD800) << 10) + (v - 0xDC00);
                                out.extend_from_slice(char::from_u32(cp).unwrap_or('\u{fffd}').to_string().as_bytes());
                            }
                            (prev, v) => {
                                if prev.is_some() {
                                    out.extend_from_slice("\u{fffd}".as_bytes());
                                }
                                if (0xD800..0xDC00).contains(&v) {
                                    high = Some(v);
                                } else {
                                    out.extend_from_slice(char::from_u32(v).unwrap_or('\u{fffd}').to_string().as_bytes());
                                }
                            }
                        }
                    } else {
                        return Err(self.bad(i + 1, "in string escape code"));
                    }
                }
                c if c < 0x20 => return Err(self.bad(i, "in string literal")),
                c => {
                    if high.take().is_some() {
                        out.extend_from_slice("\u{fffd}".as_bytes());
                    }
                    out.push(c);
                    i += 1;
                }
            }
        }
    }
}
