use serde::{Deserialize, Serialize};

/// Top-level modules managed by the Meitnerium shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleId {
    Dashboard,
    Browser,
    NoteWork,
    Chess,
}

impl ModuleId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::Browser => "browser",
            Self::NoteWork => "note_work",
            Self::Chess => "chess",
        }
    }

    pub fn display_title(self) -> &'static str {
        match self {
            Self::Dashboard => "Meitnerium",
            Self::Browser => "Meitnerium — Browser",
            Self::NoteWork => "Meitnerium — Workspace",
            Self::Chess => "Meitnerium — Chess",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Note,
    Work,
}

impl FileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Work => "work",
        }
    }

    pub fn from_db(value: &str) -> Option<Self> {
        match value {
            "note" => Some(Self::Note),
            "work" => Some(Self::Work),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFile {
    pub id: i64,
    pub path: String,
    pub title: String,
    pub kind: FileKind,
    pub last_opened_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub folder: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visited_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub adblock_enabled: bool,
    pub phishing_protection_enabled: bool,
    pub study_focus_enabled: bool,
    pub tools_enabled: bool,
    pub tool_calculator_enabled: bool,
    pub tool_popout_enabled: bool,
    pub tool_timer_enabled: bool,
    pub tool_translate_enabled: bool,
    pub tool_vanishing_pen_enabled: bool,
    pub developer_tools_enabled: bool,
    pub show_fps: bool,
    pub default_search_engine: String,
    pub ai_provider: String,
    pub ai_endpoint: String,
    pub ai_model: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            adblock_enabled: true,
            phishing_protection_enabled: true,
            study_focus_enabled: false,
            tools_enabled: true,
            tool_calculator_enabled: true,
            tool_popout_enabled: true,
            tool_timer_enabled: true,
            tool_translate_enabled: true,
            tool_vanishing_pen_enabled: true,
            developer_tools_enabled: true,
            show_fps: false,
            default_search_engine: "duckduckgo".to_string(),
            ai_provider: "ollama".to_string(),
            ai_endpoint: "http://127.0.0.1:11434".to_string(),
            ai_model: "llama3.2".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleUsage {
    pub module: ModuleId,
    pub window_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DashboardSnapshot {
    pub recent_files: Vec<RecentFile>,
    pub bookmarks: Vec<Bookmark>,
    pub settings: AppSettings,
    pub active_modules: Vec<ModuleUsage>,
}
