use std::collections::{BTreeMap, HashMap, HashSet};

use app_core::{Rect2D, StrokePoint};
use loro::{
    Container, ExportMode, LoroDoc, LoroMap, LoroMapValue, LoroValue, UpdateOptions,
    ValueOrContainer, VersionVector,
};
use thiserror::Error;

use crate::schema::{
    CalendarEvent, ChecklistItem, DEFAULT_PAGE_HEIGHT, DEFAULT_PAGE_WIDTH, EntityId, InkStroke,
    NOTE_SCHEMA_VERSION, NoteDocument, NoteImportMode, NotePage, PageBackground, PenKind,
    WORK_BOARD_PAGE_ID, WORK_SCHEMA_VERSION, WorkConnector, WorkDocument, WorkObject,
    WorkObjectKind, peer_tag_from_peer_id,
};

#[derive(Debug, Error)]
pub enum CrdtError {
    #[error("CRDT error: {0}")]
    Loro(String),
    #[error("CRDT encode error: {0}")]
    Encode(String),
    #[error("CRDT decode error: {0}")]
    Decode(String),
    #[error("CRDT JSON payload error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type CrdtResult<T> = Result<T, CrdtError>;

// ---------------------------------------------------------------------------
// NoteCrdt — LoroDoc backing `.note` (pages + ink strokes + document metadata)
// ---------------------------------------------------------------------------

pub struct NoteCrdt {
    doc: LoroDoc,
}

impl NoteCrdt {
    pub fn new_empty() -> Self {
        Self {
            doc: LoroDoc::new(),
        }
    }

    pub fn from_document(note: &NoteDocument) -> Self {
        let crdt = Self::new_empty();
        crdt.seed_from_document(note);
        crdt
    }

    pub fn from_snapshot_bytes(bytes: &[u8]) -> CrdtResult<Self> {
        let doc = LoroDoc::from_snapshot(bytes).map_err(|e| CrdtError::Decode(e.to_string()))?;
        Ok(Self { doc })
    }

    pub fn peer_id(&self) -> u64 {
        self.doc.peer_id()
    }

    pub fn peer_tag(&self) -> String {
        peer_tag_from_peer_id(self.doc.peer_id())
    }

    pub fn version_vector_bytes(&self) -> Vec<u8> {
        self.doc.oplog_vv().encode()
    }

    pub fn export_snapshot(&self) -> CrdtResult<Vec<u8>> {
        self.doc
            .export(ExportMode::Snapshot)
            .map_err(|e| CrdtError::Encode(e.to_string()))
    }

    pub fn export_all_updates(&self) -> CrdtResult<Vec<u8>> {
        self.doc
            .export(ExportMode::all_updates())
            .map_err(|e| CrdtError::Encode(e.to_string()))
    }

    pub fn export_updates_since(&self, vv_bytes: &[u8]) -> CrdtResult<Vec<u8>> {
        let vv = VersionVector::decode(vv_bytes).map_err(|e| CrdtError::Decode(e.to_string()))?;
        self.doc
            .export(ExportMode::updates(&vv))
            .map_err(|e| CrdtError::Encode(e.to_string()))
    }

    pub fn import_bytes(&self, bytes: &[u8]) -> CrdtResult<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.doc
            .import(bytes)
            .map_err(|e| CrdtError::Loro(e.to_string()))?;
        Ok(())
    }

    fn seed_from_document(&self, note: &NoteDocument) {
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("title", note.title.as_str());
        let _ = meta.insert("created_at_ms", note.created_at_ms);
        let _ = meta.insert("updated_at_ms", note.updated_at_ms);
        let _ = meta.insert("has_embedded_pdf", note.has_embedded_pdf);
        match &note.pdf_original_name {
            Some(name) => {
                let _ = meta.insert("pdf_original_name", name.as_str());
            }
            None => {
                let _ = meta.delete("pdf_original_name");
            }
        }

        let pages = self.doc.get_map("pages");
        for (idx, page) in note.pages.iter().enumerate() {
            write_note_page(&pages, page, idx as i64);
        }

        let strokes = self.doc.get_map("strokes");
        for stroke in note.strokes.values() {
            write_stroke(&strokes, stroke);
        }

        self.doc.commit();
    }

    pub fn set_updated_at(&self, updated_at_ms: i64) {
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn upsert_page(&self, page: &NotePage, order: i64, updated_at_ms: i64) {
        let pages = self.doc.get_map("pages");
        write_note_page(&pages, page, order);
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn upsert_stroke(&self, stroke: &InkStroke, updated_at_ms: i64) {
        let strokes = self.doc.get_map("strokes");
        write_stroke(&strokes, stroke);
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn upsert_strokes<'a>(
        &self,
        list: impl IntoIterator<Item = &'a InkStroke>,
        updated_at_ms: i64,
    ) {
        let strokes = self.doc.get_map("strokes");
        for s in list {
            write_stroke(&strokes, s);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn remove_strokes(&self, ids: &[EntityId], updated_at_ms: i64) {
        let strokes = self.doc.get_map("strokes");
        for id in ids {
            let _ = strokes.delete(id);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn materialize(&self, next_id_hint: u64) -> NoteDocument {
        let root = self.doc.get_deep_value();
        let meta_map = get_child_map(&root, "meta");

        let title = meta_map
            .and_then(|m| map_str(m, "title"))
            .unwrap_or_else(|| "Untitled Note".to_string());
        let created_at_ms = meta_map.and_then(|m| map_i64(m, "created_at_ms")).unwrap_or(0);
        let updated_at_ms = meta_map.and_then(|m| map_i64(m, "updated_at_ms")).unwrap_or(0);
        let has_embedded_pdf = meta_map
            .and_then(|m| map_bool(m, "has_embedded_pdf"))
            .unwrap_or(false);
        let pdf_original_name = meta_map.and_then(|m| map_str(m, "pdf_original_name"));

        let mut pages_with_order: Vec<(i64, NotePage)> = Vec::new();
        if let Some(pages_map) = get_child_map(&root, "pages") {
            for (key, val) in pages_map.iter() {
                if let LoroValue::Map(pm) = val {
                    let order = map_i64(pm, "order").unwrap_or(0);
                    let id = map_str(pm, "id").unwrap_or_else(|| key.clone());
                    let width = map_f32(pm, "width").unwrap_or(DEFAULT_PAGE_WIDTH);
                    let height = map_f32(pm, "height").unwrap_or(DEFAULT_PAGE_HEIGHT);
                    let bg_type = map_str(pm, "bg_type").unwrap_or_else(|| "ruled".to_string());
                    let spacing = map_f32(pm, "bg_spacing").unwrap_or(28.0);
                    let pdf_page_index = map_i64(pm, "bg_pdf_index").unwrap_or(0).max(0) as u32;
                    let background = match bg_type.as_str() {
                        "blank" => PageBackground::Blank,
                        "grid" => PageBackground::Grid { spacing },
                        "dotted" => PageBackground::Dotted { spacing },
                        "pdf_page" => PageBackground::PdfPage { pdf_page_index },
                        _ => PageBackground::Ruled { spacing },
                    };
                    pages_with_order.push((
                        order,
                        NotePage {
                            id,
                            width,
                            height,
                            background,
                        },
                    ));
                }
            }
        }
        pages_with_order.sort_by(|(oa, pa), (ob, pb)| oa.cmp(ob).then_with(|| pa.id.cmp(&pb.id)));
        let pages: Vec<NotePage> = pages_with_order.into_iter().map(|(_, p)| p).collect();

        let mut strokes = BTreeMap::new();
        if let Some(strokes_map) = get_child_map(&root, "strokes") {
            for (key, val) in strokes_map.iter() {
                if let LoroValue::Map(sm) = val {
                    let stroke = read_stroke(key, sm);
                    strokes.insert(stroke.id.clone(), stroke);
                }
            }
        }

        let peer_tag = self.peer_tag();
        let next_id = next_id_hint
            .max(max_seq_for_peer(
                &peer_tag,
                pages
                    .iter()
                    .map(|p| p.id.as_str())
                    .chain(strokes.keys().map(String::as_str)),
            ) + 1)
            .max(1);

        NoteDocument {
            schema_version: NOTE_SCHEMA_VERSION,
            title,
            created_at_ms,
            updated_at_ms,
            has_embedded_pdf,
            pdf_original_name,
            pages,
            strokes,
            peer_tag,
            next_id,
        }
    }
}

// ---------------------------------------------------------------------------
// WorkCrdt — Fine-grained LoroDoc backing `.work`
// (LoroText for card prose, per-item LoroMap for Checklists/Calendars,
//  per-cell LoroMap for Tables so concurrent peer edits never clobber!)
// ---------------------------------------------------------------------------

pub struct WorkCrdt {
    doc: LoroDoc,
}

impl WorkCrdt {
    pub fn new_empty() -> Self {
        Self {
            doc: LoroDoc::new(),
        }
    }

    pub fn from_document(work: &WorkDocument) -> Self {
        let crdt = Self::new_empty();
        crdt.seed_from_document(work);
        crdt
    }

    pub fn from_snapshot_bytes(bytes: &[u8]) -> CrdtResult<Self> {
        let doc = LoroDoc::from_snapshot(bytes).map_err(|e| CrdtError::Decode(e.to_string()))?;
        Ok(Self { doc })
    }

    pub fn peer_id(&self) -> u64 {
        self.doc.peer_id()
    }

    pub fn peer_tag(&self) -> String {
        peer_tag_from_peer_id(self.doc.peer_id())
    }

    pub fn version_vector_bytes(&self) -> Vec<u8> {
        self.doc.oplog_vv().encode()
    }

    pub fn export_snapshot(&self) -> CrdtResult<Vec<u8>> {
        self.doc
            .export(ExportMode::Snapshot)
            .map_err(|e| CrdtError::Encode(e.to_string()))
    }

    pub fn export_all_updates(&self) -> CrdtResult<Vec<u8>> {
        self.doc
            .export(ExportMode::all_updates())
            .map_err(|e| CrdtError::Encode(e.to_string()))
    }

    pub fn export_updates_since(&self, vv_bytes: &[u8]) -> CrdtResult<Vec<u8>> {
        let vv = VersionVector::decode(vv_bytes).map_err(|e| CrdtError::Decode(e.to_string()))?;
        self.doc
            .export(ExportMode::updates(&vv))
            .map_err(|e| CrdtError::Encode(e.to_string()))
    }

    pub fn import_bytes(&self, bytes: &[u8]) -> CrdtResult<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.doc
            .import(bytes)
            .map_err(|e| CrdtError::Loro(e.to_string()))?;
        Ok(())
    }

    fn seed_from_document(&self, work: &WorkDocument) {
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("title", work.title.as_str());
        let _ = meta.insert("created_at_ms", work.created_at_ms);
        let _ = meta.insert("updated_at_ms", work.updated_at_ms);
        let _ = meta.insert("grid_size", f64::from(work.grid_size));
        let _ = meta.insert("snap_to_grid", work.snap_to_grid);

        let objects = self.doc.get_map("objects");
        for obj in work.objects.values() {
            write_work_object_diff(&objects, None, obj);
        }

        let connectors = self.doc.get_map("connectors");
        for conn in work.connectors.values() {
            write_connector(&connectors, conn);
        }

        let strokes = self.doc.get_map("strokes");
        for stroke in work.strokes.values() {
            write_stroke(&strokes, stroke);
        }

        self.doc.commit();
    }

    pub fn set_title(&self, title: &str, updated_at_ms: i64) {
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("title", title);
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn set_grid_snap(&self, snap_to_grid: bool, updated_at_ms: i64) {
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("snap_to_grid", snap_to_grid);
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    /// Writes ONLY changed fields/sub-keys of `next` relative to `prev` so concurrent peer edits
    /// to different Checklist items, Table cells, or Post-it text spans merge cleanly without clobbering.
    pub fn upsert_object_diff(
        &self,
        prev: Option<&WorkObject>,
        next: &WorkObject,
        updated_at_ms: i64,
    ) {
        let objects = self.doc.get_map("objects");
        write_work_object_diff(&objects, prev, next);
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn upsert_objects_full<'a>(
        &self,
        list: impl IntoIterator<Item = &'a WorkObject>,
        updated_at_ms: i64,
    ) {
        let objects = self.doc.get_map("objects");
        for obj in list {
            write_work_object_diff(&objects, None, obj);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn update_object_positions<'a>(
        &self,
        list: impl IntoIterator<Item = &'a WorkObject>,
        updated_at_ms: i64,
    ) {
        let objects = self.doc.get_map("objects");
        for obj in list {
            if let Ok(om) = objects.ensure_mergeable_map(&obj.id) {
                let _ = om.insert("x", f64::from(obj.rect.x));
                let _ = om.insert("y", f64::from(obj.rect.y));
            }
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn toggle_checklist_item(
        &self,
        card_id: &str,
        item_id: &str,
        checked: bool,
        updated_at_ms: i64,
    ) {
        let objects = self.doc.get_map("objects");
        if let Ok(om) = objects.ensure_mergeable_map(card_id)
            && let Ok(items) = om.ensure_mergeable_map("items")
            && let Ok(im) = items.ensure_mergeable_map(item_id)
        {
            let _ = im.insert("checked", checked);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn set_table_cell(
        &self,
        card_id: &str,
        row: usize,
        col: usize,
        value: &str,
        updated_at_ms: i64,
    ) {
        let objects = self.doc.get_map("objects");
        if let Ok(om) = objects.ensure_mergeable_map(card_id)
            && let Ok(cells) = om.ensure_mergeable_map("cells")
        {
            let _ = cells.insert(&format!("{row}:{col}"), value);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn remove_objects_and_connectors(
        &self,
        obj_ids: &[EntityId],
        conn_ids: &[EntityId],
        updated_at_ms: i64,
    ) {
        let objects = self.doc.get_map("objects");
        for id in obj_ids {
            let _ = objects.delete(id);
        }
        let connectors = self.doc.get_map("connectors");
        for id in conn_ids {
            let _ = connectors.delete(id);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn upsert_connectors<'a>(
        &self,
        list: impl IntoIterator<Item = &'a WorkConnector>,
        updated_at_ms: i64,
    ) {
        let connectors = self.doc.get_map("connectors");
        for conn in list {
            write_connector(&connectors, conn);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn remove_connectors(&self, ids: &[EntityId], updated_at_ms: i64) {
        let connectors = self.doc.get_map("connectors");
        for id in ids {
            let _ = connectors.delete(id);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn upsert_strokes<'a>(
        &self,
        list: impl IntoIterator<Item = &'a InkStroke>,
        updated_at_ms: i64,
    ) {
        let strokes = self.doc.get_map("strokes");
        for s in list {
            write_stroke(&strokes, s);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    pub fn remove_strokes_and_connectors(
        &self,
        stroke_ids: &[EntityId],
        conn_ids: &[EntityId],
        updated_at_ms: i64,
    ) {
        let strokes = self.doc.get_map("strokes");
        for id in stroke_ids {
            let _ = strokes.delete(id);
        }
        let connectors = self.doc.get_map("connectors");
        for id in conn_ids {
            let _ = connectors.delete(id);
        }
        let meta = self.doc.get_map("meta");
        let _ = meta.insert("updated_at_ms", updated_at_ms);
        self.doc.commit();
    }

    /// O(1) single-object materialization directly from Loro so Undo/Redo on an edited card
    /// reflects concurrent peer edits merged into `LoroDoc` without rebuilding the full board.
    pub fn materialize_object(&self, id: &str) -> Option<WorkObject> {
        let objects = self.doc.get_map("objects");
        match objects.get(id)? {
            ValueOrContainer::Container(Container::Map(om)) => {
                let val = om.get_deep_value();
                if let LoroValue::Map(m) = &val {
                    read_work_object(id, m)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn materialize(&self, next_id_hint: u64) -> WorkDocument {
        let root = self.doc.get_deep_value();
        let meta_map = get_child_map(&root, "meta");

        let title = meta_map
            .and_then(|m| map_str(m, "title"))
            .unwrap_or_else(|| "Untitled Work".to_string());
        let created_at_ms = meta_map.and_then(|m| map_i64(m, "created_at_ms")).unwrap_or(0);
        let updated_at_ms = meta_map.and_then(|m| map_i64(m, "updated_at_ms")).unwrap_or(0);
        let grid_size = meta_map.and_then(|m| map_f32(m, "grid_size")).unwrap_or(24.0);
        let snap_to_grid = meta_map
            .and_then(|m| map_bool(m, "snap_to_grid"))
            .unwrap_or(true);

        let mut objects = BTreeMap::new();
        if let Some(objs_map) = get_child_map(&root, "objects") {
            for (key, val) in objs_map.iter() {
                if let LoroValue::Map(om) = val
                    && let Some(obj) = read_work_object(key, om)
                {
                    objects.insert(obj.id.clone(), obj);
                }
            }
        }

        let mut connectors = BTreeMap::new();
        if let Some(conns_map) = get_child_map(&root, "connectors") {
            for (key, val) in conns_map.iter() {
                if let LoroValue::Map(cm) = val {
                    let id = map_str(cm, "id").unwrap_or_else(|| key.clone());
                    let from_object_id = map_str(cm, "from_object_id").unwrap_or_default();
                    let to_object_id = map_str(cm, "to_object_id").unwrap_or_default();
                    if objects.contains_key(&from_object_id) && objects.contains_key(&to_object_id) {
                        connectors.insert(
                            id.clone(),
                            WorkConnector {
                                id,
                                from_object_id,
                                to_object_id,
                                label: map_str(cm, "label").unwrap_or_default(),
                                color: map_str(cm, "color")
                                    .unwrap_or_else(|| "#ffffff".to_string()),
                            },
                        );
                    }
                }
            }
        }

        let mut strokes = BTreeMap::new();
        if let Some(strokes_map) = get_child_map(&root, "strokes") {
            for (key, val) in strokes_map.iter() {
                if let LoroValue::Map(sm) = val {
                    let stroke = read_stroke(key, sm);
                    strokes.insert(stroke.id.clone(), stroke);
                }
            }
        }

        let peer_tag = self.peer_tag();
        let next_id = next_id_hint
            .max(max_seq_for_peer(
                &peer_tag,
                objects
                    .keys()
                    .map(String::as_str)
                    .chain(connectors.keys().map(String::as_str))
                    .chain(strokes.keys().map(String::as_str)),
            ) + 1)
            .max(1);

        WorkDocument {
            schema_version: WORK_SCHEMA_VERSION,
            title,
            created_at_ms,
            updated_at_ms,
            grid_size,
            snap_to_grid,
            objects,
            connectors,
            strokes,
            peer_tag,
            next_id,
        }
    }
}

// ---------------------------------------------------------------------------
// Internal Container Write / Read Helpers
// ---------------------------------------------------------------------------

fn write_note_page(pages_map: &LoroMap, page: &NotePage, order: i64) {
    let Ok(pm) = pages_map.ensure_mergeable_map(&page.id) else {
        return;
    };
    let _ = pm.insert("id", page.id.as_str());
    let _ = pm.insert("order", order);
    let _ = pm.insert("width", f64::from(page.width));
    let _ = pm.insert("height", f64::from(page.height));
    match page.background {
        PageBackground::Blank => {
            let _ = pm.insert("bg_type", "blank");
        }
        PageBackground::Grid { spacing } => {
            let _ = pm.insert("bg_type", "grid");
            let _ = pm.insert("bg_spacing", f64::from(spacing));
        }
        PageBackground::Ruled { spacing } => {
            let _ = pm.insert("bg_type", "ruled");
            let _ = pm.insert("bg_spacing", f64::from(spacing));
        }
        PageBackground::Dotted { spacing } => {
            let _ = pm.insert("bg_type", "dotted");
            let _ = pm.insert("bg_spacing", f64::from(spacing));
        }
        PageBackground::PdfPage { pdf_page_index } => {
            let _ = pm.insert("bg_type", "pdf_page");
            let _ = pm.insert("bg_pdf_index", i64::from(pdf_page_index));
        }
    }
}

fn write_stroke(strokes_map: &LoroMap, stroke: &InkStroke) {
    let Ok(sm) = strokes_map.ensure_mergeable_map(&stroke.id) else {
        return;
    };
    let _ = sm.insert("id", stroke.id.as_str());
    let _ = sm.insert("page_id", stroke.page_id.as_str());
    let _ = sm.insert("pen", stroke.pen.as_str());
    let _ = sm.insert("color", stroke.color.as_str());
    let _ = sm.insert("width", f64::from(stroke.width));
    let _ = sm.insert("opacity", f64::from(stroke.opacity));
    let _ = sm.insert("z_index", i64::from(stroke.z_index));
    if let Ok(pts_json) = serde_json::to_string(&stroke.points) {
        let _ = sm.insert("points_json", pts_json);
    }
    if let Ok(bbox_json) = serde_json::to_string(&stroke.bbox) {
        let _ = sm.insert("bbox_json", bbox_json);
    }
}

fn read_stroke(key: &str, sm: &LoroMapValue) -> InkStroke {
    let id = map_str(sm, "id").unwrap_or_else(|| key.to_string());
    let page_id = map_str(sm, "page_id").unwrap_or_else(|| WORK_BOARD_PAGE_ID.to_string());
    let pen = map_str(sm, "pen")
        .map(|s| PenKind::from_str_lossy(&s))
        .unwrap_or_default();
    let color = map_str(sm, "color").unwrap_or_else(|| "#111111".to_string());
    let width = map_f32(sm, "width").unwrap_or(2.5);
    let opacity = map_f32(sm, "opacity").unwrap_or(1.0);
    let z_index = map_i64(sm, "z_index").unwrap_or(0) as i32;
    let points: Vec<StrokePoint> = map_str(sm, "points_json")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let bbox: Option<Rect2D> = map_str(sm, "bbox_json").and_then(|s| serde_json::from_str(&s).ok());
    let mut stroke = InkStroke {
        id,
        page_id,
        pen,
        color,
        width,
        opacity,
        z_index,
        points,
        bbox: bbox.unwrap_or(Rect2D {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        }),
    };
    if bbox.is_none() {
        stroke.recompute_bbox();
    }
    stroke
}

fn write_connector(conns_map: &LoroMap, conn: &WorkConnector) {
    let Ok(cm) = conns_map.ensure_mergeable_map(&conn.id) else {
        return;
    };
    let _ = cm.insert("id", conn.id.as_str());
    let _ = cm.insert("from_object_id", conn.from_object_id.as_str());
    let _ = cm.insert("to_object_id", conn.to_object_id.as_str());
    let _ = cm.insert("label", conn.label.as_str());
    let _ = cm.insert("color", conn.color.as_str());
}

fn update_text_field(parent: &LoroMap, key: &str, prev: Option<&str>, next: &str) {
    if prev == Some(next) {
        return;
    }
    if let Ok(txt) = parent.ensure_mergeable_text(key) {
        let _ = txt.update(next, UpdateOptions::default());
    }
}

fn write_work_object_diff(objects_map: &LoroMap, prev: Option<&WorkObject>, next: &WorkObject) {
    let Ok(om) = objects_map.ensure_mergeable_map(&next.id) else {
        return;
    };

    let same_kind = prev.is_some_and(|p| p.kind.kind_tag() == next.kind.kind_tag());
    if prev.is_none() {
        let _ = om.insert("id", next.id.as_str());
        let _ = om.insert("kind_type", next.kind.kind_tag());
    } else if !same_kind {
        let _ = om.insert("kind_type", next.kind.kind_tag());
    }

    if prev.is_none_or(|p| (p.rect.x - next.rect.x).abs() > f32::EPSILON) {
        let _ = om.insert("x", f64::from(next.rect.x));
    }
    if prev.is_none_or(|p| (p.rect.y - next.rect.y).abs() > f32::EPSILON) {
        let _ = om.insert("y", f64::from(next.rect.y));
    }
    if prev.is_none_or(|p| (p.rect.width - next.rect.width).abs() > f32::EPSILON) {
        let _ = om.insert("width", f64::from(next.rect.width));
    }
    if prev.is_none_or(|p| (p.rect.height - next.rect.height).abs() > f32::EPSILON) {
        let _ = om.insert("height", f64::from(next.rect.height));
    }
    if prev.is_none_or(|p| p.z_index != next.z_index) {
        let _ = om.insert("z_index", i64::from(next.z_index));
    }
    if prev.is_none_or(|p| p.locked != next.locked) {
        let _ = om.insert("locked", next.locked);
    }
    if prev.is_none_or(|p| p.visible != next.visible) {
        let _ = om.insert("visible", next.visible);
    }

    let prev_kind = prev.filter(|_| same_kind).map(|p| &p.kind);

    match &next.kind {
        WorkObjectKind::PostIt { title, body, color } => {
            let (pt, pb, pc) = match prev_kind {
                Some(WorkObjectKind::PostIt { title, body, color }) => {
                    (Some(title.as_str()), Some(body.as_str()), Some(color.as_str()))
                }
                _ => (None, None, None),
            };
            update_text_field(&om, "title", pt, title);
            update_text_field(&om, "body", pb, body);
            if pc != Some(color.as_str()) {
                let _ = om.insert("color", color.as_str());
            }
        }
        WorkObjectKind::Checklist { title, items } => {
            let (pt, old_items) = match prev_kind {
                Some(WorkObjectKind::Checklist { title, items }) => {
                    (Some(title.as_str()), Some(items.as_slice()))
                }
                _ => (None, None),
            };
            update_text_field(&om, "title", pt, title);

            if let Ok(items_map) = om.ensure_mergeable_map("items") {
                let old_by_id: HashMap<&str, (usize, &ChecklistItem)> = old_items
                    .unwrap_or(&[])
                    .iter()
                    .enumerate()
                    .map(|(i, it)| (it.id.as_str(), (i, it)))
                    .collect();
                let next_ids: HashSet<&str> = items.iter().map(|it| it.id.as_str()).collect();

                // Delete only items that were removed locally
                if let Some(prev_slice) = old_items {
                    for old in prev_slice {
                        if !next_ids.contains(old.id.as_str()) {
                            let _ = items_map.delete(&old.id);
                        }
                    }
                }

                // Upsert only changed/new fields per item so concurrent peers never clobber!
                for (idx, item) in items.iter().enumerate() {
                    let old = old_by_id.get(item.id.as_str()).copied();
                    if let Ok(im) = items_map.ensure_mergeable_map(&item.id) {
                        if old.is_none() {
                            let _ = im.insert("id", item.id.as_str());
                            let _ = im.insert("order", idx as i64);
                            let _ = im.insert("text", item.text.as_str());
                            let _ = im.insert("checked", item.checked);
                        } else if let Some((old_idx, old_item)) = old {
                            if old_idx != idx {
                                let _ = im.insert("order", idx as i64);
                            }
                            if old_item.text != item.text {
                                let _ = im.insert("text", item.text.as_str());
                            }
                            if old_item.checked != item.checked {
                                let _ = im.insert("checked", item.checked);
                            }
                        }
                    }
                }
            }
        }
        WorkObjectKind::Table {
            title,
            headers,
            rows,
        } => {
            let (pt, old_headers, old_rows) = match prev_kind {
                Some(WorkObjectKind::Table {
                    title,
                    headers,
                    rows,
                }) => (
                    Some(title.as_str()),
                    Some(headers.as_slice()),
                    Some(rows.as_slice()),
                ),
                _ => (None, None, None),
            };
            update_text_field(&om, "title", pt, title);

            if old_headers.is_none_or(|oh| oh.len() != headers.len()) {
                let _ = om.insert("col_count", headers.len() as i64);
            }
            if old_rows.is_none_or(|or| or.len() != rows.len()) {
                let _ = om.insert("row_count", rows.len() as i64);
            }

            if let Ok(hdr_map) = om.ensure_mergeable_map("headers") {
                if let Some(oh) = old_headers
                    && oh.len() > headers.len()
                {
                    for ci in headers.len()..oh.len() {
                        let _ = hdr_map.delete(&ci.to_string());
                    }
                }
                for (ci, h) in headers.iter().enumerate() {
                    let unchanged = old_headers
                        .and_then(|oh| oh.get(ci))
                        .is_some_and(|prev_h| prev_h == h);
                    if !unchanged {
                        let _ = hdr_map.insert(&ci.to_string(), h.as_str());
                    }
                }
            }

            if let Ok(cell_map) = om.ensure_mergeable_map("cells") {
                if let Some(or) = old_rows {
                    let old_col_max = old_headers
                        .map_or(0, |oh| oh.len())
                        .max(or.iter().map(Vec::len).max().unwrap_or(0));
                    for ri in 0..or.len() {
                        let new_row_len = rows.get(ri).map_or(0, Vec::len);
                        for ci in 0..old_col_max {
                            if ri >= rows.len() || ci >= new_row_len {
                                let _ = cell_map.delete(&format!("{ri}:{ci}"));
                            }
                        }
                    }
                }
                for (ri, row) in rows.iter().enumerate() {
                    for (ci, val) in row.iter().enumerate() {
                        let unchanged = old_rows
                            .and_then(|or| or.get(ri))
                            .and_then(|r| r.get(ci))
                            .is_some_and(|prev_v| prev_v == val);
                        if !unchanged {
                            let _ = cell_map.insert(&format!("{ri}:{ci}"), val.as_str());
                        }
                    }
                }
            }
        }
        WorkObjectKind::Calendar {
            title,
            year,
            month,
            events,
        } => {
            let (pt, py, pm, old_events) = match prev_kind {
                Some(WorkObjectKind::Calendar {
                    title,
                    year,
                    month,
                    events,
                }) => (
                    Some(title.as_str()),
                    Some(*year),
                    Some(*month),
                    Some(events.as_slice()),
                ),
                _ => (None, None, None, None),
            };
            update_text_field(&om, "title", pt, title);
            if py != Some(*year) {
                let _ = om.insert("year", i64::from(*year));
            }
            if pm != Some(*month) {
                let _ = om.insert("month", i64::from(*month));
            }
            if let Ok(ev_map) = om.ensure_mergeable_map("events") {
                let old_by_id: HashMap<&str, &CalendarEvent> = old_events
                    .unwrap_or(&[])
                    .iter()
                    .map(|e| (e.id.as_str(), e))
                    .collect();
                let next_ids: HashSet<&str> = events.iter().map(|e| e.id.as_str()).collect();
                if let Some(prev_slice) = old_events {
                    for old in prev_slice {
                        if !next_ids.contains(old.id.as_str()) {
                            let _ = ev_map.delete(&old.id);
                        }
                    }
                }
                for ev in events {
                    let old = old_by_id.get(ev.id.as_str()).copied();
                    if let Ok(em) = ev_map.ensure_mergeable_map(&ev.id) {
                        if old.is_none() {
                            let _ = em.insert("id", ev.id.as_str());
                            let _ = em.insert("day", i64::from(ev.day));
                            let _ = em.insert("label", ev.label.as_str());
                        } else if let Some(prev_ev) = old {
                            if prev_ev.day != ev.day {
                                let _ = em.insert("day", i64::from(ev.day));
                            }
                            if prev_ev.label != ev.label {
                                let _ = em.insert("label", ev.label.as_str());
                            }
                        }
                    }
                }
            }
        }
        WorkObjectKind::Link {
            url,
            title,
            description,
        } => {
            let (pu, pt, pd) = match prev_kind {
                Some(WorkObjectKind::Link {
                    url,
                    title,
                    description,
                }) => (
                    Some(url.as_str()),
                    Some(title.as_str()),
                    Some(description.as_str()),
                ),
                _ => (None, None, None),
            };
            if pu != Some(url.as_str()) {
                let _ = om.insert("url", url.as_str());
            }
            update_text_field(&om, "title", pt, title);
            update_text_field(&om, "description", pd, description);
        }
        WorkObjectKind::Photo {
            asset_name,
            caption,
        } => {
            let (pa, pc) = match prev_kind {
                Some(WorkObjectKind::Photo {
                    asset_name,
                    caption,
                }) => (Some(asset_name.as_str()), Some(caption.as_str())),
                _ => (None, None),
            };
            if pa != Some(asset_name.as_str()) {
                let _ = om.insert("asset_name", asset_name.as_str());
            }
            update_text_field(&om, "caption", pc, caption);
        }
        WorkObjectKind::Folder {
            title,
            child_ids,
            collapsed,
        } => {
            let (pt, pc, old_children) = match prev_kind {
                Some(WorkObjectKind::Folder {
                    title,
                    child_ids,
                    collapsed,
                }) => (
                    Some(title.as_str()),
                    Some(*collapsed),
                    Some(child_ids.as_slice()),
                ),
                _ => (None, None, None),
            };
            update_text_field(&om, "title", pt, title);
            if pc != Some(*collapsed) {
                let _ = om.insert("collapsed", *collapsed);
            }
            if let Ok(children_map) = om.ensure_mergeable_map("child_ids") {
                let old_set: HashSet<&str> = old_children
                    .unwrap_or(&[])
                    .iter()
                    .map(String::as_str)
                    .collect();
                let next_set: HashSet<&str> = child_ids.iter().map(String::as_str).collect();
                for &cid in &old_set {
                    if !next_set.contains(cid) {
                        let _ = children_map.delete(cid);
                    }
                }
                for cid in child_ids {
                    if !old_set.contains(cid.as_str()) {
                        let _ = children_map.insert(cid, true);
                    }
                }
            }
        }
        WorkObjectKind::NoteImport { note_title, import } => {
            let (pt, pi) = match prev_kind {
                Some(WorkObjectKind::NoteImport { note_title, import }) => {
                    (Some(note_title.as_str()), Some(import))
                }
                _ => (None, None),
            };
            if pt != Some(note_title.as_str()) {
                let _ = om.insert("note_title", note_title.as_str());
            }
            if pi != Some(import)
                && let Ok(json) = serde_json::to_string(import)
            {
                let _ = om.insert("import_json", json);
            }
        }
    }
}

fn read_work_object(key: &str, om: &LoroMapValue) -> Option<WorkObject> {
    let kind_type = map_str(om, "kind_type")?;
    let id = map_str(om, "id").unwrap_or_else(|| key.to_string());
    let rect = Rect2D {
        x: map_f32(om, "x").unwrap_or(0.0),
        y: map_f32(om, "y").unwrap_or(0.0),
        width: map_f32(om, "width").unwrap_or(240.0),
        height: map_f32(om, "height").unwrap_or(168.0),
    };
    let z_index = map_i64(om, "z_index").unwrap_or(0) as i32;
    let locked = map_bool(om, "locked").unwrap_or(false);
    let visible = map_bool(om, "visible").unwrap_or(true);

    let kind = match kind_type.as_str() {
        "post_it" => WorkObjectKind::PostIt {
            title: map_str(om, "title").unwrap_or_default(),
            body: map_str(om, "body").unwrap_or_default(),
            color: map_str(om, "color").unwrap_or_else(|| "#18181b".to_string()),
        },
        "checklist" => {
            let title = map_str(om, "title").unwrap_or_default();
            let mut items_with_order: Vec<(i64, ChecklistItem)> = Vec::new();
            if let Some(LoroValue::Map(im_root)) = om.get("items") {
                for (ikey, ival) in im_root.iter() {
                    if let LoroValue::Map(im) = ival {
                        let order = map_i64(im, "order").unwrap_or(0);
                        let item_id = map_str(im, "id").unwrap_or_else(|| ikey.clone());
                        let text = map_str(im, "text").unwrap_or_default();
                        let checked = map_bool(im, "checked").unwrap_or(false);
                        items_with_order.push((
                            order,
                            ChecklistItem {
                                id: item_id,
                                text,
                                checked,
                            },
                        ));
                    }
                }
            }
            items_with_order
                .sort_by(|(oa, a), (ob, b)| oa.cmp(ob).then_with(|| a.id.cmp(&b.id)));
            WorkObjectKind::Checklist {
                title,
                items: items_with_order.into_iter().map(|(_, it)| it).collect(),
            }
        }
        "table" => {
            let title = map_str(om, "title").unwrap_or_default();
            let col_count = map_i64(om, "col_count").unwrap_or(1).clamp(1, 32) as usize;
            let row_count = map_i64(om, "row_count").unwrap_or(1).clamp(1, 200) as usize;
            let mut headers = Vec::with_capacity(col_count);
            let hdr_map = match om.get("headers") {
                Some(LoroValue::Map(m)) => Some(m),
                _ => None,
            };
            for ci in 0..col_count {
                let h = hdr_map
                    .and_then(|m| map_str(m, &ci.to_string()))
                    .unwrap_or_else(|| format!("Col {}", ci + 1));
                headers.push(h);
            }
            let cell_map = match om.get("cells") {
                Some(LoroValue::Map(m)) => Some(m),
                _ => None,
            };
            let mut rows = Vec::with_capacity(row_count);
            for ri in 0..row_count {
                let mut row = Vec::with_capacity(col_count);
                for ci in 0..col_count {
                    let cell = cell_map
                        .and_then(|m| map_str(m, &format!("{ri}:{ci}")))
                        .unwrap_or_default();
                    row.push(cell);
                }
                rows.push(row);
            }
            WorkObjectKind::Table {
                title,
                headers,
                rows,
            }
        }
        "calendar" => {
            let title = map_str(om, "title").unwrap_or_default();
            let year = map_i64(om, "year").unwrap_or(2026) as i32;
            let month = map_i64(om, "month").unwrap_or(1).clamp(1, 12) as u8;
            let mut events = Vec::new();
            if let Some(LoroValue::Map(ev_root)) = om.get("events") {
                for (ekey, eval) in ev_root.iter() {
                    if let LoroValue::Map(em) = eval {
                        events.push(CalendarEvent {
                            id: map_str(em, "id").unwrap_or_else(|| ekey.clone()),
                            day: map_i64(em, "day").unwrap_or(1).clamp(1, 31) as u8,
                            label: map_str(em, "label").unwrap_or_default(),
                        });
                    }
                }
            }
            events.sort_by(|a, b| a.day.cmp(&b.day).then_with(|| a.id.cmp(&b.id)));
            WorkObjectKind::Calendar {
                title,
                year,
                month,
                events,
            }
        }
        "link" => WorkObjectKind::Link {
            url: map_str(om, "url").unwrap_or_default(),
            title: map_str(om, "title").unwrap_or_default(),
            description: map_str(om, "description").unwrap_or_default(),
        },
        "photo" => WorkObjectKind::Photo {
            asset_name: map_str(om, "asset_name").unwrap_or_default(),
            caption: map_str(om, "caption").unwrap_or_default(),
        },
        "folder" => {
            let mut child_ids = Vec::new();
            if let Some(LoroValue::Map(cm)) = om.get("child_ids") {
                for (cid, val) in cm.iter() {
                    if matches!(val, LoroValue::Bool(true)) {
                        child_ids.push(cid.clone());
                    }
                }
            }
            child_ids.sort();
            WorkObjectKind::Folder {
                title: map_str(om, "title").unwrap_or_default(),
                child_ids,
                collapsed: map_bool(om, "collapsed").unwrap_or(false),
            }
        }
        "note_import" => {
            let note_title = map_str(om, "note_title").unwrap_or_default();
            let import: NoteImportMode = map_str(om, "import_json")
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(NoteImportMode::PathRef {
                    path: String::new(),
                });
            WorkObjectKind::NoteImport { note_title, import }
        }
        _ => return None,
    };

    Some(WorkObject {
        id,
        rect,
        z_index,
        locked,
        visible,
        kind,
    })
}

fn get_child_map<'a>(root: &'a LoroValue, key: &str) -> Option<&'a LoroMapValue> {
    let LoroValue::Map(m) = root else {
        return None;
    };
    match m.get(key) {
        Some(LoroValue::Map(child)) => Some(child),
        _ => None,
    }
}

fn map_str(m: &LoroMapValue, key: &str) -> Option<String> {
    match m.get(key)? {
        LoroValue::String(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn map_i64(m: &LoroMapValue, key: &str) -> Option<i64> {
    match m.get(key)? {
        LoroValue::I64(n) => Some(*n),
        LoroValue::Double(d) => Some(*d as i64),
        _ => None,
    }
}

fn map_f32(m: &LoroMapValue, key: &str) -> Option<f32> {
    match m.get(key)? {
        LoroValue::Double(d) => Some(*d as f32),
        LoroValue::I64(n) => Some(*n as f32),
        _ => None,
    }
}

fn map_bool(m: &LoroMapValue, key: &str) -> Option<bool> {
    match m.get(key)? {
        LoroValue::Bool(b) => Some(*b),
        _ => None,
    }
}

fn max_seq_for_peer<'a>(peer_tag: &str, ids: impl Iterator<Item = &'a str>) -> u64 {
    let mut max_seq = 0u64;
    for id in ids {
        if let Some((tag, seq_str)) = id.split_once(':')
            && tag == peer_tag
            && let Ok(seq) = seq_str.parse::<u64>()
        {
            max_seq = max_seq.max(seq);
        }
    }
    max_seq
}
