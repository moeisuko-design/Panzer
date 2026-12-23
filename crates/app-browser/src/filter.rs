use std::borrow::Cow;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hasher};
use std::sync::{Arc, OnceLock};

use adblock::Engine;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use arc_swap::{ArcSwap, Guard};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockReason {
    Phishing,
    StudyFocus,
    Adblock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BlockDecision {
    Allow,
    Block { reason: BlockReason },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterFlags {
    pub adblock_enabled: bool,
    pub phishing_protection_enabled: bool,
    pub study_focus_enabled: bool,
}

impl Default for FilterFlags {
    fn default() -> Self {
        Self {
            adblock_enabled: true,
            phishing_protection_enabled: true,
            study_focus_enabled: false,
        }
    }
}

/// Compact O(1) in-memory domain & exact-URL blacklist fed by URLhaus / PhishTank.
/// Stores 64-bit hashes instead of raw `String`s to keep full 100k+ feeds within a few MB of RAM
/// and avoid heap allocations on the `WebResourceRequested` hot path.
#[derive(Debug, Default, Clone)]
pub struct PhishingList {
    blocked_domain_hashes: HashSet<u64>,
    blocked_url_hashes: HashSet<u64>,
}

impl PhishingList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn domain_count(&self) -> usize {
        self.blocked_domain_hashes.len()
    }

    pub fn url_count(&self) -> usize {
        self.blocked_url_hashes.len()
    }

    pub fn add_domain(&mut self, domain: &str) {
        let trimmed = domain.trim().trim_end_matches('.');
        if !trimmed.is_empty() {
            self.blocked_domain_hashes
                .insert(hash_ascii_lowercase(trimmed));
        }
    }

    /// Parses plain-text URLhaus / PhishTank URL lists, hosts-file lists, and CSV feeds
    /// (ignoring `#` comments, inline `#` comments, CSV headers, and blank lines).
    /// When `block_entire_host` is true, blocks the whole host instead of exact URLs.
    pub fn load_url_feed(&mut self, text: &str, block_entire_host: bool) -> usize {
        let mut added = 0;
        for raw_line in text.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let line = strip_inline_comment(trimmed);
            if line.is_empty() {
                continue;
            }

            if let Ok(parsed) = Url::parse(line) {
                if self.insert_parsed_url(&parsed, block_entire_host) {
                    added += 1;
                }
                continue;
            }

            // Support URLhaus / PhishTank CSV rows (`id,date,"http://evil.example/...",...`)
            // without accidentally hashing CSV headers or metadata columns as domains.
            if line.contains(',') {
                for field in line.split(',') {
                    let candidate = field.trim().trim_matches('"').trim();
                    if (candidate.starts_with("http://") || candidate.starts_with("https://"))
                        && let Ok(parsed) = Url::parse(candidate)
                        && self.insert_parsed_url(&parsed, block_entire_host)
                    {
                        added += 1;
                    }
                }
                continue;
            }

            // Treat bare domain or hosts-file line (`0.0.0.0 evil.example`) as a domain entry.
            let host = line
                .split_whitespace()
                .last()
                .unwrap_or(line)
                .trim_end_matches('.');
            if is_valid_domain_token(host)
                && self
                    .blocked_domain_hashes
                    .insert(hash_ascii_lowercase(host))
            {
                added += 1;
            }
        }
        added
    }

    fn insert_parsed_url(&mut self, parsed: &Url, block_entire_host: bool) -> bool {
        if block_entire_host {
            if let Some(host) = parsed.host_str() {
                return self
                    .blocked_domain_hashes
                    .insert(hash_ascii_lowercase(host.trim_end_matches('.')));
            }
            false
        } else {
            self.blocked_url_hashes
                .insert(hash_exact(strip_fragment(parsed.as_str())))
        }
    }

    /// Zero-allocation O(1) lookup against blocked URLs and domain/parent suffixes.
    pub fn is_blocked(&self, url: &Url) -> bool {
        if !self.blocked_url_hashes.is_empty() {
            let url_hash = hash_exact(strip_fragment(url.as_str()));
            if self.blocked_url_hashes.contains(&url_hash) {
                return true;
            }
        }
        if !self.blocked_domain_hashes.is_empty()
            && let Some(host) = url.host_str()
        {
            return host_matches_hash_set(host, &self.blocked_domain_hashes);
        }
        false
    }
}

/// Built-in distraction & adult-site blocker for Study Focus Mode.
/// Stores normalized domain hashes (`HashSet<u64>`) for O(1) zero-allocation lookup
/// and supports loading large external hosts/domain lists (e.g. StevenBlack / OISD NSFW).
#[derive(Debug, Clone)]
pub struct StudyFocusList {
    blocked_domain_hashes: HashSet<u64>,
    blocked_path_rules: Vec<(String, String)>,
}

const DEFAULT_STUDY_FOCUS_DOMAINS: &[&str] = &[
    // Social / short-form distractions
    "tiktok.com",
    "instagram.com",
    "x.com",
    "twitter.com",
    "facebook.com",
    "threads.net",
    "reddit.com",
    "twitch.tv",
    // Major adult / NSFW / Rule34 / booru / hentai / JAV / cam domains
    "pornhub.com",
    "pornhubpremium.com",
    "xvideos.com",
    "xvideos.es",
    "xnxx.com",
    "xnxx.tv",
    "xhamster.com",
    "xhamsterlive.com",
    "redtube.com",
    "youporn.com",
    "spankbang.com",
    "spankwire.com",
    "eporner.com",
    "tube8.com",
    "brazzers.com",
    "onlyfans.com",
    "fansly.com",
    "loyalfans.com",
    "manyvids.com",
    "clips4sale.com",
    "chaturbate.com",
    "chaturbate.eu",
    "stripchat.com",
    "livejasmin.com",
    "bongacams.com",
    "cam4.com",
    "camsoda.com",
    "myfreecams.com",
    "flirt4free.com",
    "jerkmate.com",
    "streamate.com",
    // Rule34 / booru / hentai
    "rule34.xxx",
    "rule34.us",
    "rule34.world",
    "rule34.xyz",
    "rule34.paheal.net",
    "rule34video.com",
    "r34.xxx",
    "realbooru.com",
    "gelbooru.com",
    "danbooru.donmai.us",
    "e621.net",
    "sankakucomplex.com",
    "yande.re",
    "konachan.com",
    "nhentai.net",
    "nhentai.to",
    "nhentai.xxx",
    "hitomi.la",
    "hanime.tv",
    "hentaihaven.xxx",
    "hentai2read.com",
    "hentaifox.com",
    "imhentai.xxx",
    "tsumino.com",
    "doujins.com",
    "simply-hentai.com",
    "hentai.tv",
    "hentaimama.io",
    "muchohentai.com",
    "fakku.net",
    "luscious.net",
    "e-hentai.org",
    "exhentai.org",
    "myreadingmanga.info",
    // JAV / tubes / media hosts
    "missav.com",
    "missav.ws",
    "missav.ai",
    "missav.live",
    "missav123.com",
    "javhd.com",
    "jable.tv",
    "jav.guru",
    "javmost.com",
    "javbus.com",
    "javlibrary.com",
    "javgg.net",
    "supjav.com",
    "avgle.com",
    "thisav.com",
    "123av.com",
    "netflav.com",
    "porn.com",
    "porntrex.com",
    "pornone.com",
    "pornhat.com",
    "porn300.com",
    "pornhd.com",
    "porndoe.com",
    "youjizz.com",
    "jizzbunker.com",
    "hclips.com",
    "vporn.com",
    "sunporno.com",
    "nuvid.com",
    "keezmovies.com",
    "extremetube.com",
    "4tube.com",
    "fuq.com",
    "gotporn.com",
    "upornia.com",
    "anyporn.com",
    "iceporn.com",
    "erome.com",
    "motherless.com",
    "beeg.com",
    "txxx.com",
    "txxx.tube",
    "tnaflix.com",
    "drtuber.com",
    "thumbzilla.com",
    "hqporner.com",
    "daftsex.com",
    "sxyprn.com",
    "fapello.com",
    "fapello.su",
    "coomer.su",
    "coomer.party",
    "kemono.su",
    "kemono.party",
    "simpcity.su",
    "thothub.to",
    "bunkr.cr",
    "bunkrr.su",
    "redgifs.com",
    "scrolller.com",
    "imagefap.com",
    "literotica.com",
    "sexstories.com",
];

/// Short adult-site tokens matched strictly against whole DNS labels (split on `.`),
/// avoiding false positives on benign hosts like `server34.university.edu` or `node621.cluster.edu`.
const STUDY_FOCUS_EXACT_LABELS: &[&str] = &["r34", "e621"];

/// Unambiguous adult/mirror hostname tokens checked zero-allocation against normalized hosts,
/// catching rotating clone TLDs (e.g. `rule34.*`, `nhentai.*`, `missav*`, `pornhub.*`).
const STUDY_FOCUS_HOST_TOKENS: &[&str] = &[
    "rule34",
    "pornhub",
    "xvideos",
    "xnxx",
    "xhamster",
    "hentai",
    "nhentai",
    "missav",
    "javhd",
    "javbus",
    "javmost",
    "javlibrary",
    "youporn",
    "redtube",
    "spankbang",
    "eporner",
    "brazzers",
    "onlyfans",
    "chaturbate",
    "stripchat",
    "livejasmin",
    "bongacams",
    "camsoda",
    "porntrex",
    "porndoe",
    "pornone",
    "pornhat",
    "porn300",
    "pornhd",
    "hqporner",
    "youjizz",
    "tnaflix",
    "gelbooru",
    "danbooru",
    "realbooru",
    "redgifs",
    "fapello",
];

impl Default for StudyFocusList {
    fn default() -> Self {
        let mut list = Self {
            blocked_domain_hashes: HashSet::with_capacity(DEFAULT_STUDY_FOCUS_DOMAINS.len()),
            blocked_path_rules: vec![("youtube.com".to_string(), "/shorts".to_string())],
        };
        for domain in DEFAULT_STUDY_FOCUS_DOMAINS {
            list.add_domain(domain);
        }
        list
    }
}

impl StudyFocusList {
    pub fn domain_count(&self) -> usize {
        self.blocked_domain_hashes.len()
    }

    pub fn add_domain(&mut self, domain: &str) {
        let trimmed = domain.trim().trim_end_matches('.');
        if !trimmed.is_empty() {
            self.blocked_domain_hashes
                .insert(hash_ascii_lowercase(trimmed));
        }
    }

    /// Loads plain domain lists or standard hosts-file lists (`0.0.0.0 example.com`),
    /// ignoring `#` comments and blank lines.
    pub fn load_domain_feed(&mut self, text: &str) -> usize {
        let mut added = 0;
        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let host = line
                .split_whitespace()
                .last()
                .unwrap_or(line)
                .trim_end_matches('.');
            if host.contains('.')
                && host != "localhost"
                && self
                    .blocked_domain_hashes
                    .insert(hash_ascii_lowercase(host))
            {
                added += 1;
            }
        }
        added
    }

    /// Zero-allocation check on normalized `Url` hosts.
    pub fn is_blocked(&self, url: &Url) -> bool {
        let Some(host) = url.host_str() else {
            return false;
        };
        if host_matches_hash_set(host, &self.blocked_domain_hashes) {
            return true;
        }
        let norm_host = normalize_host_cow(host);
        if norm_host
            .split('.')
            .any(|label| STUDY_FOCUS_EXACT_LABELS.contains(&label))
        {
            return true;
        }
        if STUDY_FOCUS_HOST_TOKENS
            .iter()
            .any(|token| norm_host.contains(token))
        {
            return true;
        }
        let path = url.path();
        self.blocked_path_rules.iter().any(|(domain, prefix)| {
            let host_match = norm_host == domain.as_str()
                || norm_host
                    .strip_suffix(domain.as_str())
                    .is_some_and(|prefix_part| prefix_part.ends_with('.'));
            host_match && path_matches_prefix(path, prefix.as_str())
        })
    }
}

/// Video, music, and creator streaming platforms that are exempt from adblocking
/// (both network & cosmetic) so in-stream / platform ads on YouTube and similar sites
/// are never blocked or broken. Phishing Protection and Study Focus Mode still apply.
const ADBLOCK_EXEMPT_MEDIA_DOMAINS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "googlevideo.com",
    "ytimg.com",
    "twitch.tv",
    "vimeo.com",
    "dailymotion.com",
    "bilibili.com",
    "nicovideo.jp",
    "rumble.com",
    "kick.com",
    "spotify.com",
    "soundcloud.com",
    "crunchyroll.com",
    "netflix.com",
    "disneyplus.com",
    "primevideo.com",
    "iq.com",
    "wetv.vip",
    "viu.com",
];

fn adblock_exempt_domain_hashes() -> &'static HashSet<u64> {
    static SET: OnceLock<HashSet<u64>> = OnceLock::new();
    SET.get_or_init(|| {
        let mut set = HashSet::with_capacity(ADBLOCK_EXEMPT_MEDIA_DOMAINS.len());
        for domain in ADBLOCK_EXEMPT_MEDIA_DOMAINS {
            set.insert(hash_ascii_lowercase(domain));
        }
        set
    })
}

/// Returns `true` if `url_str` belongs to YouTube or a similar video/music platform
/// whose ads should not be blocked by the popup-focused adblocker.
pub fn is_adblock_exempt_url(url_str: &str) -> bool {
    let Ok(parsed) = Url::parse(url_str) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host_matches_hash_set(host, adblock_exempt_domain_hashes())
}

/// Initial cosmetic plan for a page URL returned before DOM class/id scanning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageCosmeticPlan {
    pub initial_css: String,
    pub generichide: bool,
    pub exempt: bool,
}

/// Unified request & cosmetic filtering engine (`Send + Sync`).
/// Designed to be built off-thread and atomically swapped via [`SharedBrowserFilter`].
pub struct BrowserFilter {
    adblock: Engine,
    pub phishing: PhishingList,
    pub study_focus: StudyFocusList,
}

impl Default for BrowserFilter {
    fn default() -> Self {
        Self::from_filter_list("")
    }
}

impl BrowserFilter {
    pub fn with_components(
        adblock_list: impl Into<String>,
        phishing: PhishingList,
        study_focus: StudyFocusList,
    ) -> Self {
        Self {
            adblock: build_adblock_engine(adblock_list.into()),
            phishing,
            study_focus,
        }
    }

    pub fn from_filter_list(list_text: impl Into<String>) -> Self {
        Self::with_components(list_text, PhishingList::new(), StudyFocusList::default())
    }

    pub fn new<I, S>(adblock_rules: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let joined: String = adblock_rules
            .into_iter()
            .map(|r| r.as_ref().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        Self::from_filter_list(joined)
    }

    /// Evaluates a WebView2 `WebResourceRequested` call in fast priority order:
    /// 1) Phishing/Malware  2) Study Focus  3) Popup/overlay `adblock-rust` (exempting YouTube & similar media platforms)
    pub fn check_request(
        &self,
        url_str: &str,
        source_url: &str,
        request_type: &str,
        method: &str,
        flags: FilterFlags,
    ) -> BlockDecision {
        let parsed_url = if flags.phishing_protection_enabled
            || flags.study_focus_enabled
            || flags.adblock_enabled
        {
            Url::parse(url_str).ok()
        } else {
            None
        };

        if let Some(parsed) = parsed_url.as_ref() {
            if flags.phishing_protection_enabled && self.phishing.is_blocked(parsed) {
                return BlockDecision::Block {
                    reason: BlockReason::Phishing,
                };
            }
            if flags.study_focus_enabled && self.study_focus.is_blocked(parsed) {
                return BlockDecision::Block {
                    reason: BlockReason::StudyFocus,
                };
            }
        }

        if flags.adblock_enabled {
            let normalized_type = normalize_adblock_request_type(request_type);
            // Never block media streams (video/audio playback) via adblock.
            if normalized_type == "media" {
                return BlockDecision::Allow;
            }

            // For top-level document navigations or empty/about:* sources, treat the target
            // itself as the source so previous page URLs don't misclassify it as third-party.
            let effective_source = if normalized_type == "document"
                || source_url.is_empty()
                || source_url.starts_with("about:")
            {
                url_str
            } else {
                source_url
            };

            if is_adblock_exempt_parsed(parsed_url.as_ref())
                || is_adblock_exempt_url(effective_source)
            {
                return BlockDecision::Allow;
            }

            if let Ok(req) = Request::new(url_str, effective_source, normalized_type, method)
                && self.adblock.check_network_request(&req).should_block()
            {
                return BlockDecision::Block {
                    reason: BlockReason::Adblock,
                };
            }
        }

        BlockDecision::Allow
    }

    /// Evaluates a WebView2 `NewWindowRequested` popup event:
    /// 1) Phishing/Malware  2) Study Focus
    /// 3) Adblock popup protection: blocks unsolicited script popups (`!is_user_initiated`)
    ///    and known popup/popunder ad URLs, while exempting YouTube & similar media platforms.
    pub fn check_popup_request(
        &self,
        popup_url: &str,
        source_url: &str,
        is_user_initiated: bool,
        flags: FilterFlags,
    ) -> BlockDecision {
        let parsed_popup = Url::parse(popup_url).ok();

        if let Some(parsed) = parsed_popup.as_ref() {
            if flags.phishing_protection_enabled && self.phishing.is_blocked(parsed) {
                return BlockDecision::Block {
                    reason: BlockReason::Phishing,
                };
            }
            if flags.study_focus_enabled && self.study_focus.is_blocked(parsed) {
                return BlockDecision::Block {
                    reason: BlockReason::StudyFocus,
                };
            }
        }

        if flags.adblock_enabled {
            if is_adblock_exempt_url(source_url) || is_adblock_exempt_parsed(parsed_popup.as_ref())
            {
                return BlockDecision::Allow;
            }

            if !is_user_initiated {
                return BlockDecision::Block {
                    reason: BlockReason::Adblock,
                };
            }

            let effective_source = if source_url.is_empty() || source_url.starts_with("about:") {
                popup_url
            } else {
                source_url
            };

            if let Ok(req) = Request::new(popup_url, effective_source, "document", "GET")
                && self.adblock.check_network_request(&req).should_block()
            {
                return BlockDecision::Block {
                    reason: BlockReason::Adblock,
                };
            }
        }

        BlockDecision::Allow
    }

    /// Computes hostname-specific & misc generic cosmetic CSS plus `generichide` / exemption state.
    pub fn cosmetic_plan_for_url(&self, page_url: &str) -> PageCosmeticPlan {
        if is_adblock_exempt_url(page_url) {
            return PageCosmeticPlan {
                initial_css: String::new(),
                generichide: true,
                exempt: true,
            };
        }
        let resources = self.adblock.url_cosmetic_resources(page_url);
        let initial_css = format_cosmetic_selectors(resources.hide_selectors.iter().map(|s| s.as_str()));
        PageCosmeticPlan {
            initial_css,
            generichide: resources.generichide,
            exempt: false,
        }
    }

    /// Builds CSS for generic `.class` and `#id` cosmetic rules (`hidden_class_id_selectors`)
    /// matching elements actually present in the page DOM, honoring `generichide`, `exceptions`,
    /// and YouTube / media platform exemptions.
    pub fn cosmetic_css_for_classes_ids<C, I>(
        &self,
        page_url: &str,
        classes: &[C],
        ids: &[I],
    ) -> String
    where
        C: AsRef<str>,
        I: AsRef<str>,
    {
        if (classes.is_empty() && ids.is_empty()) || is_adblock_exempt_url(page_url) {
            return String::new();
        }
        let resources = self.adblock.url_cosmetic_resources(page_url);
        if resources.generichide {
            return String::new();
        }
        let matched = self
            .adblock
            .hidden_class_id_selectors(classes, ids, &resources.exceptions);
        format_cosmetic_selectors(matched.iter().map(|s| s.as_str()))
    }

    /// Builds a resilient CSS stylesheet from `adblock-rust`'s `url_cosmetic_resources()`.
    /// Emits one rule per selector so a single unsupported selector cannot invalidate
    /// the entire stylesheet per CSS parsing rules.
    pub fn cosmetic_css_for_url(&self, page_url: &str) -> String {
        self.cosmetic_plan_for_url(page_url).initial_css
    }
}

/// Lock-free handle for sharing [`BrowserFilter`] between WebView2 UI callbacks (reads)
/// and background filter-list reload tasks (atomic pointer swap).
#[derive(Clone, Default)]
pub struct SharedBrowserFilter {
    inner: Arc<ArcSwap<BrowserFilter>>,
}

impl SharedBrowserFilter {
    pub fn new(filter: BrowserFilter) -> Self {
        Self {
            inner: Arc::new(ArcSwap::from_pointee(filter)),
        }
    }

    /// Wait-free read guard suitable for WebView2's UI thread hot path.
    pub fn load(&self) -> Guard<Arc<BrowserFilter>> {
        self.inner.load()
    }

    /// Atomically replaces the active filter after building a new one on a background thread.
    pub fn swap_filter(&self, next: BrowserFilter) {
        self.inner.store(Arc::new(next));
    }
}

fn build_adblock_engine(list_text: String) -> Engine {
    let mut filter_set = FilterSet::new(false);
    filter_set.add_filter_list(list_text, ParseOptions::default());
    Engine::new_with_filter_set(filter_set)
}

fn is_adblock_exempt_parsed(parsed: Option<&Url>) -> bool {
    parsed
        .and_then(|u| u.host_str())
        .is_some_and(|host| host_matches_hash_set(host, adblock_exempt_domain_hashes()))
}

fn normalize_adblock_request_type(request_type: &str) -> &str {
    match request_type {
        "fetch" => "xmlhttprequest",
        other => other,
    }
}

fn format_cosmetic_selectors<'a>(raw: impl Iterator<Item = &'a str>) -> String {
    let mut selectors: Vec<&str> = raw
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.contains('{') && !s.contains('}'))
        .collect();
    if selectors.is_empty() {
        return String::new();
    }
    selectors.sort_unstable();
    selectors.dedup();

    let mut css = String::with_capacity(selectors.len() * 48);
    for selector in selectors {
        css.push_str(selector);
        css.push_str(" { display: none !important; }\n");
    }
    css
}

fn strip_fragment(url_str: &str) -> &str {
    url_str.split('#').next().unwrap_or(url_str)
}

fn strip_inline_comment(line: &str) -> &str {
    if line.starts_with("http://") || line.starts_with("https://") {
        // Keep `#fragment` attached to URLs, only strip trailing `# comment` preceded by whitespace.
        for sep in [" #", "\t#"] {
            if let Some(pos) = line.find(sep) {
                return line[..pos].trim_end();
            }
        }
        return line;
    }
    line.split('#').next().unwrap_or("").trim()
}

fn is_valid_domain_token(host: &str) -> bool {
    !host.is_empty()
        && host.contains('.')
        && !host.eq_ignore_ascii_case("localhost")
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

fn path_matches_prefix(path: &str, prefix: &str) -> bool {
    if path.len() < prefix.len() || !path.is_char_boundary(prefix.len()) {
        return false;
    }
    if !path[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return false;
    }
    path.len() == prefix.len() || path.as_bytes()[prefix.len()] == b'/'
}

fn hash_exact(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(value.as_bytes());
    hasher.finish()
}

fn hash_ascii_lowercase(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    for b in value.bytes() {
        hasher.write_u8(b.to_ascii_lowercase());
    }
    hasher.finish()
}

fn normalize_host_cow(host: &str) -> Cow<'_, str> {
    let trimmed = host.trim().trim_end_matches('.');
    if trimmed.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(trimmed.to_ascii_lowercase())
    } else {
        Cow::Borrowed(trimmed)
    }
}

fn host_matches_hash_set(host: &str, set: &HashSet<u64>) -> bool {
    let trimmed = host.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return false;
    }
    if set.contains(&hash_ascii_lowercase(trimmed)) {
        return true;
    }
    let mut slice = trimmed;
    while let Some(pos) = slice.find('.') {
        slice = &slice[pos + 1..];
        if set.contains(&hash_ascii_lowercase(slice)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn browser_filter_and_shared_handle_are_send_and_sync() {
        assert_send_sync::<BrowserFilter>();
        assert_send_sync::<SharedBrowserFilter>();
    }

    #[test]
    fn blocks_phishing_domains_subdomains_and_urls_via_u64_hashes() {
        let mut phishing = PhishingList::new();
        let feed = "\
# URLhaus sample
http://evil-phish.example/login.php
malicious-host.test
";
        assert_eq!(phishing.load_url_feed(feed, false), 2);
        assert_eq!(phishing.url_count(), 1);
        assert_eq!(phishing.domain_count(), 1);

        let filter = BrowserFilter::with_components("", phishing, StudyFocusList::default());
        let flags = FilterFlags::default();

        assert_eq!(
            filter.check_request(
                "http://evil-phish.example/login.php#frag",
                "https://example.com",
                "document",
                "GET",
                flags
            ),
            BlockDecision::Block {
                reason: BlockReason::Phishing
            }
        );
        assert_eq!(
            filter.check_request(
                "https://sub.malicious-host.test/steal",
                "https://example.com",
                "document",
                "GET",
                flags
            ),
            BlockDecision::Block {
                reason: BlockReason::Phishing
            }
        );
        assert_eq!(
            filter.check_request(
                "https://doc.rust-lang.org/",
                "https://doc.rust-lang.org/",
                "document",
                "GET",
                flags
            ),
            BlockDecision::Allow
        );
    }

    #[test]
    fn study_focus_blocks_shorts_and_subdomains_but_allows_regular_youtube() {
        let filter = BrowserFilter::default();
        let focus_on = FilterFlags {
            study_focus_enabled: true,
            ..Default::default()
        };

        assert_eq!(
            filter.check_request(
                "https://www.tiktok.com/@study",
                "https://www.tiktok.com",
                "document",
                "GET",
                focus_on
            ),
            BlockDecision::Block {
                reason: BlockReason::StudyFocus
            }
        );
        assert_eq!(
            filter.check_request(
                "https://m.youtube.com/shorts/abc123",
                "https://m.youtube.com",
                "document",
                "GET",
                focus_on
            ),
            BlockDecision::Block {
                reason: BlockReason::StudyFocus
            }
        );
        // Suffix trick "notyoutube.com/shorts" must NOT false-positive
        assert_eq!(
            filter.check_request(
                "https://notyoutube.com/shorts/abc123",
                "https://notyoutube.com",
                "document",
                "GET",
                focus_on
            ),
            BlockDecision::Allow
        );
        assert_eq!(
            filter.check_request(
                "https://www.youtube.com/watch?v=lecture123",
                "https://www.youtube.com",
                "document",
                "GET",
                focus_on
            ),
            BlockDecision::Allow
        );
        // Adult & rotating Rule34 mirror TLDs blocked while Study Focus is ON, allowed when OFF
        for blocked_url in [
            "https://www.pornhub.com/",
            "https://rule34.xxx/index.php",
            "https://rule34video.com/videos/1",
            "https://rule34-clone-mirror.gg/",
            "https://gelbooru.com/",
            "https://nhentai.website/",
        ] {
            assert_eq!(
                filter.check_request(blocked_url, blocked_url, "document", "GET", focus_on),
                BlockDecision::Block {
                    reason: BlockReason::StudyFocus
                },
                "expected {blocked_url} to be blocked in Study Focus"
            );
        }
        assert_eq!(
            filter.check_request(
                "https://www.pornhub.com/",
                "https://www.pornhub.com/",
                "document",
                "GET",
                FilterFlags::default()
            ),
            BlockDecision::Allow
        );
    }

    #[test]
    fn study_focus_loads_external_hosts_feed() {
        let mut focus = StudyFocusList::default();
        let added = focus.load_domain_feed(
            "\
# StevenBlack / OISD style hosts list
0.0.0.0 extra-adult.example
127.0.0.1 localhost
adult-plain.test # inline comment
",
        );
        assert_eq!(added, 2);
        assert!(focus.is_blocked(&Url::parse("https://sub.extra-adult.example/page").unwrap()));
        assert!(focus.is_blocked(&Url::parse("https://adult-plain.test/").unwrap()));
    }

    #[test]
    fn adblock_emits_isolated_cosmetic_rules_per_line() {
        let rules = [
            "||ads.example.com^",
            "example.org##.ad-banner",
            "example.org##.sponsored-box",
        ];
        let filter = BrowserFilter::new(rules);
        let flags = FilterFlags::default();

        assert_eq!(
            filter.check_request(
                "https://ads.example.com/tracker.js",
                "https://example.org/",
                "script",
                "GET",
                flags
            ),
            BlockDecision::Block {
                reason: BlockReason::Adblock
            }
        );

        let css = filter.cosmetic_css_for_url("https://example.org/article");
        let lines: Vec<&str> = css.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], ".ad-banner { display: none !important; }");
        assert_eq!(lines[1], ".sponsored-box { display: none !important; }");
    }

    #[test]
    fn shared_filter_swaps_lock_free() {
        let shared = SharedBrowserFilter::default();
        let flags = FilterFlags::default();

        assert_eq!(
            shared.load().check_request(
                "https://tracker.example/pixel.js",
                "https://site.example/",
                "script",
                "GET",
                flags
            ),
            BlockDecision::Allow
        );

        let next = BrowserFilter::from_filter_list("||tracker.example^");
        shared.swap_filter(next);

        assert_eq!(
            shared.load().check_request(
                "https://tracker.example/pixel.js",
                "https://site.example/",
                "script",
                "GET",
                flags
            ),
            BlockDecision::Block {
                reason: BlockReason::Adblock
            }
        );
    }

    #[test]
    fn adblock_exempts_youtube_and_similar_media_platforms_but_keeps_phishing_and_focus() {
        let mut phishing = PhishingList::new();
        phishing.add_domain("evil-phish.test");
        let rules = "\
||doubleclick.net^
||popads.net^
||ads.example.com^$xmlhttprequest
||media-cdn.example.com^
##.popup-ad
###ad-popup
youtube.com##.yt-ad-banner
";
        let filter = BrowserFilter::with_components(rules, phishing, StudyFocusList::default());
        let flags = FilterFlags::default();

        // Ads loaded from YouTube / Twitch / Vimeo / Spotify must NOT be blocked by adblock
        for platform in [
            "https://www.youtube.com/watch?v=abc123",
            "https://music.youtube.com/watch?v=xyz",
            "https://www.twitch.tv/stream",
            "https://vimeo.com/12345",
            "https://www.bilibili.com/video/BV1xx",
            "https://open.spotify.com/track/123",
        ] {
            assert_eq!(
                filter.check_request(
                    "https://googleads.g.doubleclick.net/pagead/ads",
                    platform,
                    "xhr",
                    "GET",
                    flags
                ),
                BlockDecision::Allow,
                "expected adblock to exempt platform {platform}"
            );
            assert!(
                filter.cosmetic_css_for_url(platform).is_empty(),
                "expected no cosmetic CSS on exempt platform {platform}"
            );
            assert!(
                filter
                    .cosmetic_css_for_classes_ids(platform, &["popup-ad"], &["ad-popup"])
                    .is_empty(),
                "expected no generic class/id cosmetic CSS on exempt platform {platform}"
            );
        }

        // Media streams are never blocked by adblock
        assert_eq!(
            filter.check_request(
                "https://media-cdn.example.com/video.mp4",
                "https://regular-site.example/",
                "media",
                "GET",
                flags
            ),
            BlockDecision::Allow
        );

        // Study Focus & Phishing still enforce on YouTube/Twitch!
        let focus_on = FilterFlags {
            study_focus_enabled: true,
            ..Default::default()
        };
        assert_eq!(
            filter.check_request(
                "https://www.youtube.com/shorts/abc123",
                "https://www.youtube.com/",
                "document",
                "GET",
                focus_on
            ),
            BlockDecision::Block {
                reason: BlockReason::StudyFocus
            }
        );
        assert_eq!(
            filter.check_request(
                "https://evil-phish.test/login",
                "https://www.youtube.com/",
                "document",
                "GET",
                flags
            ),
            BlockDecision::Block {
                reason: BlockReason::Phishing
            }
        );
    }

    #[test]
    fn adblock_handles_document_source_fetch_type_generic_cosmetics_and_popups() {
        let rules = "\
||site-b.example^$third-party
||popads.net^
||api-ads.example^$xmlhttprequest
##.popup-ad
###ad-popup
";
        let filter = BrowserFilter::from_filter_list(rules);
        let flags = FilterFlags::default();

        // Top-level document navigation from site-a (or about:blank) to site-b must NOT
        // be misclassified as third-party.
        assert_eq!(
            filter.check_request(
                "https://site-b.example/article",
                "https://site-a.example/",
                "document",
                "GET",
                flags
            ),
            BlockDecision::Allow
        );
        assert_eq!(
            filter.check_request(
                "https://site-b.example/article",
                "about:blank",
                "document",
                "GET",
                flags
            ),
            BlockDecision::Allow
        );

        // WebView2 FETCH context maps to xmlhttprequest so $xmlhttprequest/$xhr rules match.
        assert_eq!(
            filter.check_request(
                "https://api-ads.example/pop",
                "https://regular-site.example/",
                "fetch",
                "GET",
                flags
            ),
            BlockDecision::Block {
                reason: BlockReason::Adblock
            }
        );

        // Generic .class and #id cosmetic selectors work via cosmetic_css_for_classes_ids.
        let generic_css = filter.cosmetic_css_for_classes_ids(
            "https://regular-site.example/",
            &["popup-ad", "normal-box"],
            &["ad-popup", "header"],
        );
        assert!(generic_css.contains(".popup-ad { display: none !important; }"));
        assert!(generic_css.contains("#ad-popup { display: none !important; }"));

        // Popup blocking: unsolicited script popups blocked; ad popunder URLs blocked;
        // user-clicked normal links allowed; YouTube popups exempt from adblock.
        assert_eq!(
            filter.check_popup_request(
                "https://promo.example/offer",
                "https://regular-site.example/",
                false,
                flags
            ),
            BlockDecision::Block {
                reason: BlockReason::Adblock
            }
        );
        assert_eq!(
            filter.check_popup_request(
                "https://go.popads.net/click",
                "https://regular-site.example/",
                true,
                flags
            ),
            BlockDecision::Block {
                reason: BlockReason::Adblock
            }
        );
        assert_eq!(
            filter.check_popup_request(
                "https://docs.rs/tauri",
                "https://regular-site.example/",
                true,
                flags
            ),
            BlockDecision::Allow
        );
        assert_eq!(
            filter.check_popup_request(
                "https://promo.example/offer",
                "https://www.youtube.com/watch?v=123",
                false,
                flags
            ),
            BlockDecision::Allow
        );
    }

    #[test]
    fn study_focus_avoids_label_false_positives_and_matches_shorts_case_insensitively() {
        let filter = BrowserFilter::default();
        let focus_on = FilterFlags {
            study_focus_enabled: true,
            ..Default::default()
        };

        // Benign hosts whose labels end with "r34" or "e621" must NOT false-positive.
        for allowed in [
            "https://server34.university.edu/course",
            "https://router34.campus.org/",
            "https://node621.cluster.edu/jobs",
            "https://www.youtube.com/shorts-guide",
        ] {
            assert_eq!(
                filter.check_request(allowed, allowed, "document", "GET", focus_on),
                BlockDecision::Allow,
                "expected benign URL {allowed} to be allowed"
            );
        }

        // Exact label hosts and mixed-case /SHORTS paths must still be blocked.
        for blocked in [
            "https://r34.xxx/posts",
            "https://www.r34.net/",
            "https://e621.net/posts",
            "https://sub.e621.example/",
            "https://www.youtube.com/SHORTS/abc123",
            "https://m.youtube.com/Shorts",
        ] {
            assert_eq!(
                filter.check_request(blocked, blocked, "document", "GET", focus_on),
                BlockDecision::Block {
                    reason: BlockReason::StudyFocus
                },
                "expected {blocked} to be blocked in Study Focus"
            );
        }
    }

    #[test]
    fn phishing_feed_parses_inline_comments_and_csv_rows_cleanly() {
        let mut phishing = PhishingList::new();
        let feed = "\
# URLhaus & PhishTank mixed feed
phish_id,url,phish_detail_url,submission_time
99123,\"http://csv-phish.example/steal?a=1\",\"https://phishtank.org/detail\",2026-01-01
0.0.0.0 inline-bad.test # trailing comment with fake.domain
http://url-with-comment.example/login # note
127.0.0.1 localhost
";
        assert_eq!(phishing.load_url_feed(feed, false), 4);
        assert!(phishing.is_blocked(&Url::parse("http://csv-phish.example/steal?a=1").unwrap()));
        assert!(phishing.is_blocked(&Url::parse("https://sub.inline-bad.test/x").unwrap()));
        assert!(phishing.is_blocked(&Url::parse("http://url-with-comment.example/login").unwrap()));
        // Comment token must NOT have been hashed as a domain
        assert!(!phishing.is_blocked(&Url::parse("https://fake.domain/").unwrap()));
        // CSV header must NOT have been hashed as a domain
        assert!(!phishing.is_blocked(&Url::parse("https://localhost/").unwrap()));
    }
}
