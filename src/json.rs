//! One small JSON reader, shared by the timing manifests and the Reddit
//! import. The app needs to read exactly two shapes of JSON, so this is a
//! hand-written recursive-descent parser instead of a dependency: it validates,
//! it never panics, and every error carries a byte offset.

use std::collections::BTreeMap;

/// The JSON value subset both readers use.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    pub(crate) fn parse(text: &str) -> Result<Json, String> {
        let mut parser = Parser {
            bytes: text.as_bytes(),
            at: 0,
        };
        let value = parser.value()?;
        parser.skip_space();
        if parser.at != parser.bytes.len() {
            return Err(format!("trailing data at byte {}", parser.at));
        }
        Ok(value)
    }

    pub(crate) fn as_object(&self) -> Result<&BTreeMap<String, Json>, String> {
        match self {
            Json::Object(map) => Ok(map),
            _ => Err("expected an object".to_string()),
        }
    }

    pub(crate) fn as_array(&self) -> Result<&[Json], String> {
        match self {
            Json::Array(items) => Ok(items),
            _ => Err("expected an array".to_string()),
        }
    }

    pub(crate) fn as_str(&self) -> Result<&str, String> {
        match self {
            Json::String(s) => Ok(s),
            _ => Err("expected a string".to_string()),
        }
    }

    pub(crate) fn as_f64(&self) -> Result<f64, String> {
        match self {
            Json::Number(n) => Ok(*n),
            _ => Err("expected a number".to_string()),
        }
    }

    pub(crate) fn as_u64(&self) -> Result<u64, String> {
        self.as_f64().map(|n| n.max(0.0) as u64)
    }

    pub(crate) fn as_bool(&self) -> Result<bool, String> {
        match self {
            Json::Bool(b) => Ok(*b),
            _ => Err("expected a boolean".to_string()),
        }
    }
}

/// Looks a field up in an object, naming it in the error when it is missing.
pub(crate) fn field<'a>(
    object: &'a BTreeMap<String, Json>,
    name: &str,
) -> Result<&'a Json, String> {
    object
        .get(name)
        .ok_or_else(|| format!("missing field `{name}`"))
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn skip_space(&mut self) {
        while self.at < self.bytes.len() && self.bytes[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        self.skip_space();
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!("expected `{}` at byte {}", byte as char, self.at))
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip_space();
        match self.peek() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Json::String),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(_) => self.number(),
            None => Err("unexpected end of input".to_string()),
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json, String> {
        if self.bytes[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            Ok(value)
        } else {
            Err(format!("expected `{word}` at byte {}", self.at))
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.expect(b'{')?;
        let mut map = BTreeMap::new();
        self.skip_space();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Json::Object(map));
        }
        loop {
            self.skip_space();
            let key = self.string()?;
            self.expect(b':')?;
            let value = self.value()?;
            map.insert(key, value);
            self.skip_space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Json::Object(map));
                }
                _ => return Err(format!("expected `,` or `}}` at byte {}", self.at)),
            }
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Json::Array(items));
                }
                _ => return Err(format!("expected `,` or `]` at byte {}", self.at)),
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let Some(byte) = self.peek() else {
                return Err("unterminated string".to_string());
            };
            self.at += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let Some(escape) = self.peek() else {
                        return Err("unterminated escape".to_string());
                    };
                    self.at += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'u' => {
                            let hex = self
                                .bytes
                                .get(self.at..self.at + 4)
                                .ok_or_else(|| "short unicode escape".to_string())?;
                            let hex = std::str::from_utf8(hex)
                                .map_err(|_| "bad unicode escape".to_string())?;
                            let code = u32::from_str_radix(hex, 16)
                                .map_err(|_| "bad unicode escape".to_string())?;
                            self.at += 4;
                            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        other => return Err(format!("unknown escape `{}`", other as char)),
                    }
                }
                _ => {
                    // The input came from a server's encoded string, so the
                    // remaining bytes of the character are already whole here.
                    let start = self.at - 1;
                    let extra = utf8_extra(byte);
                    self.at += extra;
                    if self.at > self.bytes.len() {
                        return Err("truncated UTF-8 sequence".to_string());
                    }
                    let text = std::str::from_utf8(&self.bytes[start..self.at])
                        .map_err(|_| "invalid UTF-8 in string".to_string())?;
                    out.push_str(text);
                }
            }
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.at;
        while let Some(byte) = self.peek() {
            if byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.at += 1;
            } else {
                break;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.at])
            .map_err(|_| "bad number".to_string())?;
        text.parse::<f64>()
            .map(Json::Number)
            .map_err(|_| format!("bad number `{text}`"))
    }
}

fn utf8_extra(first: u8) -> usize {
    match first {
        0x00..=0x7F => 0,
        0xC0..=0xDF => 1,
        0xE0..=0xEF => 2,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_nested_document() {
        let value = Json::parse(r#"{"a":[1,true,null,"x\n\u00e9"],"b":{"c":-2.5}}"#)
            .expect("the document parses");
        let object = value.as_object().expect("an object");
        let array = field(object, "a").expect("a").as_array().expect("array");
        assert_eq!(array[0].as_u64().expect("number"), 1);
        assert!(array[1].as_bool().expect("bool"));
        assert_eq!(array[2], Json::Null);
        assert_eq!(array[3].as_str().expect("string"), "x\né");
        let inner = field(object, "b").expect("b").as_object().expect("object");
        assert_eq!(field(inner, "c").expect("c").as_f64().expect("n"), -2.5);
    }

    #[test]
    fn bad_documents_are_errors_not_panics() {
        for text in ["", "{", "{\"a\":}", "[1,]", "tru", "\"unterminated"] {
            assert!(Json::parse(text).is_err(), "`{text}` was accepted");
        }
    }

    #[test]
    fn a_missing_field_names_the_field() {
        let value = Json::parse("{}").expect("an object");
        let object = value.as_object().expect("object");
        let error = field(object, "title").expect_err("missing");
        assert!(error.contains("title"), "{error}");
    }
}
