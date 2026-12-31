//! Minimal, allocation-light S-expression reader for KiCad files.

#[derive(Debug, Clone, PartialEq)]
pub enum SExpr {
    Atom(String),
    List(Vec<SExpr>),
}

#[derive(Debug, Clone)]
pub struct SExprError {
    pub offset: usize,
    pub message: String,
}

impl std::fmt::Display for SExprError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "at byte {}: {}", self.offset, self.message)
    }
}

impl std::error::Error for SExprError {}

impl SExpr {
    pub fn parse(text: &str) -> Result<SExpr, SExprError> {
        let mut parser = Parser {
            bytes: text.as_bytes(),
            pos: 0,
        };
        parser.skip_ws();
        let value = parser.parse_expr()?;
        parser.skip_ws();
        if parser.pos < parser.bytes.len() {
            return Err(SExprError {
                offset: parser.pos,
                message: "trailing data after expression".into(),
            });
        }
        Ok(value)
    }

    /// Parse a file containing multiple top-level S-expressions (for example
    /// `.kicad_dru` rule files with `(version ...)` and several `(rule ...)`).
    pub fn parse_many(text: &str) -> Result<Vec<SExpr>, SExprError> {
        let mut parser = Parser {
            bytes: text.as_bytes(),
            pos: 0,
        };
        let mut out = Vec::new();
        loop {
            parser.skip_ws();
            if parser.pos >= parser.bytes.len() {
                break;
            }
            out.push(parser.parse_expr()?);
        }
        Ok(out)
    }

    pub fn as_atom(&self) -> Option<&str> {
        match self {
            SExpr::Atom(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[SExpr]> {
        match self {
            SExpr::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn head(&self) -> Option<&str> {
        self.as_list()?.first()?.as_atom()
    }

    pub fn atom_at(&self, index: usize) -> Option<&str> {
        self.as_list()?.get(index)?.as_atom()
    }

    pub fn f64_at(&self, index: usize) -> Option<f64> {
        self.atom_at(index)?.parse::<f64>().ok()
    }

    pub fn get(&self, key: &str) -> Option<&SExpr> {
        self.as_list()?
            .iter()
            .skip(1)
            .find(|item| item.head() == Some(key))
    }

    pub fn get_all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a SExpr> + 'a {
        self.as_list()
            .into_iter()
            .flat_map(|items| items.iter().skip(1))
            .filter(move |item| item.head() == Some(key))
    }

    pub fn children(&self) -> &[SExpr] {
        self.as_list().map(|l| &l[1..]).unwrap_or(&[])
    }

    pub fn atoms(&self) -> Vec<&str> {
        self.as_list()
            .map(|items| items.iter().skip(1).filter_map(|i| i.as_atom()).collect())
            .unwrap_or_default()
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn parse_expr(&mut self) -> Result<SExpr, SExprError> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return Err(SExprError {
                offset: self.pos,
                message: "unexpected end of input".into(),
            });
        }
        match self.bytes[self.pos] {
            b'(' => self.parse_list(),
            b')' => Err(SExprError {
                offset: self.pos,
                message: "unexpected ')'".into(),
            }),
            b'"' => self.parse_string().map(SExpr::Atom),
            _ => self.parse_atom().map(SExpr::Atom),
        }
    }

    fn parse_list(&mut self) -> Result<SExpr, SExprError> {
        let start = self.pos;
        self.pos += 1; // '('
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err(SExprError {
                    offset: start,
                    message: "unterminated list".into(),
                });
            }
            if self.bytes[self.pos] == b')' {
                self.pos += 1;
                return Ok(SExpr::List(items));
            }
            items.push(self.parse_expr()?);
        }
    }

    fn parse_string(&mut self) -> Result<String, SExprError> {
        let start = self.pos;
        self.pos += 1; // opening quote
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'\\' {
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    break;
                }
                let esc = self.bytes[self.pos];
                out.push(match esc {
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    other => other as char,
                });
                self.pos += 1;
            } else if b == b'"' {
                self.pos += 1;
                return Ok(out);
            } else {
                // Copy one UTF-8 scalar.
                let rest = std::str::from_utf8(&self.bytes[self.pos..]).map_err(|_| SExprError {
                    offset: self.pos,
                    message: "invalid UTF-8 in string".into(),
                })?;
                let ch = rest.chars().next().unwrap();
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err(SExprError {
            offset: start,
            message: "unterminated string".into(),
        })
    }

    fn parse_atom(&mut self) -> Result<String, SExprError> {
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() || b == b'(' || b == b')' || b == b'"' {
                break;
            }
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| SExprError {
            offset: start,
            message: "invalid UTF-8 in atom".into(),
        })?;
        Ok(s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_lists_and_escapes() {
        let e = SExpr::parse(r#"(net 1 "A \"quoted\" net")"#).unwrap();
        assert_eq!(e.head(), Some("net"));
        assert_eq!(e.f64_at(1), Some(1.0));
        assert_eq!(e.atom_at(2), Some("A \"quoted\" net"));
    }

    #[test]
    fn rejects_trailing_data() {
        assert!(SExpr::parse("(a) (b)").is_err());
    }
}
