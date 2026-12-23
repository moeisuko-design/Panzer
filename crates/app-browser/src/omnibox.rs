use std::net::Ipv4Addr;

use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchEngine {
    DuckDuckGo,
    Google,
}

impl SearchEngine {
    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "google" => Self::Google,
            _ => Self::DuckDuckGo,
        }
    }

    pub fn search_url(self, query: &str) -> String {
        let base = match self {
            Self::DuckDuckGo => "https://duckduckgo.com/",
            Self::Google => "https://www.google.com/search",
        };
        let mut url = Url::parse(base).expect("static search engine URL is valid");
        url.query_pairs_mut().append_pair("q", query);
        url.into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OmniboxTarget {
    Navigate { url: String },
    Search { url: String, query: String },
}

impl OmniboxTarget {
    pub fn url(&self) -> &str {
        match self {
            Self::Navigate { url } | Self::Search { url, .. } => url,
        }
    }
}

/// Distinguishes direct URLs (including bare domains & localhost) from search queries.
pub fn resolve_omnibox(raw: &str, engine: SearchEngine) -> OmniboxTarget {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return OmniboxTarget::Navigate {
            url: "about:blank".to_string(),
        };
    }

    // Explicit scheme (http://, https://, file://, about:)
    if has_explicit_scheme(trimmed)
        && !trimmed.contains(char::is_whitespace)
        && let Ok(parsed) = Url::parse(trimmed)
    {
        return OmniboxTarget::Navigate { url: parsed.into() };
    }

    // Any whitespace guarantees a search query
    if trimmed.contains(char::is_whitespace) {
        return OmniboxTarget::Search {
            url: engine.search_url(trimmed),
            query: trimmed.to_string(),
        };
    }

    // Local development hosts (localhost, 127.0.0.1, [::1]) default to http://
    if is_local_host(trimmed) {
        let candidate = format!("http://{trimmed}");
        if let Ok(parsed) = Url::parse(&candidate) {
            return OmniboxTarget::Navigate { url: parsed.into() };
        }
    }

    // Bare domain like "rust-lang.org" or "docs.rs/tauri"
    if looks_like_domain(trimmed) {
        let candidate = format!("https://{trimmed}");
        if let Ok(parsed) = Url::parse(&candidate)
            && parsed.host_str().is_some()
        {
            return OmniboxTarget::Navigate { url: parsed.into() };
        }
    }

    OmniboxTarget::Search {
        url: engine.search_url(trimmed),
        query: trimmed.to_string(),
    }
}

fn has_explicit_scheme(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("about:")
        || lower.starts_with("file://")
}

fn split_authority(input: &str) -> &str {
    input.split(['/', '?', '#']).next().unwrap_or(input)
}

fn is_local_host(input: &str) -> bool {
    let authority = split_authority(input);
    if authority.starts_with("[::1]") {
        return true;
    }
    let host_only = authority.split(':').next().unwrap_or(authority);
    host_only.eq_ignore_ascii_case("localhost") || host_only.parse::<Ipv4Addr>().is_ok()
}

fn looks_like_domain(input: &str) -> bool {
    let authority = split_authority(input);
    let host = authority.split(':').next().unwrap_or(authority);
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || !host.contains('.') {
        return false;
    }
    let Some(tld) = host.rsplit('.').next() else {
        return false;
    };
    let valid_tld = tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic());
    let valid_chars = host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    valid_tld && valid_chars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_bare_domain_and_explicit_url() {
        assert_eq!(
            resolve_omnibox("rust-lang.org", SearchEngine::DuckDuckGo),
            OmniboxTarget::Navigate {
                url: "https://rust-lang.org/".to_string()
            }
        );

        assert_eq!(
            resolve_omnibox("https://docs.rs/adblock", SearchEngine::Google),
            OmniboxTarget::Navigate {
                url: "https://docs.rs/adblock".to_string()
            }
        );

        assert_eq!(
            resolve_omnibox("localhost:1420/test", SearchEngine::DuckDuckGo),
            OmniboxTarget::Navigate {
                url: "http://localhost:1420/test".to_string()
            }
        );
    }

    #[test]
    fn resolves_search_queries_with_encoding() {
        let target = resolve_omnibox("rust ownership & borrowing", SearchEngine::DuckDuckGo);
        match target {
            OmniboxTarget::Search { url, query } => {
                assert_eq!(query, "rust ownership & borrowing");
                assert!(url.starts_with("https://duckduckgo.com/?q="));
                assert!(url.contains("rust+ownership+%26+borrowing"));
            }
            other => panic!("expected Search, got {other:?}"),
        }

        let single_word = resolve_omnibox("meitnerium", SearchEngine::Google);
        match single_word {
            OmniboxTarget::Search { url, .. } => {
                assert_eq!(url, "https://www.google.com/search?q=meitnerium");
            }
            other => panic!("expected Search, got {other:?}"),
        }
    }

    #[test]
    fn resolves_domain_queries_fragments_and_ipv4_without_breaking_decimals() {
        assert_eq!(
            resolve_omnibox("rust-lang.org?q=1", SearchEngine::DuckDuckGo),
            OmniboxTarget::Navigate {
                url: "https://rust-lang.org/?q=1".to_string()
            }
        );
        assert_eq!(
            resolve_omnibox("docs.rs#section", SearchEngine::DuckDuckGo),
            OmniboxTarget::Navigate {
                url: "https://docs.rs/#section".to_string()
            }
        );
        assert_eq!(
            resolve_omnibox("192.168.1.1:8080/status", SearchEngine::DuckDuckGo),
            OmniboxTarget::Navigate {
                url: "http://192.168.1.1:8080/status".to_string()
            }
        );
        assert_eq!(
            resolve_omnibox("localhost?debug=1", SearchEngine::DuckDuckGo),
            OmniboxTarget::Navigate {
                url: "http://localhost/?debug=1".to_string()
            }
        );
        assert!(matches!(
            resolve_omnibox("3.14", SearchEngine::DuckDuckGo),
            OmniboxTarget::Search { .. }
        ));
    }
}
