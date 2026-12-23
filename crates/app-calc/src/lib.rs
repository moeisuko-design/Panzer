//! Built-in exact arithmetic & scientific calculator:
//! - Lexer with implicit multiplication (`2pi`, `3sin(30)`, `2(3+4)`) and radix literals (`0xFF`, `0b1010`)
//! - Recursive Descent parser with `rust_decimal` exact base-10 math + `f64` overflow fallback
//! - Persistent `CalcSession` (`DEG`/`RAD`, `ans`, user variables, history)

pub mod eval;
pub mod lexer;
pub mod session;

pub use eval::{AngleMode, CalcValue, evaluate_expression};
pub use lexer::CalcError;
pub use session::{
    CalcEvalOutput, CalcHistoryEntry, CalcSession, CalcStateSnapshot, CalcVariable,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_decimal_arithmetic_avoids_float_drift() {
        let mut calc = CalcSession::new();
        let out = calc.evaluate("0.1 + 0.2").unwrap();
        assert_eq!(out.result, "0.3");
        assert!(!out.is_approx);

        let out = calc.evaluate("1.005 * 100").unwrap();
        assert_eq!(out.result, "100.5");
        assert!(!out.is_approx);
    }

    #[test]
    fn precedence_right_associative_power_and_unary_minus() {
        let mut calc = CalcSession::new();
        assert_eq!(calc.evaluate("2 + 3 * 4").unwrap().result, "14");
        assert_eq!(calc.evaluate("(2 + 3) * 4").unwrap().result, "20");
        assert_eq!(calc.evaluate("2 ^ 3 ^ 2").unwrap().result, "512");
        assert_eq!(calc.evaluate("-2 ^ 2").unwrap().result, "-4");
        assert_eq!(calc.evaluate("(-2) ^ 2").unwrap().result, "4");
        assert_eq!(calc.evaluate("2 ^ -3").unwrap().result, "0.125");
        assert_eq!(calc.evaluate("5!").unwrap().result, "120");
        assert_eq!(calc.evaluate("0!").unwrap().result, "1");
        assert_eq!(calc.evaluate("50%").unwrap().result, "0.5");
        assert_eq!(calc.evaluate("17 % 5").unwrap().result, "2");
    }

    #[test]
    fn implicit_multiplication_unicode_and_radix_literals() {
        let mut calc = CalcSession::new();
        assert_eq!(calc.evaluate("2(3 + 4)").unwrap().result, "14");
        assert_eq!(calc.evaluate("(2 + 3)(4 + 5)").unwrap().result, "45");
        assert_eq!(calc.evaluate("3 × 4 ÷ 2 − 1").unwrap().result, "5");
        assert_eq!(calc.evaluate("√81 + sqrt(16)").unwrap().result, "13");
        assert_eq!(calc.evaluate("2√9").unwrap().result, "6");
        assert_eq!(calc.evaluate("0xFF + 0b1010").unwrap().result, "265");
    }

    #[test]
    fn scientific_trig_deg_rad_and_exact_special_angles() {
        let mut calc = CalcSession::new(); // Default Deg
        let s30 = calc.evaluate("sin(30)").unwrap();
        assert_eq!(s30.result, "0.5");
        assert!(!s30.is_approx);

        assert_eq!(calc.evaluate("cos(90)").unwrap().result, "0");
        assert_eq!(calc.evaluate("tan(45)").unwrap().result, "1");
        assert_eq!(calc.evaluate("asin(0.5)").unwrap().result, "30");
        assert!(matches!(
            calc.evaluate("tan(90)"),
            Err(CalcError::DomainError(_))
        ));

        calc.set_angle_mode(AngleMode::Rad);
        let sin_pi_2 = calc.evaluate("sin(pi / 2)").unwrap();
        assert_eq!(sin_pi_2.result, "1");
    }

    #[test]
    fn large_values_fall_back_to_approx_f64_without_crashing() {
        let mut calc = CalcSession::new();
        let big = calc.evaluate("10 ^ 40").unwrap();
        assert!(big.is_approx);
        assert!(big.result.contains("e+40") || big.result.contains("e40"));

        let fact30 = calc.evaluate("30!").unwrap();
        assert!(fact30.is_approx);

        let fact27 = calc.evaluate("27!").unwrap();
        assert!(!fact27.is_approx);
        assert_eq!(fact27.result, "10888869450418352160768000000");
    }

    #[test]
    fn session_persists_ans_variables_history_and_serde_roundtrip() {
        let mut calc = CalcSession::new();
        assert_eq!(calc.evaluate("g = 9.81").unwrap().assigned_var.as_deref(), Some("g"));
        assert_eq!(calc.evaluate("m = 10").unwrap().assigned_var.as_deref(), Some("m"));
        assert_eq!(calc.evaluate("m * g").unwrap().result, "98.1");
        assert_eq!(calc.evaluate("ans + 1.9").unwrap().result, "100");
        assert_eq!(calc.evaluate("2m").unwrap().result, "20");
        assert_eq!(calc.evaluate("m(2 + 3)").unwrap().result, "50");

        let json = serde_json::to_string(&calc).unwrap();
        let mut restored: CalcSession = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.snapshot().history.len(), 6);
        assert_eq!(restored.evaluate("ans + g").unwrap().result, "59.81");

        assert!(restored.delete_variable("m"));
        assert!(matches!(
            restored.evaluate("m + 1"),
            Err(CalcError::UnknownIdentifier(_))
        ));
    }

    #[test]
    fn handles_errors_cleanly() {
        let mut calc = CalcSession::new();
        assert!(matches!(calc.evaluate("1 / 0"), Err(CalcError::DivisionByZero)));
        assert!(matches!(calc.evaluate("sqrt(-4)"), Err(CalcError::DomainError(_))));
        assert!(matches!(calc.evaluate("ln(0)"), Err(CalcError::DomainError(_))));
        assert!(matches!(calc.evaluate("(1 + 2"), Err(CalcError::MissingRightParen)));
        assert!(matches!(calc.evaluate("pi = 3"), Err(CalcError::ReservedIdentifier(_))));
    }
}
