use thiserror::Error; //Engine ของ Sci เครื่องคิดเลข

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CalcError { //Error Section
    #[error("empty expression")]
    EmptyExpression,
    #[error("unexpected character '{ch}' at position {pos}")]
    UnexpectedChar { ch: char, pos: usize },
    #[error("invalid number literal '{literal}'")]
    InvalidNumber { literal: String },
    #[error("unexpected token: {0}")]
    UnexpectedToken(String),
    #[error("missing closing parenthesis ')'")]
    MissingRightParen,
    #[error("division by zero")]
    DivisionByZero,
    #[error("unknown identifier '{0}'")]
    UnknownIdentifier(String),
    #[error("unknown function '{0}'")]
    UnknownFunction(String),
    #[error("function '{name}' expects {expected} argument(s), got {got}")]
    WrongArity {
        name: String,
        expected: String,
        got: usize,
    },
    #[error("cannot assign to reserved name '{0}'")]
    ReservedIdentifier(String),
    #[error("math domain error: {0}")]
    DomainError(String),
    #[error("numeric overflow")]
    Overflow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Number(String),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Bang,
    Equals,
    Comma,
    LParen,
    RParen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub pos: usize,
}

//ย่อยเครื่องหมายคูณในสมการอย่าง `2pi`, `2(3+4)`, `(1+2)(3+4)`, `3sin(30)`
/// Tokenizes a mathematical expression and inserts implicit multiplication (`*`)
/// where standard scientific calculators expect it (e.g. `2pi`, `2(3+4)`, `(1+2)(3+4)`, `3sin(30)`).
pub fn tokenize(input: &str) -> Result<Vec<Token>, CalcError> {
    let raw = lex_raw(input)?;
    if raw.is_empty() {
        return Err(CalcError::EmptyExpression);
    }
    Ok(insert_implicit_mul(raw))
}

fn lex_raw(input: &str) -> Result<Vec<Token>, CalcError> {
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < chars.len() {
        let (pos, ch) = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }

        match ch {
            '+' => {
                tokens.push(Token {
                    kind: TokenKind::Plus,
                    pos,
                });
                i += 1;
            }
            '-' | '−' => {
                tokens.push(Token {
                    kind: TokenKind::Minus,
                    pos,
                });
                i += 1;
            }
            '*' | '×' | '·' => {
                tokens.push(Token {
                    kind: TokenKind::Star,
                    pos,
                });
                i += 1;
            }
            '/' | '÷' => {
                tokens.push(Token {
                    kind: TokenKind::Slash,
                    pos,
                });
                i += 1;
            }
            '%' => {
                tokens.push(Token {
                    kind: TokenKind::Percent,
                    pos,
                });
                i += 1;
            }
            '^' => {
                tokens.push(Token {
                    kind: TokenKind::Caret,
                    pos,
                });
                i += 1;
            }
            '!' => {
                tokens.push(Token {
                    kind: TokenKind::Bang,
                    pos,
                });
                i += 1;
            }
            '=' => {
                tokens.push(Token {
                    kind: TokenKind::Equals,
                    pos,
                });
                i += 1;
            }
            ',' => {
                tokens.push(Token {
                    kind: TokenKind::Comma,
                    pos,
                });
                i += 1;
            }
            '(' => {
                tokens.push(Token {
                    kind: TokenKind::LParen,
                    pos,
                });
                i += 1;
            }
            ')' => {
                tokens.push(Token {
                    kind: TokenKind::RParen,
                    pos,
                });
                i += 1;
            }
            'π' => {
                tokens.push(Token {
                    kind: TokenKind::Ident("pi".to_string()),
                    pos,
                });
                i += 1;
            }
            '√' => {
                //จัดการรูทถ้าตามด้วยวงเล็บ
                // Treat `√x` or `√(x)` cleanly as `sqrt(...)` if followed by `(` or emit `sqrt`
                tokens.push(Token {
                    kind: TokenKind::Ident("sqrt".to_string()),
                    pos,
                });
                i += 1;
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = i;
                //ตรวจตัวหน้า
                // Check radix prefix: 0x..., 0b..., 0o...
                if c == '0'
                    && i + 1 < chars.len()
                    && matches!(chars[i + 1].1, 'x' | 'X' | 'b' | 'B' | 'o' | 'O')
                {
                    let radix_ch = chars[i + 1].1;
                    i += 2;
                    while i < chars.len() {
                        let d = chars[i].1;
                        let valid = match radix_ch {
                            'x' | 'X' => d.is_ascii_hexdigit() || d == '_',
                            'b' | 'B' => d == '0' || d == '1' || d == '_',
                            'o' | 'O' => ('0'..='7').contains(&d) || d == '_',
                            _ => false,
                        };
                        if valid {
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    let end = if i < chars.len() {
                        chars[i].0
                    } else {
                        input.len()
                    };
                    tokens.push(Token {
                        kind: TokenKind::Number(input[pos..end].to_string()),
                        pos,
                    });
                    continue;
                }

                let mut seen_dot = false;
                while i < chars.len() {
                    let cur = chars[i].1;
                    if cur.is_ascii_digit() || cur == '_' {
                        i += 1;
                    } else if cur == '.' && !seen_dot {
                        seen_dot = true;
                        i += 1;
                    } else {
                        break;
                    }
                }
                //ตัว e ของ Euler และถ้าตามด้วย + -
                // Optional scientific exponent: e.g. `1e-5`, `2.5E+3`
                // Only consume `e`/`E` when followed by digits (or sign + digits),
                // so `2e` stays `2 * e` (Euler's constant).
                if i < chars.len() && matches!(chars[i].1, 'e' | 'E') {
                    let mut exp_i = i + 1;
                    if exp_i < chars.len() && matches!(chars[exp_i].1, '+' | '-') {
                        exp_i += 1;
                    }
                    if exp_i < chars.len() && chars[exp_i].1.is_ascii_digit() {
                        i = exp_i;
                        while i < chars.len() && (chars[i].1.is_ascii_digit() || chars[i].1 == '_')
                        {
                            i += 1;
                        }
                    }
                }

                let end = if i < chars.len() {
                    chars[i].0
                } else {
                    input.len()
                };
                let lit = &input[chars[start].0..end];
                if lit == "." {
                    return Err(CalcError::InvalidNumber {
                        literal: lit.to_string(),
                    });
                }
                tokens.push(Token {
                    kind: TokenKind::Number(lit.to_string()),
                    pos,
                });
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = pos;
                i += 1;
                while i < chars.len()
                    && (chars[i].1.is_ascii_alphanumeric() || chars[i].1 == '_')
                {
                    i += 1;
                }
                let end = if i < chars.len() {
                    chars[i].0
                } else {
                    input.len()
                };
                tokens.push(Token {
                    kind: TokenKind::Ident(input[start..end].to_string()),
                    pos,
                });
            }
            other => {
                return Err(CalcError::UnexpectedChar { ch: other, pos });
            }
        }
    }

    Ok(tokens)
}

//แทรกการคูณ
//จะลูปดูTokenในสมการ

fn insert_implicit_mul(raw: Vec<Token>) -> Vec<Token> {
    //สร้าง Vec มา 4 ช่องเพื่อลดการจองความจํา
    //created 4 Vec for Rust to reallocation when insert
    let mut out: Vec<Token> = Vec::with_capacity(raw.len() + 4);
    for (idx, tok) in raw.iter().enumerate() {
        if let Some(prev) = out.last() {
            let needs_mul = match (&prev.kind, &tok.kind) {
                // `2pi`, `2(3)`, `(1+2)(3+4)`, `(1+2)x`, `5!2`, `5!(3)`, `5!x`
                (
                    TokenKind::Number(_) | TokenKind::RParen | TokenKind::Bang,
                    TokenKind::Ident(_) | TokenKind::LParen | TokenKind::Number(_),
                ) => true,
                // `x(2 + 3)` -> `x * (2 + 3)` for variables/constants, while keeping built-in functions `sin(30)` intact
                (TokenKind::Ident(name), TokenKind::LParen) => !is_builtin_function(name),
                // `x 2` -> `x * 2`, but keep `√81` / `sqrt 81` as prefix square root
                (TokenKind::Ident(name), TokenKind::Number(_)) => {
                    !name.eq_ignore_ascii_case("sqrt")
                }
                _ => false,//ไม่เข้าเงื่อนไขใดๆ
            };

            //กัน ident เป็นการคูณ
            // Avoid turning `ident = ...` into multiplication
            let is_assign_lhs = idx == 1 && matches!(tok.kind, TokenKind::Equals);
            if needs_mul && !is_assign_lhs {
                out.push(Token {
                    kind: TokenKind::Star,
                    pos: tok.pos,
                });
            }
        }
        out.push(tok.clone());
    }
    out
}

//ค่าคงที่
pub fn is_constant_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "pi" | "e" | "tau" | "ans"
    )
}

pub fn is_builtin_function(name: &str) -> bool {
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
            | "deg"
            | "rad"
            | "pow"
            | "min"
            | "max"
    )
}
