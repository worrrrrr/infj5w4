//! Recursive-descent mathematical expression evaluator.
//!
//! Grammar:
//! ```text
//! expr    := term (('+' | '-') term)*
//! term    := unary (('*' | '/' | '%') unary)*
//! unary   := ('-' | '+') unary | power
//! power   := primary ('^' unary)?
//! primary := number | ident | ident '(' args ')' | '(' expr ')'
//! ```

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvalErrorKind {
    InvalidInput,
    Execution,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvalError {
    pub kind: EvalErrorKind,
    pub message: String,
}

impl EvalError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            kind: EvalErrorKind::InvalidInput,
            message: message.into(),
        }
    }

    fn execution(message: impl Into<String>) -> Self {
        Self {
            kind: EvalErrorKind::Execution,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for EvalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
    Comma,
}

fn tokenize(input: &str) -> Result<Vec<Token>, EvalError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = i;
                let mut seen_dot = false;
                while i < chars.len()
                    && (chars[i].is_ascii_digit() || (chars[i] == '.' && !seen_dot))
                {
                    if chars[i] == '.' {
                        seen_dot = true;
                    }
                    i += 1;
                }
                if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                    let mut j = i + 1;
                    if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                        j += 1;
                    }
                    let digits_start = j;
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j > digits_start {
                        i = j;
                    } else {
                        return Err(EvalError::invalid(format!(
                            "invalid exponent in number near '{}'",
                            chars[start..(i + 1).min(chars.len())]
                                .iter()
                                .collect::<String>()
                        )));
                    }
                }
                let text: String = chars[start..i].iter().collect();
                let value = text
                    .parse::<f64>()
                    .map_err(|_| EvalError::invalid(format!("invalid number '{text}'")))?;
                tokens.push(Token::Number(value));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let name: String = chars[start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase();
                tokens.push(Token::Ident(name));
            }
            other => {
                return Err(EvalError::invalid(format!(
                    "unexpected character '{other}' at position {i}"
                )));
            }
        }
    }
    Ok(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.pos).cloned();
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn parse(mut self) -> Result<f64, EvalError> {
        if self.tokens.is_empty() {
            return Err(EvalError::invalid("expression is empty"));
        }
        let value = self.expr()?;
        if let Some(token) = self.peek() {
            return Err(EvalError::invalid(format!(
                "unexpected token {}",
                describe_token(token)
            )));
        }
        Ok(value)
    }

    fn expr(&mut self) -> Result<f64, EvalError> {
        let mut value = self.term()?;
        loop {
            match self.peek() {
                Some(Token::Plus) => {
                    self.next();
                    value += self.term()?;
                }
                Some(Token::Minus) => {
                    self.next();
                    value -= self.term()?;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn term(&mut self) -> Result<f64, EvalError> {
        let mut value = self.unary()?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.next();
                    value *= self.unary()?;
                }
                Some(Token::Slash) => {
                    self.next();
                    let rhs = self.unary()?;
                    if rhs == 0.0 {
                        return Err(EvalError::execution("division by zero"));
                    }
                    value /= rhs;
                }
                Some(Token::Percent) => {
                    self.next();
                    let rhs = self.unary()?;
                    if rhs == 0.0 {
                        return Err(EvalError::execution("modulo by zero"));
                    }
                    value %= rhs;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<f64, EvalError> {
        match self.peek() {
            Some(Token::Minus) => {
                self.next();
                Ok(-self.unary()?)
            }
            Some(Token::Plus) => {
                self.next();
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Result<f64, EvalError> {
        let base = self.primary()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.next();
            let exponent = self.unary()?;
            Ok(base.powf(exponent))
        } else {
            Ok(base)
        }
    }

    fn primary(&mut self) -> Result<f64, EvalError> {
        match self.next() {
            Some(Token::Number(value)) => Ok(value),
            Some(Token::Ident(name)) => {
                if matches!(self.peek(), Some(Token::LParen)) {
                    self.next();
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Token::RParen)) {
                        loop {
                            args.push(self.expr()?);
                            match self.peek() {
                                Some(Token::Comma) => {
                                    self.next();
                                }
                                Some(Token::RParen) => break,
                                Some(other) => {
                                    return Err(EvalError::invalid(format!(
                                        "expected ',' or ')' in call to '{name}', found {}",
                                        describe_token(other)
                                    )));
                                }
                                None => {
                                    return Err(EvalError::invalid(format!(
                                        "missing ')' in call to '{name}'"
                                    )));
                                }
                            }
                        }
                    }
                    self.next(); // consume ')'
                    call_function(&name, &args)
                } else {
                    constant(&name)
                }
            }
            Some(Token::LParen) => {
                let value = self.expr()?;
                match self.next() {
                    Some(Token::RParen) => Ok(value),
                    _ => Err(EvalError::invalid("missing closing ')'")),
                }
            }
            Some(other) => Err(EvalError::invalid(format!(
                "unexpected token {}",
                describe_token(&other)
            ))),
            None => Err(EvalError::invalid("unexpected end of expression")),
        }
    }
}

fn describe_token(token: &Token) -> String {
    match token {
        Token::Number(v) => format!("number {v}"),
        Token::Ident(name) => format!("identifier '{name}'"),
        Token::Plus => "'+'".into(),
        Token::Minus => "'-'".into(),
        Token::Star => "'*'".into(),
        Token::Slash => "'/'".into(),
        Token::Percent => "'%'".into(),
        Token::Caret => "'^'".into(),
        Token::LParen => "'('".into(),
        Token::RParen => "')'".into(),
        Token::Comma => "','".into(),
    }
}

fn constant(name: &str) -> Result<f64, EvalError> {
    match name {
        "pi" => Ok(std::f64::consts::PI),
        "e" => Ok(std::f64::consts::E),
        "tau" => Ok(std::f64::consts::TAU),
        "phi" => Ok((1.0 + 5.0_f64.sqrt()) / 2.0),
        other => Err(EvalError::invalid(format!("unknown identifier '{other}'"))),
    }
}

fn expect_args(name: &str, args: &[f64], count: usize) -> Result<(), EvalError> {
    if args.len() != count {
        return Err(EvalError::invalid(format!(
            "function '{name}' expects {count} argument(s), got {}",
            args.len()
        )));
    }
    Ok(())
}

fn call_function(name: &str, args: &[f64]) -> Result<f64, EvalError> {
    match name {
        "sqrt" => {
            expect_args(name, args, 1)?;
            if args[0] < 0.0 {
                return Err(EvalError::execution(
                    "sqrt is undefined for negative numbers",
                ));
            }
            Ok(args[0].sqrt())
        }
        "abs" => {
            expect_args(name, args, 1)?;
            Ok(args[0].abs())
        }
        "sin" => {
            expect_args(name, args, 1)?;
            Ok(args[0].sin())
        }
        "cos" => {
            expect_args(name, args, 1)?;
            Ok(args[0].cos())
        }
        "tan" => {
            expect_args(name, args, 1)?;
            Ok(args[0].tan())
        }
        "asin" => {
            expect_args(name, args, 1)?;
            if !(-1.0..=1.0).contains(&args[0]) {
                return Err(EvalError::execution(
                    "asin argument must be between -1 and 1",
                ));
            }
            Ok(args[0].asin())
        }
        "acos" => {
            expect_args(name, args, 1)?;
            if !(-1.0..=1.0).contains(&args[0]) {
                return Err(EvalError::execution(
                    "acos argument must be between -1 and 1",
                ));
            }
            Ok(args[0].acos())
        }
        "atan" => {
            expect_args(name, args, 1)?;
            Ok(args[0].atan())
        }
        "atan2" => {
            expect_args(name, args, 2)?;
            Ok(args[0].atan2(args[1]))
        }
        "ln" => {
            expect_args(name, args, 1)?;
            if args[0] <= 0.0 {
                return Err(EvalError::execution("ln is undefined for values <= 0"));
            }
            Ok(args[0].ln())
        }
        "log" | "log10" => {
            expect_args(name, args, 1)?;
            if args[0] <= 0.0 {
                return Err(EvalError::execution("log is undefined for values <= 0"));
            }
            Ok(args[0].log10())
        }
        "log2" => {
            expect_args(name, args, 1)?;
            if args[0] <= 0.0 {
                return Err(EvalError::execution("log2 is undefined for values <= 0"));
            }
            Ok(args[0].log2())
        }
        "exp" => {
            expect_args(name, args, 1)?;
            Ok(args[0].exp())
        }
        "floor" => {
            expect_args(name, args, 1)?;
            Ok(args[0].floor())
        }
        "ceil" => {
            expect_args(name, args, 1)?;
            Ok(args[0].ceil())
        }
        "round" => {
            expect_args(name, args, 1)?;
            Ok(args[0].round())
        }
        "sign" => {
            expect_args(name, args, 1)?;
            Ok(if args[0] > 0.0 {
                1.0
            } else if args[0] < 0.0 {
                -1.0
            } else {
                0.0
            })
        }
        "min" => {
            expect_args(name, args, 2)?;
            Ok(args[0].min(args[1]))
        }
        "max" => {
            expect_args(name, args, 2)?;
            Ok(args[0].max(args[1]))
        }
        "pow" => {
            expect_args(name, args, 2)?;
            Ok(args[0].powf(args[1]))
        }
        "hypot" => {
            expect_args(name, args, 2)?;
            Ok(args[0].hypot(args[1]))
        }
        other => Err(EvalError::invalid(format!("unknown function '{other}'"))),
    }
}

/// Evaluate an expression, rejecting NaN/infinite results.
pub fn evaluate(input: &str) -> Result<f64, EvalError> {
    let tokens = tokenize(input)?;
    let value = Parser { tokens, pos: 0 }.parse()?;
    if !value.is_finite() {
        return Err(EvalError::execution("result is not a finite number"));
    }
    Ok(value)
}

/// Compact human formatting: integers without decimals, otherwise rounded to
/// 12 decimal places to hide floating point noise (e.g. 0.1 + 0.2 -> 0.3).
pub fn format_number(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    let rounded = if value.abs() < 1e12 {
        (value * 1e10).round() / 1e10
    } else {
        value
    };
    if rounded == rounded.trunc() && rounded.abs() < 1e15 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(input: &str) -> f64 {
        evaluate(input).unwrap_or_else(|e| panic!("{input}: {e}"))
    }

    fn err(input: &str) -> EvalError {
        evaluate(input).expect_err("expected error")
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(eval("2 + 2"), 4.0);
        assert_eq!(eval("2 + 3 * 4"), 14.0);
        assert_eq!(eval("(2 + 3) * 4"), 20.0);
        assert_eq!(eval("10 / 4"), 2.5);
        assert_eq!(eval("10 % 3"), 1.0);
        assert_eq!(eval("1 + 2 * 3 - 4 / 2"), 5.0);
        assert_eq!(eval("0.1 + 0.2"), 0.30000000000000004);
    }

    #[test]
    fn unary_and_power_precedence() {
        assert_eq!(eval("-2^2"), -4.0);
        assert_eq!(eval("(-2)^2"), 4.0);
        assert_eq!(eval("2^3^2"), 512.0);
        assert_eq!(eval("2^-2"), 0.25);
        assert_eq!(eval("--5"), 5.0);
        assert_eq!(eval("+5"), 5.0);
    }

    #[test]
    fn numbers_in_scientific_notation() {
        assert_eq!(eval("1e3"), 1000.0);
        assert_eq!(eval("2.5e-1"), 0.25);
        assert_eq!(eval(".5 + .25"), 0.75);
    }

    #[test]
    fn functions_and_constants() {
        assert_eq!(eval("sqrt(16)"), 4.0);
        assert_eq!(eval("abs(-3) + max(2, 7) + min(1, 9)"), 11.0);
        assert_eq!(eval("pow(2, 10)"), 1024.0);
        assert_eq!(eval("round(2.6)"), 3.0);
        assert_eq!(eval("floor(2.9) + ceil(2.1)"), 5.0);
        assert!((eval("sin(0)")).abs() < 1e-12);
        assert!((eval("cos(0)") - 1.0).abs() < 1e-12);
        assert!((eval("log(1000)") - 3.0).abs() < 1e-12);
        assert!((eval("ln(e)") - 1.0).abs() < 1e-12);
        assert!((eval("hypot(3, 4)") - 5.0).abs() < 1e-12);
        assert!((eval("2 * pi") - std::f64::consts::TAU).abs() < 1e-12);
        assert!((eval("phi^2 - phi - 1") - 0.0).abs() < 1e-12);
    }

    #[test]
    fn reports_syntax_and_domain_errors() {
        assert_eq!(err("").kind, EvalErrorKind::InvalidInput);
        assert_eq!(err("2 +").kind, EvalErrorKind::InvalidInput);
        assert_eq!(err("(2 + 3").kind, EvalErrorKind::InvalidInput);
        assert_eq!(err("2 $ 3").kind, EvalErrorKind::InvalidInput);
        assert_eq!(err("hello").kind, EvalErrorKind::InvalidInput);
        assert_eq!(err("nope(2)").kind, EvalErrorKind::InvalidInput);
        assert_eq!(err("sqrt(1, 2)").kind, EvalErrorKind::InvalidInput);
        assert_eq!(err("2 3").kind, EvalErrorKind::InvalidInput);
        assert_eq!(err("1.2.3").kind, EvalErrorKind::InvalidInput);

        assert_eq!(err("1 / 0").kind, EvalErrorKind::Execution);
        assert!(err("1 / 0").message.contains("division by zero"));
        assert_eq!(err("5 % 0").kind, EvalErrorKind::Execution);
        assert_eq!(err("sqrt(-1)").kind, EvalErrorKind::Execution);
        assert_eq!(err("ln(0)").kind, EvalErrorKind::Execution);
        assert_eq!(err("asin(2)").kind, EvalErrorKind::Execution);
        assert_eq!(err("10^400").kind, EvalErrorKind::Execution);
    }

    #[test]
    fn formats_numbers_compactly() {
        assert_eq!(format_number(4.0), "4");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(0.30000000000000004), "0.3");
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(1.0 / 3.0), "0.3333333333");
    }
}
