use std::sync::LazyLock;

use scraper::node::Node;
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionSummary {
    pub id: usize,
    pub level: u8,
    pub heading: String,
    pub char_count: usize,
    pub preview: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageSection {
    pub id: usize,
    pub level: u8,
    pub heading: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageDocument {
    pub url: String,
    pub title: String,
    pub sections: Vec<PageSection>,
}

const SKIP_TAGS: &[&str] = &[
    "script", "style", "noscript", "svg", "nav", "footer", "aside", "form", "iframe", "template",
];

const INLINE_TAGS: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "br", "cite", "code", "data", "del", "dfn", "em", "i", "ins",
    "kbd", "mark", "q", "rp", "rt", "ruby", "s", "samp", "small", "span", "strong", "sub", "sup",
    "time", "u", "var", "wbr",
];

static TITLE_SEL: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("title").expect("valid title selector"));
static MAIN_SEL: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("main").expect("valid main selector"));
static ARTICLE_SEL: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("article").expect("valid article selector"));
static BODY_SEL: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("body").expect("valid body selector"));

/// Parses live DOM HTML (extracted from WebView2 so logged-in / SPA pages work)
/// into structured heading sections for zero-AI Reader Mode and low-token AI summaries.
pub fn extract_document(url: &str, html: &str) -> PageDocument {
    let document = Html::parse_document(html);

    let title = document
        .select(&TITLE_SEL)
        .next()
        .map(extract_text)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| url.to_string());

    let root = find_content_root(&document);

    let mut sections: Vec<PageSection> = Vec::new();
    let mut current_level: u8 = 0;
    let mut current_heading = title.clone();
    let mut current_blocks: Vec<String> = Vec::new();

    if let Some(root_el) = root {
        walk_element(
            root_el,
            &mut sections,
            &mut current_level,
            &mut current_heading,
            &mut current_blocks,
        );
    }

    flush_section(
        &mut sections,
        current_level,
        &current_heading,
        &mut current_blocks,
    );

    PageDocument {
        url: url.to_string(),
        title,
        sections,
    }
}

/// Returns a compact section outline (`outline_page`) suitable for Reader sidebar
/// and low-token LLM navigation.
pub fn outline_page(doc: &PageDocument) -> Vec<SectionSummary> {
    doc.sections
        .iter()
        .map(|sec| SectionSummary {
            id: sec.id,
            level: sec.level,
            heading: sec.heading.clone(),
            char_count: sec.body.chars().count(),
            preview: make_preview(&sec.body, 120),
        })
        .collect()
}

/// Returns a single section by index (`read_sec`).
pub fn read_sec(doc: &PageDocument, section_id: usize) -> Option<&PageSection> {
    doc.sections.get(section_id)
}

/// Formats a section as a clean note/Post-it text payload for "Send Outline to Work".
pub fn format_section_for_work(doc: &PageDocument, section_id: usize) -> Option<String> {
    let sec = read_sec(doc, section_id)?;
    Some(format!(
        "# {}\nSource: {}\n\n{}",
        sec.heading, doc.url, sec.body
    ))
}

fn find_content_root(document: &Html) -> Option<ElementRef<'_>> {
    if let Some(el) = document.select(&MAIN_SEL).next() {
        return Some(el);
    }
    let mut articles = document.select(&ARTICLE_SEL);
    if let Some(first) = articles.next()
        && articles.next().is_none()
    {
        return Some(first);
    }
    if let Some(el) = document.select(&BODY_SEL).next() {
        return Some(el);
    }
    Some(document.root_element())
}

fn walk_element(
    el: ElementRef<'_>,
    sections: &mut Vec<PageSection>,
    current_level: &mut u8,
    current_heading: &mut String,
    current_blocks: &mut Vec<String>,
) {
    let tag = el.value().name();
    if SKIP_TAGS.contains(&tag) {
        return;
    }

    if let Some(level) = heading_level(tag) {
        let text = extract_text(el);
        if !text.is_empty() {
            flush_section(sections, *current_level, current_heading, current_blocks);
            *current_level = level;
            *current_heading = text;
        }
        return;
    }

    match tag {
        "pre" => {
            let code = extract_pre_text(el);
            if !code.is_empty() {
                current_blocks.push(code);
            }
            return;
        }
        "p" | "dt" | "dd" | "figcaption" => {
            let text = extract_text(el);
            if !text.is_empty() {
                current_blocks.push(text);
            }
            return;
        }
        "blockquote" => {
            let has_block_children = el.children().any(|c| {
                ElementRef::wrap(c).is_some_and(|ce| {
                    let t = ce.value().name();
                    !INLINE_TAGS.contains(&t) && !SKIP_TAGS.contains(&t)
                })
            });
            if !has_block_children {
                let text = extract_text(el);
                if !text.is_empty() {
                    current_blocks.push(format!("> {text}"));
                }
                return;
            }
        }
        "li" => {
            walk_list_item(
                el,
                sections,
                current_level,
                current_heading,
                current_blocks,
            );
            return;
        }
        "tr" => {
            let row = extract_table_row(el);
            if !row.is_empty() {
                current_blocks.push(row);
            }
            return;
        }
        _ => {}
    }

    // Walk generic containers (`div`, `section`, `article`, `main`, `table`, etc.)
    // while capturing runs of direct text + inline elements so SPA/Notion/Moodle divs aren't dropped.
    let mut inline_buf = String::new();
    for child in el.children() {
        match child.value() {
            Node::Text(t) => inline_buf.push_str(t),
            Node::Element(_) => {
                let Some(child_el) = ElementRef::wrap(child) else {
                    continue;
                };
                let child_tag = child_el.value().name();
                if SKIP_TAGS.contains(&child_tag) {
                    continue;
                }
                if INLINE_TAGS.contains(&child_tag) {
                    collect_inline_text(child_el, &mut inline_buf);
                } else {
                    flush_inline_buffer(&mut inline_buf, current_blocks);
                    walk_element(
                        child_el,
                        sections,
                        current_level,
                        current_heading,
                        current_blocks,
                    );
                }
            }
            _ => {}
        }
    }
    flush_inline_buffer(&mut inline_buf, current_blocks);
}

fn walk_list_item(
    el: ElementRef<'_>,
    sections: &mut Vec<PageSection>,
    current_level: &mut u8,
    current_heading: &mut String,
    current_blocks: &mut Vec<String>,
) {
    let mut inline_buf = String::new();
    let mut nested_blocks: Vec<ElementRef<'_>> = Vec::new();

    for child in el.children() {
        match child.value() {
            Node::Text(t) => inline_buf.push_str(t),
            Node::Element(_) => {
                let Some(child_el) = ElementRef::wrap(child) else {
                    continue;
                };
                let child_tag = child_el.value().name();
                if SKIP_TAGS.contains(&child_tag) {
                    continue;
                }
                if INLINE_TAGS.contains(&child_tag)
                    || (child_tag == "p"
                        && nested_blocks.is_empty()
                        && inline_buf.trim().is_empty())
                {
                    collect_inline_text(child_el, &mut inline_buf);
                } else {
                    nested_blocks.push(child_el);
                }
            }
            _ => {}
        }
    }

    let own_text = normalize_whitespace(&inline_buf);
    if !own_text.is_empty() {
        current_blocks.push(format!("- {own_text}"));
    }

    for nested in nested_blocks {
        walk_element(
            nested,
            sections,
            current_level,
            current_heading,
            current_blocks,
        );
    }
}

fn extract_table_row(tr: ElementRef<'_>) -> String {
    let mut cells: Vec<String> = Vec::new();
    for child in tr.children() {
        if let Some(cell_el) = ElementRef::wrap(child) {
            let tag = cell_el.value().name();
            if tag == "td" || tag == "th" {
                let text = extract_text(cell_el);
                if !text.is_empty() {
                    cells.push(text);
                }
            }
        }
    }
    cells.join(" | ")
}

fn flush_inline_buffer(buf: &mut String, current_blocks: &mut Vec<String>) {
    if buf.is_empty() {
        return;
    }
    let cleaned = normalize_whitespace(buf);
    buf.clear();
    if !cleaned.is_empty() {
        current_blocks.push(cleaned);
    }
}

fn collect_inline_text(el: ElementRef<'_>, out: &mut String) {
    let tag = el.value().name();
    if SKIP_TAGS.contains(&tag) {
        return;
    }
    if tag == "br" {
        out.push(' ');
        return;
    }
    for child in el.children() {
        match child.value() {
            Node::Text(t) => out.push_str(t),
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_inline_text(child_el, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_pre_text(el: ElementRef<'_>, out: &mut String) {
    let tag = el.value().name();
    if SKIP_TAGS.contains(&tag) {
        return;
    }
    if tag == "br" {
        out.push('\n');
        return;
    }
    for child in el.children() {
        match child.value() {
            Node::Text(t) => out.push_str(t),
            Node::Element(_) => {
                if let Some(child_el) = ElementRef::wrap(child) {
                    collect_pre_text(child_el, out);
                }
            }
            _ => {}
        }
    }
}

fn extract_pre_text(el: ElementRef<'_>) -> String {
    let mut raw = String::new();
    collect_pre_text(el, &mut raw);
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    normalized.trim_matches('\n').to_string()
}

fn flush_section(
    sections: &mut Vec<PageSection>,
    level: u8,
    heading: &str,
    blocks: &mut Vec<String>,
) {
    if blocks.is_empty() && level == 0 {
        return;
    }
    let body = blocks.join("\n\n");
    blocks.clear();

    // Skip completely empty non-root heading shells only if we have nothing yet;
    // keep headings with body or meaningful structure.
    let id = sections.len();
    sections.push(PageSection {
        id,
        level,
        heading: heading.to_string(),
        body,
    });
}

fn heading_level(tag: &str) -> Option<u8> {
    match tag {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

fn extract_text(el: ElementRef<'_>) -> String {
    let mut raw = String::new();
    collect_inline_text(el, &mut raw);
    normalize_whitespace(&raw)
}

fn normalize_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn make_preview(body: &str, max_chars: usize) -> String {
    let flat = normalize_whitespace(body);
    let mut chars = flat.chars();
    let snippet: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{snippet}...")
    } else {
        snippet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_outline_and_sections_while_ignoring_nav_and_scripts() {
        let html = r#"
        <html>
          <head><title>Rust Ownership Guide</title></head>
          <body>
            <nav><a href="/">Home</a><a href="/login">Login</a></nav>
            <script>console.log("ignore me");</script>
            <main>
              <p>Intro paragraph before any heading.</p>
              <h1>Ownership Rules</h1>
              <p>Each value in Rust has an owner.</p>
              <ul>
                <li>Only one owner at a time</li>
                <li>Dropped when out of scope</li>
              </ul>
              <h2>Borrowing</h2>
              <p>References allow borrowing without taking ownership.</p>
            </main>
            <footer>Copyright 2026</footer>
          </body>
        </html>
        "#;

        let doc = extract_document("https://example.edu/rust", html);
        assert_eq!(doc.title, "Rust Ownership Guide");

        let outline = outline_page(&doc);
        assert_eq!(outline.len(), 3);
        assert_eq!(outline[0].heading, "Rust Ownership Guide");
        assert_eq!(outline[1].heading, "Ownership Rules");
        assert_eq!(outline[1].level, 1);
        assert_eq!(outline[2].heading, "Borrowing");
        assert_eq!(outline[2].level, 2);

        let sec1 = read_sec(&doc, 1).expect("section 1 exists");
        assert!(sec1.body.contains("Each value in Rust has an owner."));
        assert!(sec1.body.contains("- Only one owner at a time"));
        assert!(!sec1.body.contains("ignore me"));
        assert!(!sec1.body.contains("Copyright"));

        let post_it = format_section_for_work(&doc, 2).unwrap();
        assert!(post_it.starts_with("# Borrowing\nSource: https://example.edu/rust"));
    }

    #[test]
    fn preserves_pre_formatting_inline_spacing_tables_divs_and_nested_lists() {
        let html = r##"
        <html>
          <head><title>Lecture Notes</title></head>
          <body>
            <main>
              <h1>Code &amp; Tables</h1>
              <p>See <code>foo</code>() and <strong>O</strong>wnership in <a href="#">docs</a>.<script>bad();</script></p>
              <pre><code>fn main() {
    println!("hi");
}</code></pre>
              <table>
                <tr><th>Term</th><th>Value</th></tr>
                <tr><td>Speed</td><td>O(1)</td></tr>
              </table>
              <dl>
                <dt>CRDT</dt>
                <dd>Conflict-free Replicated Data Type</dd>
              </dl>
              <div class="notion-block"><span>Inline</span> <b>div text</b></div>
              <ul>
                <li>Parent item
                  <ul>
                    <li>Child item</li>
                  </ul>
                </li>
              </ul>
            </main>
          </body>
        </html>
        "##;

        let doc = extract_document("https://example.edu/notes", html);
        let sec = read_sec(&doc, 0).expect("section 0 exists");
        assert!(sec.body.contains("See foo() and Ownership in docs."));
        assert!(!sec.body.contains("bad();"));
        assert!(sec.body.contains("fn main() {\n    println!(\"hi\");\n}"));
        assert!(sec.body.contains("Term | Value"));
        assert!(sec.body.contains("Speed | O(1)"));
        assert!(sec.body.contains("CRDT"));
        assert!(sec.body.contains("Conflict-free Replicated Data Type"));
        assert!(sec.body.contains("Inline div text"));
        assert!(sec.body.contains("- Parent item"));
        assert!(sec.body.contains("- Child item"));
    }
}
