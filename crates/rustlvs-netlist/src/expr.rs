use crate::{Error, Result};
use std::collections::BTreeMap;

pub fn number(input: &str) -> Result<f64> {
    let text = input.trim();
    let bytes = text.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let start = end;
    while bytes
        .get(end)
        .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
    {
        end += 1;
    }
    if end == start {
        return Err(invalid(input));
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exponent = end + 1;
        if matches!(bytes.get(exponent), Some(b'+' | b'-')) {
            exponent += 1;
        }
        let before_digits = exponent;
        while bytes.get(exponent).is_some_and(u8::is_ascii_digit) {
            exponent += 1;
        }
        if exponent > before_digits {
            end = exponent;
        }
    }
    let base = text[..end].parse::<f64>().map_err(|_| invalid(input))?;
    let mantissa = text[..end].split(['e', 'E']).next().unwrap_or("");
    if base == 0.0 && mantissa.bytes().any(|digit| (b'1'..=b'9').contains(&digit)) {
        return Err(invalid(input));
    }
    let suffix = text[end..].to_ascii_lowercase();
    let (scale, units) = match suffix.as_str() {
        "" => (1.0, ""),
        suffix if suffix.starts_with("meg") => (1e6, &suffix[3..]),
        suffix if suffix.starts_with("mil") => (25.4e-6, &suffix[3..]),
        suffix => {
            let scale = match suffix.as_bytes()[0] {
                b't' => 1e12,
                b'g' => 1e9,
                b'k' => 1e3,
                b'm' => 1e-3,
                b'u' => 1e-6,
                b'n' => 1e-9,
                b'p' => 1e-12,
                b'f' => 1e-15,
                b'a' => 1e-18,
                b'v' | b'o' | b'h' | b's' => 1.0,
                _ => return Err(invalid(input)),
            };
            (scale, &suffix[1..])
        }
    };
    if !units.bytes().all(|c| c.is_ascii_alphabetic()) {
        return Err(invalid(input));
    }
    let value = base * scale;
    if value.is_finite() && (base == 0.0 || value != 0.0) {
        Ok(value)
    } else {
        Err(invalid(input))
    }
}

fn invalid(text: &str) -> Error {
    Error::new(
        "numeric_expression",
        format!("invalid numeric expression {text:?}"),
    )
}

pub(crate) fn evaluate(input: &str, parameters: &BTreeMap<String, f64>) -> Result<f64> {
    let input = input.trim();
    let input = input
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
        .unwrap_or(input);
    let mut expression = Expression {
        input,
        pos: 0,
        parameters,
    };
    let value = expression.binary(0, 0)?;
    if expression.peek().is_some() || !value.is_finite() {
        return Err(invalid(input));
    }
    Ok(value)
}

struct Expression<'a> {
    input: &'a str,
    pos: usize,
    parameters: &'a BTreeMap<String, f64>,
}

impl Expression<'_> {
    fn peek(&mut self) -> Option<u8> {
        while self
            .input
            .as_bytes()
            .get(self.pos)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.pos += 1;
        }
        self.input.as_bytes().get(self.pos).copied()
    }

    fn binary(&mut self, min: u8, depth: usize) -> Result<f64> {
        if depth > 64 {
            return Err(Error::limit("expression_depth"));
        }
        let mut left = self.atom(depth)?;
        while let Some(op) = self.peek() {
            let priority = match op {
                b'+' | b'-' => 1,
                b'*' | b'/' => 2,
                b'^' => 4,
                _ => break,
            };
            if priority < min {
                break;
            }
            self.pos += 1;
            let right = self.binary(priority + u8::from(op != b'^'), depth + 1)?;
            left = match op {
                b'+' => left + right,
                b'-' => left - right,
                b'*' => left * right,
                b'/' => left / right,
                _ => left.powf(right),
            };
            if !left.is_finite() {
                return Err(invalid(self.input));
            }
        }
        Ok(left)
    }

    fn atom(&mut self, depth: usize) -> Result<f64> {
        let first = self.peek().ok_or_else(|| invalid(self.input))?;
        let start = self.pos;
        self.pos += 1;
        match first {
            b'+' => self.binary(3, depth + 1),
            b'-' => Ok(-self.binary(3, depth + 1)?),
            b'(' | b'{' => {
                let value = self.binary(0, depth + 1)?;
                let close = if first == b'(' { b')' } else { b'}' };
                if self.peek() != Some(close) {
                    return Err(invalid(self.input));
                }
                self.pos += 1;
                Ok(value)
            }
            b'0'..=b'9' | b'.' => {
                let bytes = self.input.as_bytes();
                while let Some(c) = bytes.get(self.pos) {
                    let exponent_sign = matches!(c, b'+' | b'-')
                        && matches!(bytes[self.pos - 1], b'e' | b'E')
                        && bytes.get(self.pos + 1).is_some_and(u8::is_ascii_digit);
                    if !c.is_ascii_alphanumeric() && *c != b'.' && !exponent_sign {
                        break;
                    }
                    self.pos += 1;
                }
                number(&self.input[start..self.pos])
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while self
                    .input
                    .as_bytes()
                    .get(self.pos)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                {
                    self.pos += 1;
                }
                let name = self.input[start..self.pos].to_ascii_lowercase();
                self.parameters.get(&name).copied().ok_or_else(|| {
                    Error::new("undefined_parameter", format!("undefined parameter {name}"))
                })
            }
            _ => Err(invalid(self.input)),
        }
    }
}

pub(crate) fn parameters(
    base: &BTreeMap<String, f64>,
    expressions: &BTreeMap<String, String>,
    overrides: &BTreeMap<String, f64>,
) -> Result<BTreeMap<String, f64>> {
    let mut resolved = base.clone();
    let mut pending = Vec::new();
    for (name, expression) in expressions {
        resolved.remove(name);
        if !overrides.contains_key(name) {
            pending.push((name, expression));
        }
    }
    resolved.extend(overrides.iter().map(|(name, value)| (name.clone(), *value)));
    for _ in 0..64 {
        if pending.is_empty() {
            return Ok(resolved);
        }
        let before = pending.len();
        let mut deferred = Vec::new();
        let mut unresolved = None;
        for (name, expression) in pending {
            match evaluate(expression, &resolved) {
                Ok(value) => {
                    resolved.insert(name.clone(), value);
                }
                Err(error) if error.code == "undefined_parameter" => {
                    unresolved = Some(error.at(name));
                    deferred.push((name, expression));
                }
                Err(error) => return Err(error.at(name)),
            }
        }
        if deferred.len() == before {
            return Err(unresolved.unwrap_or_else(|| invalid("parameter dependencies")));
        }
        pending = deferred;
    }
    Err(Error::limit("parameter_depth"))
}
