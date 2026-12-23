use std::collections::VecDeque;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flate2::read::GzDecoder;
use pdfium_render::prelude::*;
use thiserror::Error;

use crate::schema::{InkStroke, NoteDocument, PageBackground, PenKind};

/// Maximum rendered PDF page PNGs held in memory per Note session to keep RAM compact.
pub const MAX_CACHED_PDF_PAGES: usize = 5;
const MIN_RENDER_WIDTH_PX: u32 = 200;
const MAX_RENDER_WIDTH_PX: u32 = 2600;
const WIDTH_BUCKET_STEP_PX: u32 = 128;

#[derive(Debug, Error)]
pub enum PdfError {
    #[error("failed to load pdfium library: {0}")]
    LibraryLoad(String),
    #[error("failed to parse PDF document: {0}")]
    DocumentLoad(String),
    #[error("PDF page index {0} out of bounds")]
    PageOutOfBounds(u32),
    #[error("PDF page render failed: {0}")]
    Render(String),
    #[error("PNG encoding failed: {0}")]
    PngEncode(String),
}

pub type PdfResult<T> = Result<T, PdfError>;

/// Thin, lazy PDFium wrapper bound dynamically to `pdfium.dll`.
/// Never keeps a `PdfDocument` resident across requests; opens from the in-memory byte slice,
/// renders the single requested page, encodes fast PNG, and drops native PDFium handles immediately.
pub struct PdfRenderer {
    pdfium: Pdfium,
}

impl PdfRenderer {
    pub fn load(extra_search_dirs: &[PathBuf]) -> PdfResult<Self> {
        let candidates = collect_pdfium_candidates(extra_search_dirs);

        let mut last_err = String::from("pdfium library not found in candidate directories");
        for path in candidates {
            if !path.is_file() {
                continue;
            }
            match Pdfium::bind_to_library(&path) {
                Ok(bindings) => {
                    return Ok(Self {
                        pdfium: Pdfium::new(bindings),
                    });
                }
                Err(e) => last_err = format!("{}: {e}", path.display()),
            }
        }

        Pdfium::bind_to_system_library()
            .map(|bindings| Self {
                pdfium: Pdfium::new(bindings),
            })
            .map_err(|e| PdfError::LibraryLoad(format!("{last_err}; system fallback failed: {e}")))
    }

    /// Reads all page dimensions (in PDF points, 72 pt = 1 inch) without rasterizing any page.
    pub fn inspect_page_sizes(&self, pdf_bytes: &[u8]) -> PdfResult<Vec<(f32, f32)>> {
        let doc = self
            .pdfium
            .load_pdf_from_byte_slice(pdf_bytes, None)
            .map_err(|e| PdfError::DocumentLoad(e.to_string()))?;

        let mut sizes = Vec::with_capacity(doc.pages().len() as usize);
        for page in doc.pages().iter() {
            sizes.push((page.width().value, page.height().value));
        }
        Ok(sizes)
    }

    /// Rasterizes a single PDF page to PNG bytes at `target_width_px` (clamped for RAM safety).
    pub fn render_page_png(
        &self,
        pdf_bytes: &[u8],
        page_index: u32,
        target_width_px: u32,
    ) -> PdfResult<Vec<u8>> {
        let doc = self
            .pdfium
            .load_pdf_from_byte_slice(pdf_bytes, None)
            .map_err(|e| PdfError::DocumentLoad(e.to_string()))?;

        let idx_u16 = u16::try_from(page_index).map_err(|_| PdfError::PageOutOfBounds(page_index))?;
        let page = doc
            .pages()
            .get(idx_u16)
            .map_err(|_| PdfError::PageOutOfBounds(page_index))?;

        let width_px = target_width_px.clamp(MIN_RENDER_WIDTH_PX, MAX_RENDER_WIDTH_PX);
        let config = PdfRenderConfig::new()
            .set_target_width(width_px as i32)
            .render_form_data(true)
            .render_annotations(true);

        let bitmap = page
            .render_with_config(&config)
            .map_err(|e| PdfError::Render(e.to_string()))?;

        let w = bitmap.width() as u32;
        let h = bitmap.height() as u32;
        let rgba = bitmap.as_rgba_bytes();

        encode_rgba_to_png(w, h, &rgba)
    }
}

/// Snaps a requested pixel width up to the nearest 128px bucket so zooming smoothly
/// reuses cached renders without re-rasterizing on every minor wheel step.
pub fn quantize_render_width(requested_px: u32) -> u32 {
    let clamped = requested_px.clamp(MIN_RENDER_WIDTH_PX, MAX_RENDER_WIDTH_PX);
    let rounded = clamped.div_ceil(WIDTH_BUCKET_STEP_PX) * WIDTH_BUCKET_STEP_PX;
    rounded.clamp(MIN_RENDER_WIDTH_PX, MAX_RENDER_WIDTH_PX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PdfCacheKey {
    pub doc_generation: u64,
    pub page_index: u32,
    pub width_bucket: u32,
}

/// Small bounded LRU cache (default 5 pages) holding fast-encoded PNG page images.
#[derive(Debug)]
pub struct PdfRenderLruCache {
    capacity: usize,
    entries: VecDeque<(PdfCacheKey, Arc<Vec<u8>>)>,
}

impl Default for PdfRenderLruCache {
    fn default() -> Self {
        Self::new(MAX_CACHED_PDF_PAGES)
    }
}

impl PdfRenderLruCache {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            capacity: cap,
            entries: VecDeque::with_capacity(cap),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn get(&mut self, key: PdfCacheKey) -> Option<Arc<Vec<u8>>> {
        let pos = self.entries.iter().position(|(k, _)| *k == key)?;
        let item = self.entries.remove(pos)?;
        let val = item.1.clone();
        self.entries.push_back(item);
        Some(val)
    }

    pub fn insert(&mut self, key: PdfCacheKey, png_bytes: Arc<Vec<u8>>) {
        if let Some(pos) = self.entries.iter().position(|(k, _)| *k == key) {
            self.entries.remove(pos);
        }
        while self.entries.len() >= self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back((key, png_bytes));
    }
}

/// Returns the first existing `pdfium` shared library file in the candidate search paths,
/// without loading it yet (used to detect whether an automatic on-demand download is needed).
pub fn find_pdfium_library(extra_search_dirs: &[PathBuf]) -> Option<PathBuf> {
    collect_pdfium_candidates(extra_search_dirs)
        .into_iter()
        .find(|p| p.is_file())
}

/// Official `bblanchon/pdfium-binaries` release archive URL for the current platform/arch.
pub fn pdfium_download_url() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-win-arm64.tgz"
    }
    #[cfg(all(target_os = "windows", not(target_arch = "aarch64")))]
    {
        "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-win-x64.tgz"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-mac-arm64.tgz"
    }
    #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
    {
        "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-mac-x64.tgz"
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos"), target_arch = "aarch64"))]
    {
        "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-linux-arm64.tgz"
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos"), not(target_arch = "aarch64")))]
    {
        "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-linux-x64.tgz"
    }
}

/// Platform filename of the PDFium shared library (`pdfium.dll` on Windows).
pub fn pdfium_library_filename() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "pdfium.dll"
    }
    #[cfg(target_os = "macos")]
    {
        "libpdfium.dylib"
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        "libpdfium.so"
    }
}

/// Extracts `pdfium.dll` (or platform equivalent) from an official `pdfium-binaries` `.tgz`
/// archive completely in memory, validating the binary header before returning.
pub fn extract_pdfium_from_tgz(tgz_bytes: &[u8]) -> PdfResult<Vec<u8>> {
    let target_name = pdfium_library_filename();
    let mut gz = GzDecoder::new(Cursor::new(tgz_bytes));
    let mut header = [0u8; 512];
    let mut pending_long_name: Option<String> = None;

    loop {
        match read_exact_or_eof(&mut gz, &mut header) {
            Ok(false) => break,
            Ok(true) => {}
            Err(e) => return Err(PdfError::LibraryLoad(format!("corrupt pdfium archive: {e}"))),
        }
        if header.iter().all(|&b| b == 0) {
            break;
        }

        let size = parse_tar_size(&header[124..136])
            .ok_or_else(|| PdfError::LibraryLoad("invalid tar entry size".to_string()))?;
        let typeflag = header[156];
        let padded_size = size.div_ceil(512) * 512;

        // GNU long filename entry ('L')
        if typeflag == b'L' {
            let mut name_buf = vec![0u8; size];
            gz.read_exact(&mut name_buf)
                .map_err(|e| PdfError::LibraryLoad(format!("tar longname read failed: {e}")))?;
            skip_bytes(&mut gz, padded_size - size)?;
            let name = String::from_utf8_lossy(&name_buf)
                .trim_end_matches('\0')
                .to_string();
            pending_long_name = Some(name);
            continue;
        }

        // PAX extended header ('x') — look for `path=...`
        if typeflag == b'x' {
            let mut pax_buf = vec![0u8; size];
            gz.read_exact(&mut pax_buf)
                .map_err(|e| PdfError::LibraryLoad(format!("tar pax read failed: {e}")))?;
            skip_bytes(&mut gz, padded_size - size)?;
            if let Some(p) = parse_pax_path(&pax_buf) {
                pending_long_name = Some(p);
            }
            continue;
        }

        let entry_name = pending_long_name.take().unwrap_or_else(|| {
            let raw_name = cstr_from_bytes(&header[0..100]);
            let prefix = cstr_from_bytes(&header[345..500]);
            if prefix.is_empty() {
                raw_name
            } else {
                format!("{prefix}/{raw_name}")
            }
        });

        let is_regular = typeflag == 0 || typeflag == b'0';
        let normalized = entry_name.replace('\\', "/");
        let file_part = normalized.rsplit('/').next().unwrap_or(&normalized);
        let matches = is_regular && file_part.eq_ignore_ascii_case(target_name);

        if matches {
            if size == 0 || size > 64 * 1024 * 1024 {
                return Err(PdfError::LibraryLoad(format!(
                    "unexpected {target_name} size ({size} bytes)"
                )));
            }
            let mut dll_bytes = vec![0u8; size];
            gz.read_exact(&mut dll_bytes)
                .map_err(|e| PdfError::LibraryLoad(format!("failed reading {target_name}: {e}")))?;
            #[cfg(target_os = "windows")]
            if !dll_bytes.starts_with(b"MZ") {
                return Err(PdfError::LibraryLoad(
                    "downloaded pdfium.dll is not a valid Windows PE binary".to_string(),
                ));
            }
            return Ok(dll_bytes);
        }

        skip_bytes(&mut gz, padded_size)?;
    }

    Err(PdfError::LibraryLoad(format!(
        "{target_name} not found inside downloaded pdfium archive"
    )))
}

fn collect_pdfium_candidates(extra_search_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for dir in extra_search_dirs {
        push_dir_candidates(&mut candidates, &strip_verbatim_prefix(dir));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        push_dir_candidates(&mut candidates, &strip_verbatim_prefix(exe_dir));
    }
    if let Ok(cwd) = std::env::current_dir() {
        let clean_cwd = strip_verbatim_prefix(&cwd);
        push_dir_candidates(&mut candidates, &clean_cwd);
        push_dir_candidates(&mut candidates, &clean_cwd.join("src-tauri"));
        // Support running `cargo test` from inside `crates/app-note-work`
        if let Some(parent) = clean_cwd.parent().and_then(|p| p.parent()) {
            push_dir_candidates(&mut candidates, &parent.join("src-tauri"));
        }
    }
    // Compile-time fallback to workspace `src-tauri/libs/pdfium.dll`
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if let Some(workspace_root) = crate_dir.parent().and_then(|p| p.parent()) {
        push_dir_candidates(&mut candidates, &workspace_root.join("src-tauri"));
    }
    candidates
}

/// Removes Windows extended-length verbatim path prefix (`\\?\`) returned by Tauri `resource_dir()`
/// or `std::fs::canonicalize`, preventing `LoadLibraryW` failures with certain relative lookups.
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{stripped}"))
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

fn push_dir_candidates(out: &mut Vec<PathBuf>, dir: &Path) {
    out.push(Pdfium::pdfium_platform_library_name_at_path(dir));
    out.push(Pdfium::pdfium_platform_library_name_at_path(&dir.join("libs")));
}

fn read_exact_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            if filled == 0 {
                return Ok(false);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "truncated tar header",
            ));
        }
        filled += n;
    }
    Ok(true)
}

fn skip_bytes<R: Read>(reader: &mut R, mut remaining: usize) -> PdfResult<()> {
    let mut scratch = [0u8; 4096];
    while remaining > 0 {
        let to_read = remaining.min(scratch.len());
        reader
            .read_exact(&mut scratch[..to_read])
            .map_err(|e| PdfError::LibraryLoad(format!("tar skip failed: {e}")))?;
        remaining -= to_read;
    }
    Ok(())
}

fn cstr_from_bytes(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).to_string()
}

fn parse_tar_size(field: &[u8]) -> Option<usize> {
    if field.first().is_some_and(|&b| b & 0x80 != 0) {
        let mut val: u128 = u128::from(field[0] & 0x7f);
        for &b in &field[1..] {
            val = (val << 8) | u128::from(b);
        }
        return usize::try_from(val).ok();
    }
    let s = cstr_from_bytes(field);
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Some(0);
    }
    usize::from_str_radix(trimmed, 8).ok()
}

fn parse_pax_path(buf: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(buf).ok()?;
    for line in text.lines() {
        if let Some((_, rest)) = line.split_once(' ')
            && let Some(val) = rest.strip_prefix("path=")
        {
            return Some(val.to_string());
        }
    }
    None
}

fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> PdfResult<Vec<u8>> {
    let mut buf = Vec::with_capacity((width as usize * height as usize) / 4);
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder
            .write_header()
            .map_err(|e| PdfError::PngEncode(e.to_string()))?;
        writer
            .write_image_data(rgba)
            .map_err(|e| PdfError::PngEncode(e.to_string()))?;
    }
    Ok(buf)
}

/// Renders a `.note` page (either over a decoded PDF page PNG or a synthesized ruled/grid/dotted
/// paper background) plus all `InkStroke`s on that page into a self-contained PNG snapshot for
/// importing into `.work` boards.
pub fn render_note_page_snapshot_png(
    doc: &NoteDocument,
    page_idx: usize,
    pdf_page_png: Option<&[u8]>,
    target_width_px: u32,
) -> PdfResult<Vec<u8>> {
    let page = doc
        .pages
        .get(page_idx)
        .ok_or(PdfError::PageOutOfBounds(page_idx as u32))?;

    let (width, height, mut rgba) = if let Some(png_bytes) = pdf_page_png {
        decode_png_to_rgba(png_bytes)?
    } else {
        let w = target_width_px.clamp(MIN_RENDER_WIDTH_PX, 1400);
        let aspect = (page.height / page.width.max(1.0)).clamp(0.25, 4.0);
        let h = ((w as f32 * aspect).round() as u32).clamp(120, 2200);
        let mut buf = vec![250u8; (w as usize) * (h as usize) * 4];
        for px in buf.as_chunks_mut::<4>().0 {
            px[0] = 250;
            px[1] = 250;
            px[2] = 250;
            px[3] = 255;
        }
        draw_paper_background(&mut buf, w, h, page.width, &page.background);
        (w, h, buf)
    };

    let scale_x = width as f32 / page.width.max(1.0);
    let scale_y = height as f32 / page.height.max(1.0);
    let scale_r = (scale_x + scale_y) * 0.5;

    let mut page_strokes: Vec<&InkStroke> = doc
        .strokes
        .values()
        .filter(|s| s.page_id == page.id)
        .collect();
    page_strokes.sort_by_key(|s| s.z_index);

    for stroke in page_strokes {
        rasterize_stroke(&mut rgba, width, height, stroke, scale_x, scale_y, scale_r);
    }

    encode_rgba_to_png(width, height, &rgba)
}

pub(crate) fn decode_png_to_rgba(png_bytes: &[u8]) -> PdfResult<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder
        .read_info()
        .map_err(|e| PdfError::Render(format!("PNG decode header failed: {e}")))?;
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(0)];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| PdfError::Render(format!("PNG decode frame failed: {e}")))?;
    let w = info.width;
    let h = info.height;
    let expected = (w as usize) * (h as usize) * 4;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..expected.min(buf.len())].to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(expected);
            for chunk in buf[..info.buffer_size()].as_chunks::<3>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(expected);
            for chunk in buf[..info.buffer_size()].as_chunks::<2>().0 {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(expected);
            for &g in &buf[..info.buffer_size()] {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => {
            return Err(PdfError::Render("unsupported indexed PNG frame".to_string()));
        }
    };
    Ok((w, h, rgba))
}

fn draw_paper_background(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    page_width: f32,
    bg: &PageBackground,
) {
    let scale = width as f32 / page_width.max(1.0);
    match *bg {
        PageBackground::Ruled { spacing } => {
            let step = (spacing.max(8.0) * scale).max(6.0);
            let mut y = step;
            while (y as u32) < height {
                let py = y as u32;
                for x in 0..width {
                    set_pixel(rgba, width, height, x as i32, py as i32, [216, 220, 230], 1.0, false);
                }
                y += step;
            }
        }
        PageBackground::Grid { spacing } => {
            let step = (spacing.max(8.0) * scale).max(6.0);
            let mut y = step;
            while (y as u32) < height {
                let py = y as u32;
                for x in 0..width {
                    set_pixel(rgba, width, height, x as i32, py as i32, [223, 227, 235], 1.0, false);
                }
                y += step;
            }
            let mut x = step;
            while (x as u32) < width {
                let px = x as u32;
                for py in 0..height {
                    set_pixel(rgba, width, height, px as i32, py as i32, [223, 227, 235], 1.0, false);
                }
                x += step;
            }
        }
        PageBackground::Dotted { spacing } => {
            let step = (spacing.max(8.0) * scale).max(6.0);
            let mut y = step;
            while (y as u32) < height {
                let mut x = step;
                while (x as u32) < width {
                    draw_disc(rgba, width, height, x, y, 1.2, [184, 190, 201], 1.0, false);
                    x += step;
                }
                y += step;
            }
        }
        PageBackground::Blank | PageBackground::PdfPage { .. } => {}
    }
}

pub(crate) fn parse_hex_color(hex: &str) -> [u8; 3] {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[0..2], 16),
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
        )
    {
        return [r, g, b];
    }
    [17, 17, 17]
}

fn rasterize_stroke(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    stroke: &InkStroke,
    scale_x: f32,
    scale_y: f32,
    scale_r: f32,
) {
    if stroke.points.is_empty() {
        return;
    }
    let rgb = parse_hex_color(&stroke.color);
    let multiply = stroke.pen == PenKind::Highlighter;
    let alpha = stroke.opacity.clamp(0.05, 1.0);
    let base_radius = (stroke.width * 0.5 * scale_r).max(0.8);

    if stroke.points.len() == 1 {
        let p = stroke.points[0];
        draw_disc(
            rgba,
            width,
            height,
            p.x * scale_x,
            p.y * scale_y,
            base_radius,
            rgb,
            alpha,
            multiply,
        );
        return;
    }

    for seg in stroke.points.windows(2) {
        let ax = seg[0].x * scale_x;
        let ay = seg[0].y * scale_y;
        let bx = seg[1].x * scale_x;
        let by = seg[1].y * scale_y;
        let radius = if stroke.pen == PenKind::Fountain {
            let press = if seg[1].pressure > 0.0 { seg[1].pressure } else { 0.6 };
            (base_radius * (0.45 + press * 1.1)).max(0.6)
        } else {
            base_radius
        };
        let dist = (bx - ax).hypot(by - ay);
        let steps = (dist / (radius * 0.45).max(0.75)).ceil().max(1.0) as u32;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            draw_disc(
                rgba,
                width,
                height,
                ax + (bx - ax) * t,
                ay + (by - ay) * t,
                radius,
                rgb,
                alpha,
                multiply,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_disc(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    cx: f32,
    cy: f32,
    radius: f32,
    rgb: [u8; 3],
    alpha: f32,
    multiply: bool,
) {
    let r_ceil = radius.ceil() as i32;
    let r_sq = radius * radius;
    let min_x = (cx.floor() as i32 - r_ceil).max(0);
    let max_x = (cx.ceil() as i32 + r_ceil).min(width as i32 - 1);
    let min_y = (cy.floor() as i32 - r_ceil).max(0);
    let max_y = (cy.ceil() as i32 + r_ceil).min(height as i32 - 1);

    for py in min_y..=max_y {
        let dy = py as f32 - cy;
        for px in min_x..=max_x {
            let dx = px as f32 - cx;
            if dx * dx + dy * dy <= r_sq {
                set_pixel(rgba, width, height, px, py, rgb, alpha, multiply);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn set_pixel(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    rgb: [u8; 3],
    alpha: f32,
    multiply: bool,
) {
    if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
        return;
    }
    let idx = ((y as usize) * (width as usize) + (x as usize)) * 4;
    if idx + 3 >= rgba.len() {
        return;
    }
    if multiply {
        for c in 0..3 {
            let dst = rgba[idx + c] as f32 / 255.0;
            let src = rgb[c] as f32 / 255.0;
            let blended = dst * (1.0 - alpha + alpha * src);
            rgba[idx + c] = (blended * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        rgba[idx + 3] = 255;
    } else if alpha >= 0.99 {
        rgba[idx] = rgb[0];
        rgba[idx + 1] = rgb[1];
        rgba[idx + 2] = rgb[2];
        rgba[idx + 3] = 255;
    } else {
        for c in 0..3 {
            let dst = rgba[idx + c] as f32;
            let src = rgb[c] as f32;
            rgba[idx + c] = (dst * (1.0 - alpha) + src * alpha).round().clamp(0.0, 255.0) as u8;
        }
        rgba[idx + 3] = 255;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal valid 1-page PDF (200x100 pt) with clean xref table for offline PDFium testing.
    fn minimal_valid_pdf() -> Vec<u8> {
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let mut offsets = Vec::new();

        let objs: &[&[u8]] = &[
            b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>\nendobj\n",
        ];
        for obj in objs {
            offsets.push(pdf.len());
            pdf.extend_from_slice(obj);
        }

        let xref_start = pdf.len();
        pdf.extend_from_slice(b"xref\n0 4\n0000000000 65535 f \n");
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref_start}\n%%EOF\n"
            )
            .as_bytes(),
        );
        pdf
    }

    #[test]
    fn lru_cache_evicts_least_recently_used_page() {
        let mut cache = PdfRenderLruCache::new(2);
        let k0 = PdfCacheKey {
            doc_generation: 1,
            page_index: 0,
            width_bucket: 768,
        };
        let k1 = PdfCacheKey {
            doc_generation: 1,
            page_index: 1,
            width_bucket: 768,
        };
        let k2 = PdfCacheKey {
            doc_generation: 1,
            page_index: 2,
            width_bucket: 768,
        };

        cache.insert(k0, Arc::new(vec![1]));
        cache.insert(k1, Arc::new(vec![2]));
        // Touch k0 so k1 becomes LRU
        assert!(cache.get(k0).is_some());
        cache.insert(k2, Arc::new(vec![3]));

        assert_eq!(cache.len(), 2);
        assert!(cache.get(k0).is_some());
        assert!(cache.get(k1).is_none());
        assert!(cache.get(k2).is_some());

        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn pdfium_loads_local_dll_inspects_page_size_and_renders_png() {
        let renderer = PdfRenderer::load(&[]).expect("bind src-tauri/libs/pdfium.dll");
        let pdf = minimal_valid_pdf();

        let sizes = renderer.inspect_page_sizes(&pdf).expect("inspect sizes");
        assert_eq!(sizes.len(), 1);
        assert!((sizes[0].0 - 200.0).abs() < 0.5);
        assert!((sizes[0].1 - 100.0).abs() < 0.5);

        let png = renderer
            .render_page_png(&pdf, 0, 256)
            .expect("render page 0 to PNG");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() > 64);
    }

    #[test]
    fn extract_pdfium_from_tgz_unpacks_and_validates_binary() {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        use std::io::Write;

        let target = pdfium_library_filename();
        let entry_path = format!("bin/{target}");
        let mut fake_dll = b"MZ\x90\x00FAKE_PDFIUM_BINARY".to_vec();
        fake_dll.resize(1024, 0xAB);

        let mut tar = Vec::new();
        let mut hdr = [0u8; 512];
        hdr[..entry_path.len()].copy_from_slice(entry_path.as_bytes());
        let size_octal = format!("{:011o}\0", fake_dll.len());
        hdr[124..136].copy_from_slice(size_octal.as_bytes());
        hdr[156] = b'0';
        hdr[257..263].copy_from_slice(b"ustar\0");
        tar.extend_from_slice(&hdr);
        tar.extend_from_slice(&fake_dll);
        let pad = (512 - (fake_dll.len() % 512)) % 512;
        tar.resize(tar.len() + pad, 0);
        tar.resize(tar.len() + 1024, 0);

        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&tar).expect("write tar");
        let tgz = gz.finish().expect("finish gzip");

        let extracted = extract_pdfium_from_tgz(&tgz).expect("extract pdfium");
        assert_eq!(extracted, fake_dll);
    }
}
