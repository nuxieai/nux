//! A strict reader of one JSON value, written from the grammar of RFC
//! 8259: objects (keys unique, in order), arrays, strings with every
//! escape, numbers, `true`, `false` and `null`, with white space between,
//! and nothing after. Shared by the test files: each uses its own part.
#![allow(dead_code)]

use std::ops::Index;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

const NULL: Value = Value::Null;

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        if let Value::String(text) = self { Some(text) } else { None }
    }
    pub fn as_number(&self) -> Option<f64> {
        if let Value::Number(number) = self { Some(*number) } else { None }
    }
    pub fn as_u64(&self) -> Option<u64> {
        self.as_number().filter(|n| n.fract() == 0.0 && *n >= 0.0).map(|n| n as u64)
    }
    pub fn as_array(&self) -> Option<&Vec<Value>> {
        if let Value::Array(items) = self { Some(items) } else { None }
    }
    pub fn as_object(&self) -> Option<&Vec<(String, Value)>> {
        if let Value::Object(fields) = self { Some(fields) } else { None }
    }
    pub fn is_null(&self) -> bool {
        *self == Value::Null
    }
}

/// A field of an object, or `null` when there is none.
impl Index<&str> for Value {
    type Output = Value;
    fn index(&self, key: &str) -> &Value {
        self.as_object().and_then(|fields| fields.iter().find(|(name, _)| name == key)).map_or(&NULL, |(_, value)| value)
    }
}

/// An item of an array, or `null` when there is none.
impl Index<usize> for Value {
    type Output = Value;
    fn index(&self, at: usize) -> &Value {
        self.as_array().and_then(|items| items.get(at)).unwrap_or(&NULL)
    }
}

pub fn parse(text: &str) -> Option<Value> {
    let mut reader = Reader { chars: text.chars().collect(), at: 0 };
    let value = reader.value()?;
    reader.space();
    (reader.at == reader.chars.len()).then_some(value)
}

struct Reader {
    chars: Vec<char>,
    at: usize,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }
    fn space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.at += 1;
        }
    }
    fn eat(&mut self, c: char) -> bool {
        self.space();
        let found = self.peek() == Some(c);
        if found {
            self.at += 1;
        }
        found
    }
    fn word(&mut self, word: &str, value: Value) -> Option<Value> {
        word.chars().all(|c| self.next() == Some(c)).then_some(value)
    }
    fn value(&mut self) -> Option<Value> {
        self.space();
        match self.peek()? {
            '{' => self.object(),
            '[' => self.array(),
            '"' => self.string().map(Value::String),
            't' => self.word("true", Value::Bool(true)),
            'f' => self.word("false", Value::Bool(false)),
            'n' => self.word("null", Value::Null),
            _ => self.number(),
        }
    }
    fn object(&mut self) -> Option<Value> {
        self.next();
        let mut fields: Vec<(String, Value)> = Vec::new();
        if self.eat('}') {
            return Some(Value::Object(fields));
        }
        loop {
            self.space();
            let key = self.string()?;
            if fields.iter().any(|(name, _)| *name == key) || !self.eat(':') {
                return None;
            }
            fields.push((key, self.value()?));
            if self.eat('}') {
                return Some(Value::Object(fields));
            }
            if !self.eat(',') {
                return None;
            }
        }
    }
    fn array(&mut self) -> Option<Value> {
        self.next();
        let mut items = Vec::new();
        if self.eat(']') {
            return Some(Value::Array(items));
        }
        loop {
            items.push(self.value()?);
            if self.eat(']') {
                return Some(Value::Array(items));
            }
            if !self.eat(',') {
                return None;
            }
        }
    }
    fn hex(&mut self) -> Option<u32> {
        (0..4).try_fold(0, |sum, _| Some(sum * 16 + self.next()?.to_digit(16)?))
    }
    fn string(&mut self) -> Option<String> {
        if self.next()? != '"' {
            return None;
        }
        let mut text = String::new();
        loop {
            match self.next()? {
                '"' => return Some(text),
                '\\' => text.push(match self.next()? {
                    '"' => '"',
                    '\\' => '\\',
                    '/' => '/',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => {
                        let high = self.hex()?;
                        let code = if (0xd800..0xdc00).contains(&high) {
                            if self.next()? != '\\' || self.next()? != 'u' {
                                return None;
                            }
                            let low = self.hex()?;
                            if !(0xdc00..0xe000).contains(&low) {
                                return None;
                            }
                            0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)
                        } else {
                            high
                        };
                        char::from_u32(code)?
                    }
                    _ => return None,
                }),
                c if (c as u32) < 0x20 => return None,
                c => text.push(c),
            }
        }
    }
    fn number(&mut self) -> Option<Value> {
        let start = self.at;
        let digits = |reader: &mut Reader| {
            let from = reader.at;
            while reader.peek().is_some_and(|c| c.is_ascii_digit()) {
                reader.at += 1;
            }
            reader.at > from
        };
        if self.peek() == Some('-') {
            self.at += 1;
        }
        if self.peek() == Some('0') {
            self.at += 1;
        } else if !digits(self) {
            return None;
        }
        if self.peek() == Some('.') {
            self.at += 1;
            if !digits(self) {
                return None;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.at += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.at += 1;
            }
            if !digits(self) {
                return None;
            }
        }
        let text: String = self.chars[start..self.at].iter().collect();
        text.parse().ok().map(Value::Number)
    }
}
