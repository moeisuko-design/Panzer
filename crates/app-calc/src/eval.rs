use std::collections::BTreeMap;
use std::str::FromStr;

use rust_decimal::prelude::*; //ใช้ rust_decimal เพื่อไม่ให้ทศนิยมคลาดเคลื่อน เพราะมัน Precise
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::lexer::{CalcError, Token, TokenKind, is_constant_name, tokenize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AngleMode {
    #[default]
    Deg,
    Rad,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CalcValue {
    Exact(Decimal),
    Approx(f64),
}

impl CalcValue {
    pub fn is_approx(self) -> bool {
        matches!(self, Self::Approx(_))
    }

    pub fn to_f64(self) -> Result<f64, CalcError> {
        let v = match self {
            Self::Exact(d) => d.to_f64().ok_or(CalcError::Overflow)?,
            Self::Approx(f) => f,
        };
        if v.is_nan() {
            return Err(CalcError::DomainError("not a number".to_string()));
        }
        if !v.is_finite() {
            return Err(CalcError::Overflow);
        }
        Ok(v)
    }

    pub fn format_display(self) -> Result<String, CalcError> {
        match self {
            Self::Exact(d) => Ok(format_decimal(d)),
            Self::Approx(f) => format_f64(f),
        }
    }

    pub fn to_storage_string(self) -> Result<String, CalcError> {
        match self {
            Self::Exact(d) => Ok(d.normalize().to_string()),
            Self::Approx(f) => {
                if !f.is_finite() {
                    return Err(CalcError::Overflow);
                }
                Ok(format!("~{f}"))
            }
        }
    }

    pub fn from_storage_string(s: &str) -> Option<Self> {
        if let Some(rest) = s.strip_prefix('~') {
            rest.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(Self::Approx)
        } else {
            Decimal::from_str(s)
                .ok()
                .map(Self::Exact)
                .or_else(|| s.parse::<f64>().ok().filter(|v| v.is_finite()).map(Self::Approx))
        }
    }
}

pub struct EvalOutcome {
    pub value: CalcValue,
    pub assigned_var: Option<String>,
}

pub fn evaluate_expression(
    input: &str,
    angle_mode: AngleMode,
    ans: Option<CalcValue>,
    variables: &BTreeMap<String, CalcValue>,
) -> Result<EvalOutcome, CalcError> {
    let tokens = tokenize(input)?;
    let mut parser = Parser {
        tokens,
        pos: 0,
        angle_mode,
        ans,
        variables,
    };

    // Check variable assignment: `ident = expr`
    let assigned_var = if parser.tokens.len() >= 2
        && matches!(parser.tokens[0].kind, TokenKind::Ident(_))
        && matches!(parser.tokens[1].kind, TokenKind::Equals)
    {
        let TokenKind::Ident(name) = parser.tokens[0].kind.clone() else {
            unreachable!();
        };
        if is_reserved_name(&name) {
            return Err(CalcError::ReservedIdentifier(name));
        }
        parser.pos = 2;
        Some(name)
    } else {
        None
    };

    let value = parser.parse_expr()?;
    if let Some(extra) = parser.peek() {
        return Err(CalcError::UnexpectedToken(format!("{:?}", extra.kind)));
    }
    Ok(EvalOutcome {
        value,
        assigned_var,
    })
}

fn is_reserved_name(name: &str) -> bool {
    is_constant_name(name) || is_builtin_function(name)
}

fn is_builtin_function(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "sqrt"
            | "cbrt"
            | "ln"
            | "log"
            | "log10"
            | "log2"
            | "exp"
            | "abs"
            | "floor"
            | "ceil"
            | "round"
            | "fact"
            | "pow"
            | "min"
            | "max"
            | "deg"
            | "rad"
    )
}

struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    angle_mode: AngleMode,
    ans: Option<CalcValue>,
    variables: &'a BTreeMap<String, CalcValue>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn bump(&mut self) -> Option<Token> {
        if self.pos < self.tokens.len() {
            let t = self.tokens[self.pos].clone();
            self.pos += 1;
            Some(t)
        } else {
            None
        }
    }

    fn parse_expr(&mut self) -> Result<CalcValue, CalcError> {
        let mut left = self.parse_term()?;
        while let Some(tok) = self.peek() {
            match tok.kind {
                TokenKind::Plus => {
                    self.bump();
                    let right = self.parse_term()?;
                    left = eval_add(left, right)?;
                }
                TokenKind::Minus => {
                    self.bump();
                    let right = self.parse_term()?;
                    left = eval_sub(left, right)?;
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_term(&mut self) -> Result<CalcValue, CalcError> {
        let mut left = self.parse_unary()?;
        while let Some(tok) = self.peek() {
            match tok.kind {
                TokenKind::Star => {
                    self.bump();
                    let right = self.parse_unary()?;
                    left = eval_mul(left, right)?;
                }
                TokenKind::Slash => {
                    self.bump();
                    let right = self.parse_unary()?;
                    left = eval_div(left, right)?;
                }
                TokenKind::Percent => {
                    self.bump();
                    // Allow postfix percent (`50%` = 0.5) when NOT followed by an expression starter,
                    // otherwise binary modulo (`17 % 5` = 2).
                    if self.peek().is_some_and(|t| starts_expr(&t.kind)) {
                        let right = self.parse_unary()?;
                        left = eval_rem(left, right)?;
                    } else {
                        left = eval_div(left, CalcValue::Exact(Decimal::from(100)))?;
                    }
                }
                _ => break,
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<CalcValue, CalcError> {
        if let Some(tok) = self.peek() {
            match tok.kind {
                TokenKind::Plus => {
                    self.bump();
                    return self.parse_unary();
                }
                TokenKind::Minus => {
                    self.bump();
                    let val = self.parse_unary()?;
                    return eval_neg(val);
                }
                _ => {}
            }
        }
        self.parse_power()
    }

    fn parse_power(&mut self) -> Result<CalcValue, CalcError> {
        let base = self.parse_postfix()?;
        if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Caret)) {
            self.bump();
            // Right-associative exponentiation (`2^3^2 = 512`, `2^-3 = 0.125`)
            let exp = self.parse_unary()?;
            return eval_pow(base, exp);
        }
        Ok(base)
    }

    fn parse_postfix(&mut self) -> Result<CalcValue, CalcError> {
        let mut val = self.parse_primary()?;
        while matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Bang)) {
            self.bump();
            val = eval_factorial(val)?;
        }
        Ok(val)
    }

    fn parse_primary(&mut self) -> Result<CalcValue, CalcError> {
        let tok = self
            .bump()
            .ok_or_else(|| CalcError::UnexpectedToken("end of expression".to_string()))?;

        match tok.kind {
            TokenKind::Number(lit) => parse_number_literal(&lit),
            TokenKind::LParen => {
                let inner = self.parse_expr()?;
                match self.bump() {
                    Some(Token {
                        kind: TokenKind::RParen,
                        ..
                    }) => Ok(inner),
                    _ => Err(CalcError::MissingRightParen),
                }
            }
            TokenKind::Ident(name) => {
                // Allow `√9` (`sqrt` directly followed by a primary without parens)
                if name.eq_ignore_ascii_case("sqrt")
                    && !matches!(self.peek().map(|t| &t.kind), Some(TokenKind::LParen))
                {
                    let arg = self.parse_unary()?;
                    return eval_function(&name, &[arg], self.angle_mode);
                }

                if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::LParen)) {
                    self.bump(); // consume '('
                    let mut args = Vec::new();
                    if !matches!(self.peek().map(|t| &t.kind), Some(TokenKind::RParen)) {
                        loop {
                            args.push(self.parse_expr()?);
                            if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Comma)) {
                                self.bump();
                            } else {
                                break;
                            }
                        }
                    }
                    match self.bump() {
                        Some(Token {
                            kind: TokenKind::RParen,
                            ..
                        }) => eval_function(&name, &args, self.angle_mode),
                        _ => Err(CalcError::MissingRightParen),
                    }
                } else {
                    self.resolve_identifier(&name)
                }
            }
            other => Err(CalcError::UnexpectedToken(format!("{other:?}"))),
        }
    }

    fn resolve_identifier(&self, name: &str) -> Result<CalcValue, CalcError> {
        match name.to_ascii_lowercase().as_str() {
            "pi" => Ok(CalcValue::Exact(Decimal::PI)),
            "e" => Ok(CalcValue::Exact(Decimal::E)),
            "tau" => Ok(CalcValue::Exact(Decimal::TWO_PI)),
            "ans" => Ok(self.ans.unwrap_or(CalcValue::Exact(Decimal::ZERO))),
            _ => {
                if let Some(&val) = self.variables.get(name) {
                    Ok(val)
                } else {
                    Err(CalcError::UnknownIdentifier(name.to_string()))
                }
            }
        }
    }
}

fn starts_expr(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Number(_)
            | TokenKind::Ident(_)
            | TokenKind::LParen
            | TokenKind::Plus
            | TokenKind::Minus
    )
}

fn parse_number_literal(raw: &str) -> Result<CalcValue, CalcError> {
    let clean: String = raw.chars().filter(|&c| c != '_').collect();
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        let n = i128::from_str_radix(hex, 16).map_err(|_| CalcError::InvalidNumber {
            literal: raw.to_string(),
        })?;
        return Ok(Decimal::from_i128(n)
            .map(CalcValue::Exact)
            .unwrap_or(CalcValue::Approx(n as f64)));
    }
    if let Some(bin) = clean
        .strip_prefix("0b")
        .or_else(|| clean.strip_prefix("0B"))
    {
        let n = i128::from_str_radix(bin, 2).map_err(|_| CalcError::InvalidNumber {
            literal: raw.to_string(),
        })?;
        return Ok(Decimal::from_i128(n)
            .map(CalcValue::Exact)
            .unwrap_or(CalcValue::Approx(n as f64)));
    }
    if let Some(oct) = clean
        .strip_prefix("0o")
        .or_else(|| clean.strip_prefix("0O"))
    {
        let n = i128::from_str_radix(oct, 8).map_err(|_| CalcError::InvalidNumber {
            literal: raw.to_string(),
        })?;
        return Ok(Decimal::from_i128(n)
            .map(CalcValue::Exact)
            .unwrap_or(CalcValue::Approx(n as f64)));
    }

    if let Ok(d) = Decimal::from_str(&clean).or_else(|_| Decimal::from_scientific(&clean)) {
        return Ok(CalcValue::Exact(d));
    }

    if let Ok(f) = clean.parse::<f64>() {
        if f.is_finite() {
            return Ok(CalcValue::Approx(f));
        }
        return Err(CalcError::Overflow);
    }

    Err(CalcError::InvalidNumber {
        literal: raw.to_string(),
    })
}

fn eval_neg(val: CalcValue) -> Result<CalcValue, CalcError> {
    match val {
        CalcValue::Exact(d) => Ok(CalcValue::Exact(-d)),
        CalcValue::Approx(f) => Ok(CalcValue::Approx(-f)),
    }
}

fn eval_add(a: CalcValue, b: CalcValue) -> Result<CalcValue, CalcError> {
    match (a, b) {
        (CalcValue::Exact(x), CalcValue::Exact(y)) => match x.checked_add(y) {
            Some(sum) => Ok(CalcValue::Exact(sum)),
            None => checked_approx(a.to_f64()? + b.to_f64()?),
        },
        _ => checked_approx(a.to_f64()? + b.to_f64()?),
    }
}

fn eval_sub(a: CalcValue, b: CalcValue) -> Result<CalcValue, CalcError> {
    match (a, b) {
        (CalcValue::Exact(x), CalcValue::Exact(y)) => match x.checked_sub(y) {
            Some(diff) => Ok(CalcValue::Exact(diff)),
            None => checked_approx(a.to_f64()? - b.to_f64()?),
        },
        _ => checked_approx(a.to_f64()? - b.to_f64()?),
    }
}

fn eval_mul(a: CalcValue, b: CalcValue) -> Result<CalcValue, CalcError> {
    match (a, b) {
        (CalcValue::Exact(x), CalcValue::Exact(y)) => match x.checked_mul(y) {
            Some(prod) => Ok(CalcValue::Exact(prod)),
            None => checked_approx(a.to_f64()? * b.to_f64()?),
        },
        _ => checked_approx(a.to_f64()? * b.to_f64()?),
    }
}

fn eval_div(a: CalcValue, b: CalcValue) -> Result<CalcValue, CalcError> {
    match (a, b) {
        (CalcValue::Exact(x), CalcValue::Exact(y)) => {
            if y.is_zero() {
                return Err(CalcError::DivisionByZero);
            }
            match x.checked_div(y) {
                Some(q) => Ok(CalcValue::Exact(q)),
                None => checked_approx(a.to_f64()? / b.to_f64()?),
            }
        }
        _ => {
            let rhs = b.to_f64()?;
            if rhs == 0.0 {
                return Err(CalcError::DivisionByZero);
            }
            checked_approx(a.to_f64()? / rhs)
        }
    }
}

fn eval_rem(a: CalcValue, b: CalcValue) -> Result<CalcValue, CalcError> {
    match (a, b) {
        (CalcValue::Exact(x), CalcValue::Exact(y)) => {
            if y.is_zero() {
                return Err(CalcError::DivisionByZero);
            }
            match x.checked_rem(y) {
                Some(r) => Ok(CalcValue::Exact(r)),
                None => checked_approx(a.to_f64()? % b.to_f64()?),
            }
        }
        _ => {
            let rhs = b.to_f64()?;
            if rhs == 0.0 {
                return Err(CalcError::DivisionByZero);
            }
            checked_approx(a.to_f64()? % rhs)
        }
    }
}

fn eval_pow(base: CalcValue, exp: CalcValue) -> Result<CalcValue, CalcError> {
    if let (CalcValue::Exact(b), CalcValue::Exact(e)) = (base, exp) {
        // Exact integer exponent path (fast and accurate for `2^10`, `10^-3`, etc.)
        if e.fract().is_zero()
            && let Some(ei) = e.to_i64()
        {
            if b.is_zero() && ei < 0 {
                return Err(CalcError::DivisionByZero);
            }
            if let Some(res) = b.checked_powi(ei) {
                return Ok(CalcValue::Exact(res));
            }
        }
        // Fractional power for non-negative base via Decimal `checked_powd`
        if !b.is_sign_negative()
            && let Some(res) = b.checked_powd(e)
        {
            return Ok(CalcValue::Exact(res));
        }
    }

    let bf = base.to_f64()?;
    let ef = exp.to_f64()?;
    if bf == 0.0 && ef < 0.0 {
        return Err(CalcError::DivisionByZero);
    }
    if bf < 0.0 && ef.fract() != 0.0 {
        return Err(CalcError::DomainError(
            "negative base with non-integer exponent".to_string(),
        ));
    }
    checked_approx(bf.powf(ef))
}

fn eval_factorial(val: CalcValue) -> Result<CalcValue, CalcError> {
    let n: u64 = match val {
        CalcValue::Exact(d) => {
            if d.is_sign_negative() || !d.fract().is_zero() {
                return Err(CalcError::DomainError(
                    "factorial requires a non-negative integer".to_string(),
                ));
            }
            d.to_u64().ok_or(CalcError::Overflow)?
        }
        CalcValue::Approx(f) => {
            if f < 0.0 || f.fract() != 0.0 {
                return Err(CalcError::DomainError(
                    "factorial requires a non-negative integer".to_string(),
                ));
            }
            if f > 170.0 {
                return Err(CalcError::Overflow);
            }
            f as u64
        }
    };

    if n > 170 {
        return Err(CalcError::Overflow);
    }

    // Exact Decimal up to 27! (`27! = 10888869450418352160768000000` fits in Decimal)
    if n <= 27 {
        let mut acc = Decimal::ONE;
        for k in 2..=n {
            acc = acc
                .checked_mul(Decimal::from(k))
                .ok_or(CalcError::Overflow)?;
        }
        return Ok(CalcValue::Exact(acc));
    }

    // Fallback to `Approx(f64)` for 28! ..= 170!
    let mut acc = 1.0_f64;
    for k in 2..=n {
        acc *= k as f64;
    }
    checked_approx(acc)
}

fn eval_function(name: &str, args: &[CalcValue], angle_mode: AngleMode) -> Result<CalcValue, CalcError> {
    let lower = name.to_ascii_lowercase();
    let expect_1 = || -> Result<CalcValue, CalcError> {
        if args.len() != 1 {
            return Err(CalcError::WrongArity {
                name: name.to_string(),
                expected: "1".to_string(),
                got: args.len(),
            });
        }
        Ok(args[0])
    };

    match lower.as_str() {
        "sin" => eval_trig_sin(expect_1()?, angle_mode),
        "cos" => eval_trig_cos(expect_1()?, angle_mode),
        "tan" => eval_trig_tan(expect_1()?, angle_mode),
        "asin" => {
            let x = expect_1()?.to_f64()?;
            if !(-1.0..=1.0).contains(&x) {
                return Err(CalcError::DomainError("asin domain is [-1, 1]".to_string()));
            }
            let rad = x.asin();
            Ok(from_rad_output(rad, angle_mode))
        }
        "acos" => {
            let x = expect_1()?.to_f64()?;
            if !(-1.0..=1.0).contains(&x) {
                return Err(CalcError::DomainError("acos domain is [-1, 1]".to_string()));
            }
            let rad = x.acos();
            Ok(from_rad_output(rad, angle_mode))
        }
        "atan" => {
            let x = expect_1()?.to_f64()?;
            Ok(from_rad_output(x.atan(), angle_mode))
        }
        "sinh" => checked_approx(expect_1()?.to_f64()?.sinh()),
        "cosh" => checked_approx(expect_1()?.to_f64()?.cosh()),
        "tanh" => checked_approx(expect_1()?.to_f64()?.tanh()),
        "sqrt" => {
            let v = expect_1()?;
            match v {
                CalcValue::Exact(d) => {
                    if d.is_sign_negative() {
                        return Err(CalcError::DomainError(
                            "sqrt of negative number".to_string(),
                        ));
                    }
                    match d.sqrt() {
                        Some(res) => Ok(CalcValue::Exact(res)),
                        None => checked_approx(v.to_f64()?.sqrt()),
                    }
                }
                CalcValue::Approx(f) => {
                    if f < 0.0 {
                        return Err(CalcError::DomainError(
                            "sqrt of negative number".to_string(),
                        ));
                    }
                    checked_approx(f.sqrt())
                }
            }
        }
        "cbrt" => checked_approx(expect_1()?.to_f64()?.cbrt()),
        "ln" => {
            let v = expect_1()?;
            let vf = v.to_f64()?;
            if vf <= 0.0 {
                return Err(CalcError::DomainError(
                    "ln requires a positive argument".to_string(),
                ));
            }
            if let CalcValue::Exact(d) = v
                && let Some(res) = d.checked_ln()
            {
                return Ok(CalcValue::Exact(res));
            }
            checked_approx(vf.ln())
        }
        "log" | "log10" => {
            if args.len() == 2 {
                // `log(value, base)` convenience support
                let val = args[0].to_f64()?;
                let base = args[1].to_f64()?;
                if val <= 0.0 || base <= 0.0 || base == 1.0 {
                    return Err(CalcError::DomainError(
                        "invalid logarithm domain".to_string(),
                    ));
                }
                return checked_approx(val.log(base));
            }
            let v = expect_1()?;
            let vf = v.to_f64()?;
            if vf <= 0.0 {
                return Err(CalcError::DomainError(
                    "log requires a positive argument".to_string(),
                ));
            }
            if let CalcValue::Exact(d) = v
                && let Some(res) = d.checked_log10()
            {
                return Ok(CalcValue::Exact(res));
            }
            checked_approx(vf.log10())
        }
        "log2" => {
            let vf = expect_1()?.to_f64()?;
            if vf <= 0.0 {
                return Err(CalcError::DomainError(
                    "log2 requires a positive argument".to_string(),
                ));
            }
            checked_approx(vf.log2())
        }
        "exp" => {
            let v = expect_1()?;
            if let CalcValue::Exact(d) = v
                && let Some(res) = d.checked_exp()
            {
                return Ok(CalcValue::Exact(res));
            }
            checked_approx(v.to_f64()?.exp())
        }
        "abs" => match expect_1()? {
            CalcValue::Exact(d) => Ok(CalcValue::Exact(d.abs())),
            CalcValue::Approx(f) => Ok(CalcValue::Approx(f.abs())),
        },
        "floor" => match expect_1()? {
            CalcValue::Exact(d) => Ok(CalcValue::Exact(d.floor())),
            CalcValue::Approx(f) => checked_approx(f.floor()),
        },
        "ceil" => match expect_1()? {
            CalcValue::Exact(d) => Ok(CalcValue::Exact(d.ceil())),
            CalcValue::Approx(f) => checked_approx(f.ceil()),
        },
        "round" => match expect_1()? {
            CalcValue::Exact(d) => Ok(CalcValue::Exact(d.round())),
            CalcValue::Approx(f) => checked_approx(f.round()),
        },
        "fact" => eval_factorial(expect_1()?),
        "deg" => {
            // radians -> degrees
            let x = expect_1()?;
            let factor = Decimal::from(180) / Decimal::PI;
            match x {
                CalcValue::Exact(d) => match d.checked_mul(factor) {
                    Some(res) => Ok(CalcValue::Exact(res)),
                    None => checked_approx(x.to_f64()?.to_degrees()),
                },
                CalcValue::Approx(f) => checked_approx(f.to_degrees()),
            }
        }
        "rad" => {
            // degrees -> radians
            let x = expect_1()?;
            let factor = Decimal::PI / Decimal::from(180);
            match x {
                CalcValue::Exact(d) => match d.checked_mul(factor) {
                    Some(res) => Ok(CalcValue::Exact(res)),
                    None => checked_approx(x.to_f64()?.to_radians()),
                },
                CalcValue::Approx(f) => checked_approx(f.to_radians()),
            }
        }
        "pow" => {
            if args.len() != 2 {
                return Err(CalcError::WrongArity {
                    name: name.to_string(),
                    expected: "2".to_string(),
                    got: args.len(),
                });
            }
            eval_pow(args[0], args[1])
        }
        "min" | "max" => {
            if args.is_empty() {
                return Err(CalcError::WrongArity {
                    name: name.to_string(),
                    expected: "at least 1".to_string(),
                    got: 0,
                });
            }
            let is_min = lower == "min";
            let mut best = args[0];
            for &candidate in &args[1..] {
                let cmp = compare_values(candidate, best)?;
                if (is_min && cmp.is_lt()) || (!is_min && cmp.is_gt()) {
                    best = candidate;
                }
            }
            Ok(best)
        }
        _ => Err(CalcError::UnknownFunction(name.to_string())),
    }
}

fn compare_values(a: CalcValue, b: CalcValue) -> Result<std::cmp::Ordering, CalcError> {
    match (a, b) {
        (CalcValue::Exact(x), CalcValue::Exact(y)) => Ok(x.cmp(&y)),
        _ => {
            let xf = a.to_f64()?;
            let yf = b.to_f64()?;
            xf.partial_cmp(&yf)
                .ok_or_else(|| CalcError::DomainError("cannot compare NaN".to_string()))
        }
    }
}

fn exact_deg_mod_360(val: CalcValue) -> Option<i32> {
    let CalcValue::Exact(d) = val else {
        return None;
    };
    if !d.fract().is_zero() {
        return None;
    }
    let rem = d.checked_rem(Decimal::from(360))?.to_i32()?;
    Some(rem.rem_euclid(360))
}

fn eval_trig_sin(val: CalcValue, mode: AngleMode) -> Result<CalcValue, CalcError> {
    if mode == AngleMode::Deg
        && let Some(deg) = exact_deg_mod_360(val)
    {
        match deg {
            0 | 180 => return Ok(CalcValue::Exact(Decimal::ZERO)),
            30 | 150 => return Ok(CalcValue::Exact(Decimal::new(5, 1))),
            90 => return Ok(CalcValue::Exact(Decimal::ONE)),
            210 | 330 => return Ok(CalcValue::Exact(Decimal::new(-5, 1))),
            270 => return Ok(CalcValue::Exact(Decimal::NEGATIVE_ONE)),
            _ => {}
        }
    }
    let rad = to_radians_f64(val, mode)?;
    checked_approx(clean_tiny_zero(rad.sin()))
}

fn eval_trig_cos(val: CalcValue, mode: AngleMode) -> Result<CalcValue, CalcError> {
    if mode == AngleMode::Deg
        && let Some(deg) = exact_deg_mod_360(val)
    {
        match deg {
            0 => return Ok(CalcValue::Exact(Decimal::ONE)),
            60 | 300 => return Ok(CalcValue::Exact(Decimal::new(5, 1))),
            90 | 270 => return Ok(CalcValue::Exact(Decimal::ZERO)),
            120 | 240 => return Ok(CalcValue::Exact(Decimal::new(-5, 1))),
            180 => return Ok(CalcValue::Exact(Decimal::NEGATIVE_ONE)),
            _ => {}
        }
    }
    let rad = to_radians_f64(val, mode)?;
    checked_approx(clean_tiny_zero(rad.cos()))
}

fn eval_trig_tan(val: CalcValue, mode: AngleMode) -> Result<CalcValue, CalcError> {
    if mode == AngleMode::Deg
        && let Some(deg) = exact_deg_mod_360(val)
    {
        match deg {
            0 | 180 => return Ok(CalcValue::Exact(Decimal::ZERO)),
            45 | 225 => return Ok(CalcValue::Exact(Decimal::ONE)),
            135 | 315 => return Ok(CalcValue::Exact(Decimal::NEGATIVE_ONE)),
            90 | 270 => {
                return Err(CalcError::DomainError(
                    "tan is undefined at 90° + 180°k".to_string(),
                ));
            }
            _ => {}
        }
    }
    let rad = to_radians_f64(val, mode)?;
    let cos = rad.cos();
    if cos.abs() < 1e-15 {
        return Err(CalcError::DomainError("tan is undefined here".to_string()));
    }
    checked_approx(clean_tiny_zero(rad.sin() / cos))
}

fn to_radians_f64(val: CalcValue, mode: AngleMode) -> Result<f64, CalcError> {
    let f = val.to_f64()?;
    Ok(match mode {
        AngleMode::Deg => f.to_radians(),
        AngleMode::Rad => f,
    })
}

fn from_rad_output(rad: f64, mode: AngleMode) -> CalcValue {
    let out = match mode {
        AngleMode::Deg => clean_tiny_zero(rad.to_degrees()),
        AngleMode::Rad => clean_tiny_zero(rad),
    };
    // Snap clean exact angles (e.g. `asin(0.5) = 30°`, `atan(1) = 45°`) back to Exact Decimal
    if mode == AngleMode::Deg {
        let rounded = out.round();
        if (out - rounded).abs() < 1e-12
            && let Some(d) = Decimal::from_i64(rounded as i64)
        {
            return CalcValue::Exact(d);
        }
    }
    CalcValue::Approx(out)
}

fn clean_tiny_zero(v: f64) -> f64 {
    if v.abs() < 1e-15 { 0.0 } else { v }
}

fn checked_approx(v: f64) -> Result<CalcValue, CalcError> {
    if v.is_nan() {
        return Err(CalcError::DomainError("result is undefined".to_string()));
    }
    if !v.is_finite() {
        return Err(CalcError::Overflow);
    }
    Ok(CalcValue::Approx(v))
}

fn format_decimal(d: Decimal) -> String {
    let norm = d.normalize();
    if norm.is_zero() {
        return "0".to_string();
    }
    norm.to_string()
}

fn format_f64(f: f64) -> Result<String, CalcError> {
    if f.is_nan() {
        return Err(CalcError::DomainError("result is undefined".to_string()));
    }
    if !f.is_finite() {
        return Err(CalcError::Overflow);
    }
    if f == 0.0 {
        return Ok("0".to_string());
    }
    let abs = f.abs();
    if !(1e-7..1e15).contains(&abs) {
        let s = format!("{f:.10e}");
        if let Some((mantissa, exp)) = s.split_once('e') {
            let trimmed = mantissa.trim_end_matches('0').trim_end_matches('.');
            return Ok(format!("{trimmed}e{exp}"));
        }
        return Ok(s);
    }
    // Format to 12 significant digits and strip floating-point noise
    let s = format!("{f:.12}");
    if s.contains('.') {
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        if trimmed == "-0" {
            return Ok("0".to_string());
        }
        Ok(trimmed.to_string())
    } else {
        Ok(s)
    }
}
