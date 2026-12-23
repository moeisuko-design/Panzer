use app_core::AppSettings;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("API key is required for {0} — set it in Dashboard Settings")]
    MissingApiKey(String),
    #[error("invalid AI endpoint URL: {0}")]
    InvalidEndpoint(String),
    #[error("network request failed: {0}")]
    Http(String),
    #[error("{provider} returned HTTP {status}: {message}")]
    ProviderError {
        provider: String,
        status: u16,
        message: String,
    },
    #[error("failed to parse AI response: {0}")]
    ParseError(String),
}

pub type AiResult<T> = Result<T, AiError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiProvider {
    Ollama,
    OpenAi,
    Gemini,
    Claude,
}

impl AiProvider {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" | "openai_compatible" | "chatgpt" => Self::OpenAi,
            "gemini" | "google" => Self::Gemini,
            "claude" | "anthropic" => Self::Claude,
            _ => Self::Ollama,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::OpenAi => "openai",
            Self::Gemini => "gemini",
            Self::Claude => "claude",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama (Local)",
            Self::OpenAi => "OpenAI",
            Self::Gemini => "Gemini",
            Self::Claude => "Claude",
        }
    }

    pub fn default_endpoint(self) -> &'static str {
        match self {
            Self::Ollama => "http://127.0.0.1:11434",
            Self::OpenAi => "https://api.openai.com/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com",
            Self::Claude => "https://api.anthropic.com",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::Ollama => "llama3.2",
            Self::OpenAi => "gpt-4o-mini",
            Self::Gemini => "gemini-2.5-flash",
            Self::Claude => "claude-3-5-sonnet-latest",
        }
    }

    pub fn requires_api_key(self) -> bool {
        !matches!(self, Self::Ollama)
    }
}

#[derive(Debug, Clone)]
pub struct AiConfig {
    pub provider: AiProvider,
    pub endpoint: String,
    pub model: String,
    pub api_key: Option<String>,
}

impl AiConfig {
    pub fn from_settings(settings: &AppSettings, api_key: Option<String>) -> Self {
        let provider = AiProvider::from_str_lossy(&settings.ai_provider);
        let endpoint = if settings.ai_endpoint.trim().is_empty() {
            provider.default_endpoint().to_string()
        } else {
            settings.ai_endpoint.trim().trim_end_matches('/').to_string()
        };
        let model = if settings.ai_model.trim().is_empty() {
            provider.default_model().to_string()
        } else {
            settings.ai_model.trim().to_string()
        };
        let clean_key = api_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty());
        Self {
            provider,
            endpoint,
            model,
            api_key: clean_key,
        }
    }

    pub fn require_api_key(&self) -> AiResult<&str> {
        self.api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| AiError::MissingApiKey(self.provider.display_name().to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiChatMessage {
    /// `"user"` or `"assistant"`
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkCardBrief {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkBoardContext {
    pub title: String,
    pub cards: Vec<WorkCardBrief>,
    pub connector_count: usize,
}

impl WorkBoardContext {
    pub fn to_prompt_block(&self) -> String {
        if self.cards.is_empty() {
            return format!(
                "Active .work board: \"{}\" (currently empty, 0 cards).",
                self.title
            );
        }
        let mut out = format!(
            "Active .work board: \"{}\" ({} visible cards, {} connectors):\n",
            self.title,
            self.cards.len(),
            self.connector_count
        );
        for card in self.cards.iter().take(40) {
            if card.preview.is_empty() {
                out.push_str(&format!("- [id:{}] ({}) {}\n", card.id, card.kind, card.title));
            } else {
                out.push_str(&format!(
                    "- [id:{}] ({}) {}: {}\n",
                    card.id, card.kind, card.title, card.preview
                ));
            }
        }
        out
    }
}

/// Structured tool actions that the AI Agent can invoke directly onto the active `.work` board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum WorkToolAction {
    CreatePostIt {
        title: String,
        body: String,
        #[serde(default)]
        color: Option<String>,
    },
    CreateChecklist {
        title: String,
        items: Vec<String>,
    },
    CreateTable {
        title: String,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    CreateLink {
        title: String,
        url: String,
        #[serde(default)]
        description: Option<String>,
    },
    ConnectCards {
        from: String,
        to: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiStatusSnapshot {
    pub provider: String,
    pub endpoint: String,
    pub model: String,
    pub has_api_key: bool,
    pub api_key_hint: Option<String>,
    pub requires_api_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiTestResult {
    pub ok: bool,
    pub message: String,
    pub models: Vec<String>,
}

/// Returns a safe masked hint (e.g., `sk-...9a2f`) without revealing secret characters.
pub fn mask_api_key(key: &str) -> Option<String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return None;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return Some("••••••••".to_string());
    }
    let prefix: String = chars[..3].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    Some(format!("{prefix}...{suffix}"))
}
