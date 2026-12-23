//! Native WebView2 browser core:
//! - Smart Omnibox (`omnibox`)
//! - Privacy / Protection / Study Focus filtering (`filter`)
//! - Zero-AI & AI-ready Web Reader (`reader`: `outline_page` / `read_sec`)

pub mod filter;
pub mod omnibox;
pub mod reader;

pub use filter::{
    BlockDecision, BlockReason, BrowserFilter, FilterFlags, PageCosmeticPlan, PhishingList,
    SharedBrowserFilter, StudyFocusList, is_adblock_exempt_url,
};
pub use omnibox::{OmniboxTarget, SearchEngine, resolve_omnibox};
pub use reader::{
    PageDocument, PageSection, SectionSummary, extract_document, format_section_for_work,
    outline_page, read_sec,
};
