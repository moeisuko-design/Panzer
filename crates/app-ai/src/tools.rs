use serde_json::{Value, json};

use crate::types::WorkToolAction;

struct ToolSpec {
    name: &'static str,
    description: &'static str,
    parameters: Value,
}

fn work_tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "create_post_it",
            description: "Create a Post-it note card on the .work study board with a title, body text, and optional hex color.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short heading for the Post-it card" },
                    "body": { "type": "string", "description": "Main study note content (supports multiple lines)" },
                    "color": { "type": "string", "description": "Optional hex background color such as #18181b, #f5f5dc, #fef08a, #dcfce7, or #e0f2fe" }
                },
                "required": ["title", "body"]
            }),
        },
        ToolSpec {
            name: "create_checklist",
            description: "Create a Checklist card on the .work board for study tasks, revision steps, or action items.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Checklist title" },
                    "items": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Ordered list of checklist items"
                    }
                },
                "required": ["title", "items"]
            }),
        },
        ToolSpec {
            name: "create_table",
            description: "Create a structured Table card on the .work board for comparisons, formulas, vocabulary, or timelines.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Table title" },
                    "headers": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Column header names"
                    },
                    "rows": {
                        "type": "array",
                        "items": {
                            "type": "array",
                            "items": { "type": "string" }
                        },
                        "description": "Table rows matching the column headers"
                    }
                },
                "required": ["title", "headers", "rows"]
            }),
        },
        ToolSpec {
            name: "create_link",
            description: "Create a clickable reference Link card on the .work board.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short link title" },
                    "url": { "type": "string", "description": "Full https:// URL" },
                    "description": { "type": "string", "description": "Optional short description" }
                },
                "required": ["title", "url"]
            }),
        },
        ToolSpec {
            name: "connect_cards",
            description: "Draw a directional connector arrow between two cards on the .work board, identified by exact card title or numeric id.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "from": { "type": "string", "description": "Source card title or numeric id" },
                    "to": { "type": "string", "description": "Target card title or numeric id" }
                },
                "required": ["from", "to"]
            }),
        },
    ]
}

/// OpenAI & Ollama `/api/chat` tool schema format.
pub fn openai_tools_json() -> Value {
    let tools: Vec<Value> = work_tool_specs()
        .into_iter()
        .map(|s| {
            json!({
                "type": "function",
                "function": {
                    "name": s.name,
                    "description": s.description,
                    "parameters": s.parameters,
                }
            })
        })
        .collect();
    Value::Array(tools)
}

/// Gemini `tools` (`functionDeclarations`) schema format.
pub fn gemini_tools_json() -> Value {
    let decls: Vec<Value> = work_tool_specs()
        .into_iter()
        .map(|s| {
            json!({
                "name": s.name,
                "description": s.description,
                "parameters": s.parameters,
            })
        })
        .collect();
    json!([{ "functionDeclarations": decls }])
}

/// Anthropic Claude `tools` (`input_schema`) format.
pub fn claude_tools_json() -> Value {
    let tools: Vec<Value> = work_tool_specs()
        .into_iter()
        .map(|s| {
            json!({
                "name": s.name,
                "description": s.description,
                "input_schema": s.parameters,
            })
        })
        .collect();
    Value::Array(tools)
}

/// Parses a provider tool call (`name` + JSON object or JSON-encoded string arguments)
/// into a validated `WorkToolAction`.
pub fn parse_tool_call(name: &str, raw_args: &Value) -> Option<WorkToolAction> {
    let parsed_storage;
    let args = if let Some(s) = raw_args.as_str() {
        parsed_storage = serde_json::from_str::<Value>(s).ok()?;
        &parsed_storage
    } else {
        raw_args
    };

    match name.trim() {
        "create_post_it" => {
            let title = str_field(args, "title").unwrap_or_else(|| "AI Note".to_string());
            let body = str_field(args, "body").unwrap_or_default();
            let color = str_field(args, "color").filter(|c| is_valid_hex_color(c));
            Some(WorkToolAction::CreatePostIt { title, body, color })
        }
        "create_checklist" => {
            let title = str_field(args, "title").unwrap_or_else(|| "Checklist".to_string());
            let items: Vec<String> = args
                .get("items")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::trim))
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if items.is_empty() {
                return None;
            }
            Some(WorkToolAction::CreateChecklist { title, items })
        }
        "create_table" => {
            let title = str_field(args, "title").unwrap_or_else(|| "Table".to_string());
            let headers: Vec<String> = args
                .get("headers")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::trim))
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if headers.is_empty() {
                return None;
            }
            let col_count = headers.len();
            let rows: Vec<Vec<String>> = args
                .get("rows")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_array)
                        .map(|r| {
                            let mut cells: Vec<String> = r
                                .iter()
                                .take(col_count)
                                .map(value_to_cell_string)
                                .collect();
                            cells.resize(col_count, String::new());
                            cells
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(WorkToolAction::CreateTable {
                title,
                headers,
                rows,
            })
        }
        "create_link" => {
            let url = str_field(args, "url")?;
            let title = str_field(args, "title").unwrap_or_else(|| url.clone());
            let description = str_field(args, "description");
            Some(WorkToolAction::CreateLink {
                title,
                url,
                description,
            })
        }
        "connect_cards" => {
            let from = str_or_num_field(args, "from")?;
            let to = str_or_num_field(args, "to")?;
            Some(WorkToolAction::ConnectCards { from, to })
        }
        _ => None,
    }
}

fn str_field(obj: &Value, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn str_or_num_field(obj: &Value, key: &str) -> Option<String> {
    let val = obj.get(key)?;
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_string());
    }
    if let Some(n) = val.as_u64() {
        return Some(n.to_string());
    }
    None
}

fn value_to_cell_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn is_valid_hex_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}
