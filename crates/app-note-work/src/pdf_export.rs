use std::collections::BTreeMap;
use std::fmt::Write as FmtWrite;
use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::pdf::{PdfError, PdfResult, decode_png_to_rgba, parse_hex_color};
use crate::schema::{InkStroke, NoteDocument, NotePage, PageBackground, PenKind};

/// Exports a multi-page `.note` document into a standards-compliant PDF 1.4 byte buffer.
///
/// - PDF-backed pages embed their pre-rendered crisp PNG background (`rendered_pdf_pages`)
///   compressed via `/FlateDecode`.
/// - Blank / Ruled / Grid / Dotted pages draw crisp vector paper patterns.
/// - Every `InkStroke` (Ballpoint, Fountain, Highlighter with Multiply transparency) is emitted
///   as crisp vector PDF geometry on top of the page.
pub fn export_note_to_pdf_bytes(
    doc: &NoteDocument,
    rendered_pdf_pages: &BTreeMap<u32, Vec<u8>>,
) -> PdfResult<Vec<u8>> {
    let mut pdf = PdfBuilder::new();
    let catalog_id = pdf.reserve_id();
    let pages_id = pdf.reserve_id();
    let gs_norm_id = pdf.add_object(b"<< /Type /ExtGState /ca 1 /CA 1 /BM /Normal >>");
    let gs_hl_id = pdf.add_object(b"<< /Type /ExtGState /ca 0.35 /CA 0.35 /BM /Multiply >>");

    let mut page_ids = Vec::with_capacity(doc.pages.len());

    for page in &doc.pages {
        let mut img_xobj_id = None;
        if let PageBackground::PdfPage { pdf_page_index } = page.background
            && let Some(png_bytes) = rendered_pdf_pages.get(&pdf_page_index)
        {
            img_xobj_id = Some(embed_png_as_rgb_xobject(&mut pdf, png_bytes, [255, 255, 255])?);
        }

        let mut strokes: Vec<&InkStroke> = doc
            .strokes
            .values()
            .filter(|s| s.page_id == page.id)
            .collect();
        strokes.sort_by_key(|s| s.z_index);

        let content_stream = build_note_page_stream(page, img_xobj_id.is_some(), &strokes);
        let content_id = pdf.add_flate_stream(&content_stream, None)?;

        let mut resources = format!(
            "<< /ExtGState << /GS0 {gs_norm_id} 0 R /GS1 {gs_hl_id} 0 R >>"
        );
        if let Some(im_id) = img_xobj_id {
            let _ = write!(resources, " /XObject << /Im0 {im_id} 0 R >>");
        }
        resources.push_str(" >>");

        let page_dict = format!(
            "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources {resources} /Contents {content_id} 0 R >>",
            page.width.max(1.0),
            page.height.max(1.0),
        );
        let page_id = pdf.add_object(page_dict.as_bytes());
        page_ids.push(page_id);
    }

    let kids: Vec<String> = page_ids.iter().map(|id| format!("{id} 0 R")).collect();
    let pages_dict = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        page_ids.len()
    );
    pdf.set_object(pages_id, pages_dict.as_bytes());

    let catalog_dict = format!("<< /Type /Catalog /Pages {pages_id} 0 R >>");
    pdf.set_object(catalog_id, catalog_dict.as_bytes());

    Ok(pdf.finish(catalog_id))
}

/// Wraps a high-DPI PNG render (such as an exported `.work` Hybrid Grid board with full
/// native Thai/Unicode/Emoji text, tables, photos, and connectors) into a clean PDF 1.4 file.
pub fn export_png_image_to_pdf_bytes(
    png_bytes: &[u8],
    page_width_pt: f32,
    page_height_pt: f32,
) -> PdfResult<Vec<u8>> {
    let mut pdf = PdfBuilder::new();
    let catalog_id = pdf.reserve_id();
    let pages_id = pdf.reserve_id();

    let im_id = embed_png_as_rgb_xobject(&mut pdf, png_bytes, [8, 8, 8])?;
    let w = page_width_pt.clamp(144.0, 4000.0);
    let h = page_height_pt.clamp(144.0, 4000.0);

    let stream = format!("q\n{w:.2} 0 0 {h:.2} 0 0 cm\n/Im0 Do\nQ\n");
    let content_id = pdf.add_flate_stream(stream.as_bytes(), None)?;

    let page_dict = format!(
        "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Resources << /XObject << /Im0 {im_id} 0 R >> >> /Contents {content_id} 0 R >>"
    );
    let page_id = pdf.add_object(page_dict.as_bytes());

    let pages_dict = format!("<< /Type /Pages /Kids [{page_id} 0 R] /Count 1 >>");
    pdf.set_object(pages_id, pages_dict.as_bytes());

    let catalog_dict = format!("<< /Type /Catalog /Pages {pages_id} 0 R >>");
    pdf.set_object(catalog_id, catalog_dict.as_bytes());

    Ok(pdf.finish(catalog_id))
}

fn embed_png_as_rgb_xobject(
    pdf: &mut PdfBuilder,
    png_bytes: &[u8],
    matte_rgb: [u8; 3],
) -> PdfResult<u32> {
    let (w, h, rgba) = decode_png_to_rgba(png_bytes)?;
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in rgba.as_chunks::<4>().0 {
        let a = px[3];
        if a == 255 {
            rgb.push(px[0]);
            rgb.push(px[1]);
            rgb.push(px[2]);
        } else {
            let af = f32::from(a) / 255.0;
            let inv = 1.0 - af;
            rgb.push((f32::from(px[0]) * af + f32::from(matte_rgb[0]) * inv).round() as u8);
            rgb.push((f32::from(px[1]) * af + f32::from(matte_rgb[1]) * inv).round() as u8);
            rgb.push((f32::from(px[2]) * af + f32::from(matte_rgb[2]) * inv).round() as u8);
        }
    }

    let extra_dict = format!(
        "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8"
    );
    pdf.add_flate_stream(&rgb, Some(&extra_dict))
}

fn build_note_page_stream(page: &NotePage, has_image_bg: bool, strokes: &[&InkStroke]) -> Vec<u8> {
    let w = page.width.max(1.0);
    let h = page.height.max(1.0);
    let mut out = String::with_capacity(4096);

    if has_image_bg {
        let _ = writeln!(out, "q\n{w:.2} 0 0 {h:.2} 0 0 cm\n/Im0 Do\nQ");
    } else {
        // Paper white fill + crisp vector pattern
        let _ = writeln!(out, "0.98 0.98 0.98 rg\n0 0 {w:.2} {h:.2} re f");
        match page.background {
            PageBackground::Ruled { spacing } => {
                let step = spacing.max(8.0);
                let _ = writeln!(out, "0.847 0.863 0.902 RG\n0.6 w");
                let mut y = step;
                while y < h {
                    let py = h - y;
                    let _ = writeln!(out, "0 {py:.2} m {w:.2} {py:.2} l");
                    y += step;
                }
                out.push_str("S\n");
            }
            PageBackground::Grid { spacing } => {
                let step = spacing.max(8.0);
                let _ = writeln!(out, "0.875 0.890 0.922 RG\n0.5 w");
                let mut x = step;
                while x < w {
                    let _ = writeln!(out, "{x:.2} 0 m {x:.2} {h:.2} l");
                    x += step;
                }
                let mut y = step;
                while y < h {
                    let py = h - y;
                    let _ = writeln!(out, "0 {py:.2} m {w:.2} {py:.2} l");
                    y += step;
                }
                out.push_str("S\n");
            }
            PageBackground::Dotted { spacing } => {
                let step = spacing.max(8.0);
                let _ = writeln!(out, "0.722 0.745 0.788 rg");
                let mut y = step;
                while y < h {
                    let py = h - y;
                    let mut x = step;
                    while x < w {
                        let _ = writeln!(out, "{:.2} {:.2} 1.4 1.4 re", x - 0.7, py - 0.7);
                        x += step;
                    }
                    y += step;
                }
                out.push_str("f\n");
            }
            PageBackground::Blank | PageBackground::PdfPage { .. } => {}
        }
    }

    if !strokes.is_empty() {
        // Clip ink cleanly inside page rectangle
        let _ = writeln!(out, "q\n0 0 {w:.2} {h:.2} re W n");
        for stroke in strokes {
            write_stroke_pdf_ops(&mut out, h, stroke);
        }
        out.push_str("Q\n");
    }

    out.into_bytes()
}

fn write_stroke_pdf_ops(out: &mut String, page_height: f32, stroke: &InkStroke) {
    if stroke.points.is_empty() {
        return;
    }
    let rgb = parse_hex_color(&stroke.color);
    let r = f32::from(rgb[0]) / 255.0;
    let g = f32::from(rgb[1]) / 255.0;
    let b = f32::from(rgb[2]) / 255.0;

    let gs = if stroke.pen == PenKind::Highlighter {
        "/GS1"
    } else {
        "/GS0"
    };
    let line_cap = if stroke.pen == PenKind::Highlighter { 0 } else { 1 };

    let _ = writeln!(out, "q\n{gs} gs\n{line_cap} J 1 j\n{r:.3} {g:.3} {b:.3} RG");

    if stroke.points.len() == 1 {
        let p = stroke.points[0];
        let py = page_height - p.y;
        let _ = writeln!(
            out,
            "1 J {:.2} w {:.2} {:.2} m {:.2} {:.2} l S\nQ",
            stroke.width.max(0.8),
            p.x,
            py,
            p.x,
            py
        );
        return;
    }

    if stroke.pen == PenKind::Fountain {
        for seg in stroke.points.windows(2) {
            let press = if seg[1].pressure > 0.0 {
                seg[1].pressure
            } else {
                0.6
            };
            let seg_w = (stroke.width * (0.45 + press * 1.1)).max(0.6);
            let _ = writeln!(
                out,
                "{seg_w:.2} w {:.2} {:.2} m {:.2} {:.2} l S",
                seg[0].x,
                page_height - seg[0].y,
                seg[1].x,
                page_height - seg[1].y
            );
        }
        out.push_str("Q\n");
        return;
    }

    let _ = writeln!(out, "{:.2} w", stroke.width.max(0.5));
    let first = stroke.points[0];
    let _ = writeln!(out, "{:.2} {:.2} m", first.x, page_height - first.y);
    for pt in &stroke.points[1..] {
        let _ = writeln!(out, "{:.2} {:.2} l", pt.x, page_height - pt.y);
    }
    out.push_str("S\nQ\n");
}

struct PdfBuilder {
    objects: Vec<Option<Vec<u8>>>,
}

impl PdfBuilder {
    fn new() -> Self {
        Self {
            objects: Vec::new(),
        }
    }

    fn reserve_id(&mut self) -> u32 {
        self.objects.push(None);
        self.objects.len() as u32
    }

    fn set_object(&mut self, id: u32, body: &[u8]) {
        let idx = (id as usize).saturating_sub(1);
        if idx < self.objects.len() {
            self.objects[idx] = Some(body.to_vec());
        }
    }

    fn add_object(&mut self, body: &[u8]) -> u32 {
        let id = self.reserve_id();
        self.set_object(id, body);
        id
    }

    fn add_flate_stream(&mut self, raw: &[u8], extra_dict: Option<&str>) -> PdfResult<u32> {
        let mut encoder = ZlibEncoder::new(Vec::with_capacity(raw.len() / 2), Compression::fast());
        encoder
            .write_all(raw)
            .map_err(|e| PdfError::Render(format!("PDF flate write failed: {e}")))?;
        let compressed = encoder
            .finish()
            .map_err(|e| PdfError::Render(format!("PDF flate finish failed: {e}")))?;

        let mut obj = Vec::with_capacity(compressed.len() + 128);
        let header = match extra_dict {
            Some(extra) => format!(
                "<< {extra} /Filter /FlateDecode /Length {} >>\nstream\n",
                compressed.len()
            ),
            None => format!(
                "<< /Filter /FlateDecode /Length {} >>\nstream\n",
                compressed.len()
            ),
        };
        obj.extend_from_slice(header.as_bytes());
        obj.extend_from_slice(&compressed);
        obj.extend_from_slice(b"\nendstream");
        Ok(self.add_object(&obj))
    }

    fn finish(self, root_id: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 * 1024);
        out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

        let mut offsets = Vec::with_capacity(self.objects.len());
        for (idx, body_opt) in self.objects.into_iter().enumerate() {
            let id = idx + 1;
            offsets.push(out.len());
            let body = body_opt.unwrap_or_else(|| b"null".to_vec());
            let _ = writeln!(out, "{id} 0 obj");
            out.extend_from_slice(&body);
            out.extend_from_slice(b"\nendobj\n");
        }

        let xref_offset = out.len();
        let total = offsets.len() + 1;
        let _ = write!(out, "xref\n0 {total}\n0000000000 65535 f \n");
        for off in offsets {
            let _ = writeln!(out, "{off:010} 00000 n ");
        }
        let _ = write!(
            out,
            "trailer\n<< /Size {total} /Root {root_id} 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n"
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use app_core::StrokePoint;

    use super::*;
    use crate::pdf::{PdfRenderer, render_note_page_snapshot_png};

    fn spt(x: f32, y: f32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            pressure: 0.75,
            tilt_x: 0.0,
            tilt_y: 0.0,
            timestamp_ms: 1,
        }
    }

    #[test]
    fn exported_note_pdf_roundtrips_cleanly_through_pdfium() {
        let mut doc = NoteDocument::new_blank("Export Test", PageBackground::Ruled { spacing: 28.0 });
        let p1 = doc.pages[0].id.clone();
        let p2 = doc.add_page(595.0, 842.0, PageBackground::Grid { spacing: 24.0 });

        let mut ballpoint = InkStroke::new(
            doc.alloc_id(),
            p1,
            PenKind::Ballpoint,
            "#111111",
            2.5,
            1,
            spt(40.0, 60.0),
        );
        ballpoint.push_points(&[spt(180.0, 110.0), spt(320.0, 160.0)]);
        doc.strokes.insert(ballpoint.id.clone(), ballpoint);

        let mut hl = InkStroke::new(
            doc.alloc_id(),
            p2,
            PenKind::Highlighter,
            "#facc15",
            14.0,
            2,
            spt(50.0, 200.0),
        );
        hl.push_points(&[spt(260.0, 200.0)]);
        doc.strokes.insert(hl.id.clone(), hl);

        let pdf_bytes = export_note_to_pdf_bytes(&doc, &BTreeMap::new()).expect("export note pdf");
        assert!(pdf_bytes.starts_with(b"%PDF-1.4\n"));

        // Verify with real PDFium engine that all exported pages parse & render cleanly
        let renderer = PdfRenderer::load(&[]).expect("load local pdfium.dll");
        let sizes = renderer.inspect_page_sizes(&pdf_bytes).expect("inspect exported pdf");
        assert_eq!(sizes.len(), 2);
        assert!((sizes[0].0 - 595.0).abs() < 1.0);
        assert!((sizes[0].1 - 842.0).abs() < 1.0);

        let png0 = renderer
            .render_page_png(&pdf_bytes, 0, 256)
            .expect("render exported page 0");
        assert!(png0.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn exported_work_png_pdf_roundtrips_cleanly_through_pdfium() {
        let doc = NoteDocument::new_blank("Snapshot", PageBackground::Dotted { spacing: 24.0 });
        let png = render_note_page_snapshot_png(&doc, 0, None, 320).expect("snapshot png");
        let pdf_bytes = export_png_image_to_pdf_bytes(&png, 842.0, 595.0).expect("export work pdf");

        let renderer = PdfRenderer::load(&[]).expect("load local pdfium.dll");
        let sizes = renderer.inspect_page_sizes(&pdf_bytes).expect("inspect work pdf");
        assert_eq!(sizes.len(), 1);
        assert!((sizes[0].0 - 842.0).abs() < 1.0);
        assert!((sizes[0].1 - 595.0).abs() < 1.0);
    }
}
