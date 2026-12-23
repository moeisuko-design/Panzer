//! Lightweight AI Agent & multi-provider tool-calling client (`reqwest`).
//! Supports Local AI (Ollama & OpenAI-compatible servers), OpenAI, Gemini, and Claude.

pub mod client;
pub mod tools;
pub mod types;

pub use client::AiClient;
pub use tools::{claude_tools_json, gemini_tools_json, openai_tools_json, parse_tool_call};
pub use types::{
    AiChatMessage, AiConfig, AiError, AiProvider, AiResult, AiStatusSnapshot, AiTestResult,
    WorkBoardContext, WorkCardBrief, WorkToolAction, mask_api_key,
};

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::client::{
        build_claude_payload, build_gemini_payload, build_ollama_payload, build_openai_payload,
        parse_claude_response, parse_gemini_response, parse_ollama_response, parse_openai_response,
    };

    use super::*;

    #[test]
    fn parses_ollama_tool_calls_for_post_it_and_checklist() {
        let resp = json!({
            "message": {
                "role": "assistant",
                "content": "Created your physics notes!",
                "tool_calls": [
                    {
                        "function": {
                            "name": "create_post_it",
                            "arguments": {
                                "title": "Newton's Second Law",
                                "body": "F = m * a",
                                "color": "#fef08a"
                            }
                        }
                    },
                    {
                        "function": {
                            "name": "create_checklist",
                            "arguments": {
                                "title": "Exam Prep",
                                "items": ["Review chapters 1-3", "Solve problem set"]
                            }
                        }
                    }
                ]
            }
        });

        let (reply, actions) = parse_ollama_response(&resp).expect("parse ollama");
        assert_eq!(reply, "Created your physics notes!");
        assert_eq!(actions.len(), 2);
        assert_eq!(
            actions[0],
            WorkToolAction::CreatePostIt {
                title: "Newton's Second Law".into(),
                body: "F = m * a".into(),
                color: Some("#fef08a".into()),
            }
        );
        assert_eq!(
            actions[1],
            WorkToolAction::CreateChecklist {
                title: "Exam Prep".into(),
                items: vec!["Review chapters 1-3".into(), "Solve problem set".into()],
            }
        );
    }

    #[test]
    fn parses_openai_json_string_tool_arguments_and_table_normalization() {
        let resp = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "create_table",
                            "arguments": "{\"title\":\"Sorting\",\"headers\":[\"Algo\",\"Big-O\"],\"rows\":[[\"Merge\",\"O(n log n)\"],[\"Quick\"]]}"
                        }
                    }]
                }
            }]
        });

        let (reply, actions) = parse_openai_response(&resp).expect("parse openai");
        assert!(reply.is_empty());
        assert_eq!(
            actions,
            vec![WorkToolAction::CreateTable {
                title: "Sorting".into(),
                headers: vec!["Algo".into(), "Big-O".into()],
                rows: vec![
                    vec!["Merge".into(), "O(n log n)".into()],
                    vec!["Quick".into(), String::new()],
                ],
            }]
        );
    }

    #[test]
    fn parses_gemini_function_call_and_text_parts() {
        let resp = json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "text": "Linked both concepts." },
                        {
                            "functionCall": {
                                "name": "connect_cards",
                                "args": { "from": "1", "to": "Newton's Second Law" }
                            }
                        }
                    ]
                }
            }]
        });

        let (reply, actions) = parse_gemini_response(&resp).expect("parse gemini");
        assert_eq!(reply, "Linked both concepts.");
        assert_eq!(
            actions,
            vec![WorkToolAction::ConnectCards {
                from: "1".into(),
                to: "Newton's Second Law".into(),
            }]
        );
    }

    #[test]
    fn parses_claude_tool_use_and_builds_valid_provider_payloads() {
        let resp = json!({
            "content": [
                { "type": "text", "text": "Added Rust reference." },
                {
                    "type": "tool_use",
                    "id": "toolu_1",
                    "name": "create_link",
                    "input": {
                        "title": "The Rust Book",
                        "url": "https://doc.rust-lang.org/book/",
                        "description": "Official guide"
                    }
                }
            ]
        });

        let (reply, actions) = parse_claude_response(&resp).expect("parse claude");
        assert_eq!(reply, "Added Rust reference.");
        assert_eq!(
            actions,
            vec![WorkToolAction::CreateLink {
                title: "The Rust Book".into(),
                url: "https://doc.rust-lang.org/book/".into(),
                description: Some("Official guide".into()),
            }]
        );

        let hist = [AiChatMessage {
            role: "user".into(),
            content: "hello".into(),
        }];
        assert!(build_ollama_payload("llama3.2", "sys", &hist, true)["tools"].is_array());
        assert!(build_openai_payload("gpt-4o-mini", "sys", &hist, true)["tools"].is_array());
        assert!(build_gemini_payload("sys", &hist, true)["tools"].is_array());
        assert!(build_claude_payload("claude-3-5-sonnet-latest", "sys", &hist, true)["tools"].is_array());
    }

    #[test]
    fn masks_api_keys_safely_and_formats_board_context() {
        assert_eq!(mask_api_key(""), None);
        assert_eq!(mask_api_key("short"), Some("••••••••".into()));
        assert_eq!(mask_api_key("sk-1234567890abcd"), Some("sk-...abcd".into()));

        let ctx = WorkBoardContext {
            title: "Physics".into(),
            cards: vec![WorkCardBrief {
                id: "1".into(),
                kind: "post_it".into(),
                title: "Kinematics".into(),
                preview: "v = u + at".into(),
            }],
            connector_count: 0,
        };
        let prompt = ctx.to_prompt_block();
        assert!(prompt.contains("Physics"));
        assert!(prompt.contains("[id:1] (post_it) Kinematics: v = u + at"));
    }
}
