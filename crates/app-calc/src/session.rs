use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::eval::{AngleMode, CalcValue, evaluate_expression};
use crate::lexer::CalcError;

const MAX_HISTORY_ENTRIES: usize = 50;
const MAX_VARIABLES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcHistoryEntry {
    pub id: u64,
    pub expression: String,
    pub result: String,
    pub is_approx: bool,
    pub angle_mode: AngleMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcVariable {
    pub name: String,
    pub value: String,
    pub is_approx: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcStateSnapshot {
    pub angle_mode: AngleMode,
    pub expression: String,
    pub last_result: String,
    pub last_is_approx: bool,
    pub history: Vec<CalcHistoryEntry>,
    pub variables: Vec<CalcVariable>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcEvalOutput {
    pub result: String,
    pub is_approx: bool,
    pub assigned_var: Option<String>,
    pub state: CalcStateSnapshot,
}

/// Persistent calculator state shared across modules (Browser / Note & Work / Popup)
/// and serialized to SQLite so formulas, `ans`, variables, and history survive switching
/// modules or closing/reopening the calculator popup.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CalcSession {
    angle_mode: AngleMode,
    expression: String,
    last_result: String,
    last_is_approx: bool,
    ans_raw: Option<String>,
    variables_raw: BTreeMap<String, String>,
    history: Vec<CalcHistoryEntry>,
    next_entry_id: u64,
}

impl Default for CalcSession {
    fn default() -> Self {
        Self {
            angle_mode: AngleMode::Deg,
            expression: String::new(),
            last_result: String::new(),
            last_is_approx: false,
            ans_raw: None,
            variables_raw: BTreeMap::new(),
            history: Vec::new(),
            next_entry_id: 1,
        }
    }
}

impl CalcSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_angle_mode(&mut self, mode: AngleMode) {
        self.angle_mode = mode;
    }

    pub fn set_expression(&mut self, expr: String) {
        self.expression = expr;
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
    }

    pub fn clear_variables(&mut self) {
        self.variables_raw.clear();
    }

    pub fn delete_variable(&mut self, name: &str) -> bool {
        self.variables_raw.remove(name).is_some()
    }

    pub fn evaluate(&mut self, raw_input: &str) -> Result<CalcEvalOutput, CalcError> {
        let trimmed = raw_input.trim();
        let ans = self
            .ans_raw
            .as_deref()
            .and_then(CalcValue::from_storage_string);
        let vars: BTreeMap<String, CalcValue> = self
            .variables_raw
            .iter()
            .filter_map(|(k, v)| CalcValue::from_storage_string(v).map(|cv| (k.clone(), cv)))
            .collect();

        let outcome = evaluate_expression(trimmed, self.angle_mode, ans, &vars)?;
        let formatted = outcome.value.format_display()?;
        let storage = outcome.value.to_storage_string()?;
        let is_approx = outcome.value.is_approx();

        self.expression = trimmed.to_string();
        self.last_result = formatted.clone();
        self.last_is_approx = is_approx;
        self.ans_raw = Some(storage.clone());

        if let Some(ref var_name) = outcome.assigned_var {
            if self.variables_raw.len() >= MAX_VARIABLES
                && !self.variables_raw.contains_key(var_name)
                && let Some(first_key) = self.variables_raw.keys().next().cloned()
            {
                self.variables_raw.remove(&first_key);
            }
            self.variables_raw.insert(var_name.clone(), storage);
        }

        let entry_id = self.next_entry_id;
        self.next_entry_id += 1;
        self.history.insert(
            0,
            CalcHistoryEntry {
                id: entry_id,
                expression: trimmed.to_string(),
                result: formatted.clone(),
                is_approx,
                angle_mode: self.angle_mode,
            },
        );
        if self.history.len() > MAX_HISTORY_ENTRIES {
            self.history.truncate(MAX_HISTORY_ENTRIES);
        }

        Ok(CalcEvalOutput {
            result: formatted,
            is_approx,
            assigned_var: outcome.assigned_var,
            state: self.snapshot(),
        })
    }

    pub fn snapshot(&self) -> CalcStateSnapshot {
        let variables = self
            .variables_raw
            .iter()
            .filter_map(|(name, raw)| {
                let cv = CalcValue::from_storage_string(raw)?;
                let value = cv.format_display().ok()?;
                Some(CalcVariable {
                    name: name.clone(),
                    value,
                    is_approx: cv.is_approx(),
                })
            })
            .collect();

        CalcStateSnapshot {
            angle_mode: self.angle_mode,
            expression: self.expression.clone(),
            last_result: self.last_result.clone(),
            last_is_approx: self.last_is_approx,
            history: self.history.clone(),
            variables,
        }
    }
}
