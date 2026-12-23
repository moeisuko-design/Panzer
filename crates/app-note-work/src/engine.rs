use std::collections::{BTreeSet, HashSet};

use app_core::{CoreCommand, Point2D, Rect2D};

use crate::crdt::{CrdtResult, NoteCrdt, WorkCrdt};
use crate::schema::{
    EntityId, InkStroke, NoteDocument, NotePage, PageBackground, PenKind, WORK_BOARD_PAGE_ID,
    WorkConnector, WorkDocument, WorkObject, WorkObjectKind,
};
use crate::spatial::{EntityKind, SpatialIndex};

const MAX_UNDO_STEPS: usize = 100;

// ---------------------------------------------------------------------------
// NoteEngine — Stateful `.note` runtime backed by `NoteCrdt` + `SpatialIndex`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum NoteUndoOp {
    AddStroke(InkStroke),
    RemoveStrokes(Vec<InkStroke>),
    TranslateStrokes { ids: Vec<EntityId>, dx: f32, dy: f32 },
}

pub struct NoteEngine {
    pub doc: NoteDocument,
    pub crdt: NoteCrdt,
    pub spatial: SpatialIndex,
    pub active_page_id: EntityId,
    pub active_pen: PenKind,
    pub active_color: String,
    pub active_width: f32,
    pub selected_stroke_ids: BTreeSet<EntityId>,
    pub active_lasso: Vec<Point2D>,
    in_progress_stroke_id: Option<EntityId>,
    undo_stack: Vec<NoteUndoOp>,
    redo_stack: Vec<NoteUndoOp>,
    pub dirty: bool,
}

impl NoteEngine {
    pub fn new(mut doc: NoteDocument) -> Self {
        let crdt = NoteCrdt::from_document(&doc);
        doc.set_peer_tag(crdt.peer_tag());
        Self::from_parts(doc, crdt)
    }

    pub fn from_crdt_snapshot(bytes: &[u8]) -> CrdtResult<Self> {
        let crdt = NoteCrdt::from_snapshot_bytes(bytes)?;
        let doc = crdt.materialize(1);
        Ok(Self::from_parts(doc, crdt))
    }

    fn from_parts(doc: NoteDocument, crdt: NoteCrdt) -> Self {
        let active_page_id = doc
            .pages
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "1".to_string());
        let mut spatial = SpatialIndex::new();
        spatial.rebuild_from_note(&doc);
        Self {
            doc,
            crdt,
            spatial,
            active_page_id,
            active_pen: PenKind::Ballpoint,
            active_color: "#111111".to_string(),
            active_width: 2.5,
            selected_stroke_ids: BTreeSet::new(),
            active_lasso: Vec::new(),
            in_progress_stroke_id: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
        }
    }

    pub fn peer_id(&self) -> u64 {
        self.crdt.peer_id()
    }

    pub fn version_vector_bytes(&self) -> Vec<u8> {
        self.crdt.version_vector_bytes()
    }

    pub fn export_crdt_snapshot(&self) -> CrdtResult<Vec<u8>> {
        self.crdt.export_snapshot()
    }

    pub fn export_crdt_updates_since(&self, vv_bytes: &[u8]) -> CrdtResult<Vec<u8>> {
        self.crdt.export_updates_since(vv_bytes)
    }

    /// Merges remote `loro` CRDT updates (or a snapshot) from a peer, refreshes the materialized
    /// document and `SpatialIndex`, and preserves local selection where strokes still exist.
    pub fn apply_remote_crdt_bytes(&mut self, bytes: &[u8]) -> CrdtResult<()> {
        self.crdt.import_bytes(bytes)?;
        let next_hint = self.doc.next_id;
        self.doc = self.crdt.materialize(next_hint);
        self.spatial.rebuild_from_note(&self.doc);
        self.selected_stroke_ids
            .retain(|id| self.doc.strokes.contains_key(id));
        if !self.doc.pages.iter().any(|p| p.id == self.active_page_id)
            && let Some(first) = self.doc.pages.first()
        {
            self.active_page_id = first.id.clone();
        }
        self.dirty = true;
        Ok(())
    }

    pub fn add_page(&mut self, width: f32, height: f32, background: PageBackground) -> NotePage {
        let order = self.doc.pages.len() as i64;
        let id = self.doc.add_page(width, height, background);
        let page = self
            .doc
            .pages
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .expect("page just inserted");
        self.crdt.upsert_page(&page, order, self.doc.updated_at_ms);
        self.dirty = true;
        page
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Bounding box enclosing all currently lasso-selected strokes (for `hit_lasso_bounds`).
    pub fn selection_bounds(&self) -> Option<Rect2D> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut found = false;

        for id in &self.selected_stroke_ids {
            if let Some(stroke) = self.doc.strokes.get(id) {
                found = true;
                min_x = min_x.min(stroke.bbox.x);
                min_y = min_y.min(stroke.bbox.y);
                max_x = max_x.max(stroke.bbox.x + stroke.bbox.width);
                max_y = max_y.max(stroke.bbox.y + stroke.bbox.height);
            }
        }
        found.then_some(Rect2D {
            x: min_x,
            y: min_y,
            width: max_x - min_x,
            height: max_y - min_y,
        })
    }

    pub fn apply_command(&mut self, cmd: CoreCommand) {
        match cmd {
            CoreCommand::DrawStrokeBegin { stroke_id, start } => {
                let id = if stroke_id.is_empty()
                    || stroke_id == "0"
                    || self.doc.strokes.contains_key(&stroke_id)
                {
                    self.doc.alloc_id()
                } else {
                    stroke_id
                };
                let z = self
                    .doc
                    .strokes
                    .values()
                    .map(|s| s.z_index)
                    .max()
                    .unwrap_or(0)
                    + 1;
                let stroke = InkStroke::new(
                    id.clone(),
                    self.active_page_id.clone(),
                    self.active_pen,
                    self.active_color.clone(),
                    self.active_width,
                    z,
                    start,
                );
                self.spatial.upsert_stroke(&stroke);
                self.doc.strokes.insert(id.clone(), stroke);
                self.in_progress_stroke_id = Some(id);
                self.selected_stroke_ids.clear();
                self.dirty = true;
            }
            CoreCommand::DrawStrokePoints { stroke_id, points } => {
                let target_id = self
                    .in_progress_stroke_id
                    .as_deref()
                    .unwrap_or(stroke_id.as_str())
                    .to_string();
                if let Some(stroke) = self.doc.strokes.get_mut(&target_id) {
                    stroke.push_points(&points);
                    self.spatial.upsert_stroke(stroke);
                    self.dirty = true;
                }
            }
            CoreCommand::DrawStrokeEnd { stroke_id } => {
                let target_id = self.in_progress_stroke_id.take().unwrap_or(stroke_id);
                if let Some(stroke) = self.doc.strokes.get(&target_id).cloned() {
                    self.doc.touch();
                    self.crdt.upsert_stroke(&stroke, self.doc.updated_at_ms);
                    self.push_undo(NoteUndoOp::AddStroke(stroke));
                }
            }
            CoreCommand::EraseAt { pos, radius } => {
                let hit_ids = self.spatial.query_eraser_strokes(
                    &self.active_page_id,
                    pos,
                    radius,
                    &self.doc.strokes,
                );
                if hit_ids.is_empty() {
                    return;
                }
                let mut removed = Vec::with_capacity(hit_ids.len());
                let mut removed_ids = Vec::with_capacity(hit_ids.len());
                let mut spatial_keys = Vec::with_capacity(hit_ids.len());
                for id in hit_ids {
                    self.selected_stroke_ids.remove(&id);
                    if let Some(stroke) = self.doc.strokes.remove(&id) {
                        spatial_keys.push((EntityKind::Stroke, id.clone()));
                        removed_ids.push(id);
                        removed.push(stroke);
                    }
                }
                self.spatial.remove_batch(&spatial_keys);
                if !removed.is_empty() {
                    self.doc.touch();
                    self.crdt
                        .remove_strokes(&removed_ids, self.doc.updated_at_ms);
                    self.push_undo(NoteUndoOp::RemoveStrokes(removed));
                    self.dirty = true;
                }
            }
            CoreCommand::LassoBegin { start } => {
                self.active_lasso.clear();
                self.active_lasso.push(start);
                self.selected_stroke_ids.clear();
            }
            CoreCommand::LassoPoints { points } => {
                self.active_lasso.extend(points);
            }
            CoreCommand::LassoEnd => {
                let hits = self.spatial.query_lasso_strokes(
                    &self.active_page_id,
                    &self.active_lasso,
                    &self.doc.strokes,
                );
                self.selected_stroke_ids = hits.into_iter().collect();
                self.active_lasso.clear();
            }
            CoreCommand::TranslateSelection { dx, dy } => {
                if self.selected_stroke_ids.is_empty() || (dx == 0.0 && dy == 0.0) {
                    return;
                }
                let ids: Vec<EntityId> = self.selected_stroke_ids.iter().cloned().collect();
                self.translate_strokes_raw(&ids, dx, dy);
                self.doc.touch();
                self.sync_strokes_to_crdt(&ids);
                // Coalesce consecutive drags of the same selection into one Undo step.
                if let Some(NoteUndoOp::TranslateStrokes {
                    ids: prev_ids,
                    dx: prev_dx,
                    dy: prev_dy,
                }) = self.undo_stack.last_mut()
                    && *prev_ids == ids
                {
                    *prev_dx += dx;
                    *prev_dy += dy;
                    self.redo_stack.clear();
                } else {
                    self.push_undo(NoteUndoOp::TranslateStrokes { ids, dx, dy });
                }
                self.dirty = true;
            }
            CoreCommand::DeselectAll => {
                self.selected_stroke_ids.clear();
                self.active_lasso.clear();
            }
            CoreCommand::Undo => {
                self.undo();
            }
            CoreCommand::Redo => {
                self.redo();
            }
            _ => {}
        }
    }

    /// Commits a complete stroke atomically and returns the finalized `InkStroke` (for Delta IPC).
    pub fn commit_stroke_batch(
        &mut self,
        page_id: &str,
        points: &[app_core::StrokePoint],
    ) -> Option<InkStroke> {
        let (&first, rest) = points.split_first()?;
        self.active_page_id = page_id.to_string();
        let id = self.doc.alloc_id();
        self.apply_command(CoreCommand::DrawStrokeBegin {
            stroke_id: id.clone(),
            start: first,
        });
        if !rest.is_empty() {
            self.apply_command(CoreCommand::DrawStrokePoints {
                stroke_id: id.clone(),
                points: rest.to_vec(),
            });
        }
        self.apply_command(CoreCommand::DrawStrokeEnd {
            stroke_id: id.clone(),
        });
        self.doc.strokes.get(&id).cloned()
    }

    /// Erases strokes intersecting `(pos, radius)` on `page_id` and returns the erased stroke IDs.
    pub fn erase_at_returning_ids(
        &mut self,
        page_id: &str,
        pos: Point2D,
        radius: f32,
    ) -> Vec<EntityId> {
        self.active_page_id = page_id.to_string();
        let hit_ids = self
            .spatial
            .query_eraser_strokes(page_id, pos, radius, &self.doc.strokes);
        if hit_ids.is_empty() {
            return Vec::new();
        }
        let mut removed = Vec::with_capacity(hit_ids.len());
        let mut removed_ids = Vec::with_capacity(hit_ids.len());
        let mut spatial_keys = Vec::with_capacity(hit_ids.len());
        for id in hit_ids {
            self.selected_stroke_ids.remove(&id);
            if let Some(stroke) = self.doc.strokes.remove(&id) {
                spatial_keys.push((EntityKind::Stroke, id.clone()));
                removed_ids.push(id);
                removed.push(stroke);
            }
        }
        self.spatial.remove_batch(&spatial_keys);
        if !removed.is_empty() {
            self.doc.touch();
            self.crdt
                .remove_strokes(&removed_ids, self.doc.updated_at_ms);
            self.push_undo(NoteUndoOp::RemoveStrokes(removed));
            self.dirty = true;
        }
        removed_ids
    }

    /// Removes and returns all currently lasso-selected strokes (Circle-to-cut), undoable.
    pub fn cut_selection(&mut self) -> Vec<InkStroke> {
        let ids: Vec<EntityId> = self.selected_stroke_ids.iter().cloned().collect();
        self.selected_stroke_ids.clear();
        let mut removed = Vec::with_capacity(ids.len());
        let mut removed_ids = Vec::with_capacity(ids.len());
        let mut spatial_keys = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(stroke) = self.doc.strokes.remove(&id) {
                spatial_keys.push((EntityKind::Stroke, id.clone()));
                removed_ids.push(id);
                removed.push(stroke);
            }
        }
        self.spatial.remove_batch(&spatial_keys);
        if !removed.is_empty() {
            self.doc.touch();
            self.crdt
                .remove_strokes(&removed_ids, self.doc.updated_at_ms);
            self.push_undo(NoteUndoOp::RemoveStrokes(removed.clone()));
            self.dirty = true;
        }
        removed
    }

    pub fn undo(&mut self) -> bool {
        let Some(op) = self.undo_stack.pop() else {
            return false;
        };
        self.doc.touch();
        match &op {
            NoteUndoOp::AddStroke(stroke) => {
                self.doc.strokes.remove(&stroke.id);
                self.spatial.remove(EntityKind::Stroke, &stroke.id);
                self.selected_stroke_ids.remove(&stroke.id);
                self.crdt
                    .remove_strokes(std::slice::from_ref(&stroke.id), self.doc.updated_at_ms);
            }
            NoteUndoOp::RemoveStrokes(strokes) => {
                for s in strokes {
                    self.doc.strokes.insert(s.id.clone(), s.clone());
                }
                self.spatial.upsert_strokes_batch(strokes.iter());
                self.crdt
                    .upsert_strokes(strokes.iter(), self.doc.updated_at_ms);
            }
            NoteUndoOp::TranslateStrokes { ids, dx, dy } => {
                self.translate_strokes_raw(ids, -dx, -dy);
                self.sync_strokes_to_crdt(ids);
            }
        }
        self.redo_stack.push(op);
        self.dirty = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(op) = self.redo_stack.pop() else {
            return false;
        };
        self.doc.touch();
        match &op {
            NoteUndoOp::AddStroke(stroke) => {
                self.spatial.upsert_stroke(stroke);
                self.doc.strokes.insert(stroke.id.clone(), stroke.clone());
                self.crdt.upsert_stroke(stroke, self.doc.updated_at_ms);
            }
            NoteUndoOp::RemoveStrokes(strokes) => {
                let mut keys = Vec::with_capacity(strokes.len());
                let mut ids = Vec::with_capacity(strokes.len());
                for s in strokes {
                    self.doc.strokes.remove(&s.id);
                    keys.push((EntityKind::Stroke, s.id.clone()));
                    ids.push(s.id.clone());
                    self.selected_stroke_ids.remove(&s.id);
                }
                self.spatial.remove_batch(&keys);
                self.crdt.remove_strokes(&ids, self.doc.updated_at_ms);
            }
            NoteUndoOp::TranslateStrokes { ids, dx, dy } => {
                self.translate_strokes_raw(ids, *dx, *dy);
                self.sync_strokes_to_crdt(ids);
            }
        }
        self.undo_stack.push(op);
        self.dirty = true;
        true
    }

    fn translate_strokes_raw(&mut self, ids: &[EntityId], dx: f32, dy: f32) {
        let mut updated_ids = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(stroke) = self.doc.strokes.get_mut(id) {
                stroke.translate(dx, dy);
                updated_ids.push(id.as_str());
            }
        }
        let refs: Vec<&InkStroke> = updated_ids
            .iter()
            .filter_map(|id| self.doc.strokes.get(*id))
            .collect();
        self.spatial.upsert_strokes_batch(refs);
    }

    fn sync_strokes_to_crdt(&self, ids: &[EntityId]) {
        let refs: Vec<&InkStroke> = ids.iter().filter_map(|id| self.doc.strokes.get(id)).collect();
        if !refs.is_empty() {
            self.crdt.upsert_strokes(refs, self.doc.updated_at_ms);
        }
    }

    fn push_undo(&mut self, op: NoteUndoOp) {
        self.redo_stack.clear();
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(op);
    }
}

// ---------------------------------------------------------------------------
// WorkEngine — Stateful `.work` sandbox backed by `WorkCrdt` + `SpatialIndex`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum WorkUndoOp {
    AddObject(WorkObject),
    UpdateObject {
        id: EntityId,
        before: WorkObject,
        after: WorkObject,
    },
    DeleteObjects {
        objects: Vec<WorkObject>,
        connectors: Vec<WorkConnector>,
    },
    TranslateObjects {
        ids: Vec<EntityId>,
        dx: f32,
        dy: f32,
    },
    AddConnector(WorkConnector),
    AddConnectors(Vec<WorkConnector>),
    RemoveConnectors(Vec<WorkConnector>),
    AddStroke(InkStroke),
    EraseInkAndConnectors {
        strokes: Vec<InkStroke>,
        connectors: Vec<WorkConnector>,
    },
    Batch(Vec<WorkUndoOp>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewportVisibleSet {
    pub object_ids: Vec<EntityId>,
    pub connector_ids: Vec<EntityId>,
    pub stroke_ids: Vec<EntityId>,
}

pub struct WorkEngine {
    pub doc: WorkDocument,
    pub crdt: WorkCrdt,
    pub spatial: SpatialIndex,
    pub selected_object_ids: BTreeSet<EntityId>,
    undo_stack: Vec<WorkUndoOp>,
    redo_stack: Vec<WorkUndoOp>,
    active_batch: Option<Vec<WorkUndoOp>>,
    pub dirty: bool,
}

impl WorkEngine {
    pub fn new(mut doc: WorkDocument) -> Self {
        let crdt = WorkCrdt::from_document(&doc);
        doc.set_peer_tag(crdt.peer_tag());
        Self::from_parts(doc, crdt)
    }

    pub fn from_crdt_snapshot(bytes: &[u8]) -> CrdtResult<Self> {
        let crdt = WorkCrdt::from_snapshot_bytes(bytes)?;
        let doc = crdt.materialize(1);
        Ok(Self::from_parts(doc, crdt))
    }

    fn from_parts(doc: WorkDocument, crdt: WorkCrdt) -> Self {
        let mut spatial = SpatialIndex::new();
        spatial.rebuild_from_work(&doc);
        Self {
            doc,
            crdt,
            spatial,
            selected_object_ids: BTreeSet::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            active_batch: None,
            dirty: false,
        }
    }

    pub fn peer_id(&self) -> u64 {
        self.crdt.peer_id()
    }

    pub fn version_vector_bytes(&self) -> Vec<u8> {
        self.crdt.version_vector_bytes()
    }

    pub fn export_crdt_snapshot(&self) -> CrdtResult<Vec<u8>> {
        self.crdt.export_snapshot()
    }

    pub fn export_crdt_updates_since(&self, vv_bytes: &[u8]) -> CrdtResult<Vec<u8>> {
        self.crdt.export_updates_since(vv_bytes)
    }

    /// Merges remote `loro` CRDT updates (or a snapshot) from a peer, refreshing both `doc`
    /// and `SpatialIndex` with zero data loss across concurrent Checklist/Table/Post-it edits.
    pub fn apply_remote_crdt_bytes(&mut self, bytes: &[u8]) -> CrdtResult<()> {
        self.crdt.import_bytes(bytes)?;
        let next_hint = self.doc.next_id;
        self.doc = self.crdt.materialize(next_hint);
        self.spatial.rebuild_from_work(&self.doc);
        self.selected_object_ids
            .retain(|id| self.doc.objects.get(id).is_some_and(|o| o.visible));
        self.dirty = true;
        Ok(())
    }

    pub fn set_title(&mut self, title: &str) -> bool {
        let clean = title.trim();
        if clean.is_empty() || self.doc.title == clean {
            return false;
        }
        self.doc.title = clean.to_string();
        self.doc.touch();
        self.crdt.set_title(&self.doc.title, self.doc.updated_at_ms);
        self.dirty = true;
        true
    }

    pub fn set_grid_snap(&mut self, snap: bool) -> bool {
        if self.doc.snap_to_grid == snap {
            return false;
        }
        self.doc.snap_to_grid = snap;
        self.doc.touch();
        self.crdt.set_grid_snap(snap, self.doc.updated_at_ms);
        self.dirty = true;
        true
    }

    /// Executes multiple mutations (such as an AI turn creating several cards + wires)
    /// and collapses all resulting undo operations into one atomic `Ctrl+Z` step.
    pub fn with_undo_batch<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let already_batching = self.active_batch.is_some();
        if !already_batching {
            self.active_batch = Some(Vec::new());
        }
        let result = f(self);
        if !already_batching
            && let Some(mut ops) = self.active_batch.take()
            && !ops.is_empty()
        {
            if ops.len() == 1 {
                self.push_undo(ops.pop().expect("single batch op"));
            } else {
                self.push_undo(WorkUndoOp::Batch(ops));
            }
        }
        result
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn add_object(&mut self, rect: Rect2D, kind: WorkObjectKind) -> EntityId {
        let id = self.doc.add_object(rect, kind);
        if let Some(obj) = self.doc.objects.get(&id).cloned() {
            self.spatial.upsert_work_object(&obj);
            self.crdt
                .upsert_object_diff(None, &obj, self.doc.updated_at_ms);
            self.push_undo(WorkUndoOp::AddObject(obj));
        }
        self.dirty = true;
        id
    }

    pub fn update_object_kind(&mut self, id: &str, kind: WorkObjectKind) -> bool {
        let Some(before) = self.doc.objects.get(id).cloned() else {
            return false;
        };
        if before.locked {
            return false;
        }
        if let Some(obj) = self.doc.objects.get_mut(id) {
            obj.kind = kind;
            let after = obj.clone();
            self.doc.touch();
            self.crdt
                .upsert_object_diff(Some(&before), &after, self.doc.updated_at_ms);
            self.push_undo(WorkUndoOp::UpdateObject {
                id: id.to_string(),
                before,
                after,
            });
            self.dirty = true;
            return true;
        }
        false
    }

    /// Fine-grained CRDT-safe checklist toggle: touches ONLY `items[item_id].checked` in Loro.
    pub fn toggle_checklist_item(&mut self, card_id: &str, item_id: &str) -> bool {
        let Some(before) = self.doc.objects.get(card_id).cloned() else {
            return false;
        };
        if before.locked {
            return false;
        }
        let mut new_checked = None;
        if let Some(obj) = self.doc.objects.get_mut(card_id)
            && let WorkObjectKind::Checklist { items, .. } = &mut obj.kind
            && let Some(item) = items.iter_mut().find(|it| it.id == item_id)
        {
            item.checked = !item.checked;
            new_checked = Some(item.checked);
        }
        let Some(checked) = new_checked else {
            return false;
        };
        let after = self.doc.objects[card_id].clone();
        self.doc.touch();
        self.crdt
            .toggle_checklist_item(card_id, item_id, checked, self.doc.updated_at_ms);
        self.push_undo(WorkUndoOp::UpdateObject {
            id: card_id.to_string(),
            before,
            after,
        });
        self.dirty = true;
        true
    }

    /// Fine-grained CRDT-safe table cell edit: touches ONLY `cells["{row}:{col}"]` in Loro.
    pub fn set_table_cell(
        &mut self,
        card_id: &str,
        row: usize,
        col: usize,
        value: String,
    ) -> bool {
        let Some(before) = self.doc.objects.get(card_id).cloned() else {
            return false;
        };
        if before.locked {
            return false;
        }
        let mut updated = false;
        if let Some(obj) = self.doc.objects.get_mut(card_id)
            && let WorkObjectKind::Table { rows, .. } = &mut obj.kind
            && let Some(r) = rows.get_mut(row)
            && let Some(cell) = r.get_mut(col)
        {
            if *cell == value {
                return false;
            }
            *cell = value.clone();
            updated = true;
        }
        if !updated {
            return false;
        }
        let after = self.doc.objects[card_id].clone();
        self.doc.touch();
        self.crdt
            .set_table_cell(card_id, row, col, &value, self.doc.updated_at_ms);
        self.push_undo(WorkUndoOp::UpdateObject {
            id: card_id.to_string(),
            before,
            after,
        });
        self.dirty = true;
        true
    }

    pub fn select_by_id(&mut self, id: &str, additive: bool) {
        if additive {
            if self.selected_object_ids.contains(id) {
                self.selected_object_ids.remove(id);
                return;
            }
        } else {
            self.selected_object_ids.clear();
        }
        if let Some(obj) = self.doc.objects.get(id)
            && obj.visible
        {
            self.selected_object_ids.insert(id.to_string());
        }
    }

    /// Connects an ordered sequence of object IDs (`ids[0] -> ids[1] -> ...`) in one undoable step,
    /// skipping self-links, hidden/missing IDs, and duplicate directed connectors.
    pub fn connect_object_ids(&mut self, ordered_ids: &[EntityId]) -> Vec<WorkConnector> {
        if ordered_ids.len() < 2 {
            return Vec::new();
        }
        let mut created = Vec::new();
        for pair in ordered_ids.windows(2) {
            let from_id = &pair[0];
            let to_id = &pair[1];
            if from_id == to_id {
                continue;
            }
            let valid_both = self.doc.objects.get(from_id).is_some_and(|o| o.visible)
                && self.doc.objects.get(to_id).is_some_and(|o| o.visible);
            if !valid_both {
                continue;
            }
            if self
                .doc
                .connectors
                .values()
                .any(|c| c.from_object_id == *from_id && c.to_object_id == *to_id)
            {
                continue;
            }
            if let Some(conn_id) = self.doc.connect_objects(from_id, to_id, "")
                && let Some(conn) = self.doc.connectors.get(&conn_id).cloned()
            {
                if let Some((pa, pb)) = self.doc.connector_endpoints(&conn) {
                    self.spatial.upsert_connector(&conn, pa, pb);
                }
                created.push(conn);
            }
        }
        if !created.is_empty() {
            self.crdt
                .upsert_connectors(created.iter(), self.doc.updated_at_ms);
            self.push_undo(WorkUndoOp::AddConnectors(created.clone()));
            self.dirty = true;
        }
        created
    }

    pub fn resize_object(&mut self, id: &str, width: f32, height: f32) -> bool {
        let Some(before) = self.doc.objects.get(id).cloned() else {
            return false;
        };
        if before.locked {
            return false;
        }
        let next_w = width.max(120.0);
        let next_h = height.max(72.0);
        if let Some(obj) = self.doc.objects.get_mut(id) {
            obj.rect.width = next_w;
            obj.rect.height = next_h;
            let after = obj.clone();
            if after.visible {
                self.spatial.upsert_work_object(&after);
            }
            self.reindex_connectors_for(&[id.to_string()]);
            self.doc.touch();
            self.crdt
                .upsert_object_diff(Some(&before), &after, self.doc.updated_at_ms);
            self.push_undo(WorkUndoOp::UpdateObject {
                id: id.to_string(),
                before,
                after,
            });
            self.dirty = true;
            return true;
        }
        false
    }

    pub fn set_object_layer(
        &mut self,
        id: &str,
        visible: Option<bool>,
        locked: Option<bool>,
        z_delta: Option<i32>,
    ) -> bool {
        let Some(before) = self.doc.objects.get(id).cloned() else {
            return false;
        };
        if let Some(obj) = self.doc.objects.get_mut(id) {
            if let Some(v) = visible {
                obj.visible = v;
            }
            if let Some(l) = locked {
                obj.locked = l;
            }
            if let Some(dz) = z_delta {
                obj.z_index = obj.z_index.saturating_add(dz);
            }
            let after = obj.clone();
            if after.visible {
                self.spatial.upsert_work_object(&after);
            } else {
                self.spatial.remove(EntityKind::WorkObject, id);
                self.selected_object_ids.remove(id);
            }
            self.doc.touch();
            self.crdt
                .upsert_object_diff(Some(&before), &after, self.doc.updated_at_ms);
            self.push_undo(WorkUndoOp::UpdateObject {
                id: id.to_string(),
                before,
                after,
            });
            self.dirty = true;
            return true;
        }
        false
    }

    pub fn delete_objects(&mut self, ids: &[EntityId]) -> (Vec<EntityId>, Vec<EntityId>) {
        let mut removed_objects = Vec::with_capacity(ids.len());
        let mut removed_ids = HashSet::with_capacity(ids.len());
        let mut removed_obj_id_list = Vec::with_capacity(ids.len());
        let mut spatial_keys = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(obj) = self.doc.objects.get(id)
                && obj.locked
            {
                continue;
            }
            if let Some(obj) = self.doc.objects.remove(id) {
                spatial_keys.push((EntityKind::WorkObject, id.clone()));
                self.selected_object_ids.remove(id);
                removed_ids.insert(id.clone());
                removed_obj_id_list.push(id.clone());
                removed_objects.push(obj);
            }
        }
        if removed_objects.is_empty() {
            return (Vec::new(), Vec::new());
        }

        let attached_conn_ids: Vec<EntityId> = self
            .doc
            .connectors
            .values()
            .filter(|c| {
                removed_ids.contains(&c.from_object_id) || removed_ids.contains(&c.to_object_id)
            })
            .map(|c| c.id.clone())
            .collect();
        let mut removed_conns = Vec::with_capacity(attached_conn_ids.len());
        for cid in &attached_conn_ids {
            spatial_keys.push((EntityKind::Connector, cid.clone()));
            if let Some(conn) = self.doc.connectors.remove(cid) {
                removed_conns.push(conn);
            }
        }
        self.spatial.remove_batch(&spatial_keys);

        self.doc.touch();
        self.crdt.remove_objects_and_connectors(
            &removed_obj_id_list,
            &attached_conn_ids,
            self.doc.updated_at_ms,
        );
        self.push_undo(WorkUndoOp::DeleteObjects {
            objects: removed_objects,
            connectors: removed_conns,
        });
        self.dirty = true;
        (removed_obj_id_list, attached_conn_ids)
    }

    pub fn delete_selected(&mut self) -> (Vec<EntityId>, Vec<EntityId>) {
        let ids: Vec<EntityId> = self.selected_object_ids.iter().cloned().collect();
        self.delete_objects(&ids)
    }

    /// Deletes specific connectors (wires) by ID with full Undo/Redo & CRDT sync.
    pub fn delete_connectors(&mut self, ids: &[EntityId]) -> Vec<EntityId> {
        let mut removed_conns = Vec::new();
        let mut removed_ids = Vec::new();
        let mut spatial_keys = Vec::new();
        for id in ids {
            if let Some(conn) = self.doc.connectors.remove(id) {
                spatial_keys.push((EntityKind::Connector, id.clone()));
                removed_ids.push(id.clone());
                removed_conns.push(conn);
            }
        }
        if removed_conns.is_empty() {
            return Vec::new();
        }
        self.spatial.remove_batch(&spatial_keys);
        self.doc.touch();
        self.crdt
            .remove_connectors(&removed_ids, self.doc.updated_at_ms);
        self.push_undo(WorkUndoOp::RemoveConnectors(removed_conns));
        self.dirty = true;
        removed_ids
    }

    /// Connects two objects at `(from, to)`, OR if a wire in the same direction (`a -> b`)
    /// already exists, removes (toggles off) that wire! Returns `(added, removed_ids)`.
    pub fn connect_or_toggle_points(
        &mut self,
        from: Point2D,
        to: Point2D,
    ) -> (Vec<WorkConnector>, Vec<EntityId>) {
        let src = self.spatial.hit_test_point(
            WORK_BOARD_PAGE_ID,
            from,
            4.0,
            Some(EntityKind::WorkObject),
        );
        let dst = self.spatial.hit_test_point(
            WORK_BOARD_PAGE_ID,
            to,
            4.0,
            Some(EntityKind::WorkObject),
        );
        let (Some(a), Some(b)) = (src, dst) else {
            return (Vec::new(), Vec::new());
        };
        if a.id == b.id {
            return (Vec::new(), Vec::new());
        }
        if let Some(existing_id) = self
            .doc
            .connectors
            .values()
            .find(|c| c.from_object_id == a.id && c.to_object_id == b.id)
            .map(|c| c.id.clone())
        {
            let removed = self.delete_connectors(&[existing_id]);
            return (Vec::new(), removed);
        }
        if let Some(conn_id) = self.doc.connect_objects(&a.id, &b.id, "")
            && let Some(conn) = self.doc.connectors.get(&conn_id).cloned()
        {
            if let Some((pa, pb)) = self.doc.connector_endpoints(&conn) {
                self.spatial.upsert_connector(&conn, pa, pb);
            }
            self.crdt
                .upsert_connectors(std::iter::once(&conn), self.doc.updated_at_ms);
            self.push_undo(WorkUndoOp::AddConnector(conn.clone()));
            self.dirty = true;
            return (vec![conn], Vec::new());
        }
        (Vec::new(), Vec::new())
    }

    pub fn add_stroke(&mut self, mut stroke: InkStroke) -> EntityId {
        let id = self.doc.alloc_id();
        stroke.id = id.clone();
        stroke.page_id = WORK_BOARD_PAGE_ID.to_string();
        self.spatial.upsert_stroke(&stroke);
        self.doc.strokes.insert(id.clone(), stroke.clone());
        self.doc.touch();
        self.crdt
            .upsert_strokes(std::iter::once(&stroke), self.doc.updated_at_ms);
        self.push_undo(WorkUndoOp::AddStroke(stroke));
        self.dirty = true;
        id
    }

    /// Erases only vector ink & connectors at `(pos, radius)`, returning removed `(stroke_ids, conn_ids)`.
    pub fn erase_at_returning_ids(
        &mut self,
        pos: Point2D,
        radius: f32,
    ) -> (Vec<EntityId>, Vec<EntityId>) {
        let stroke_ids =
            self.spatial
                .query_eraser_strokes(WORK_BOARD_PAGE_ID, pos, radius, &self.doc.strokes);
        let conn_ids = self.spatial.query_eraser_connectors(pos, radius, &self.doc);
        if stroke_ids.is_empty() && conn_ids.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut removed_strokes = Vec::with_capacity(stroke_ids.len());
        let mut spatial_keys = Vec::with_capacity(stroke_ids.len() + conn_ids.len());
        for id in &stroke_ids {
            spatial_keys.push((EntityKind::Stroke, id.clone()));
            if let Some(s) = self.doc.strokes.remove(id) {
                removed_strokes.push(s);
            }
        }
        let mut removed_conns = Vec::with_capacity(conn_ids.len());
        for id in &conn_ids {
            spatial_keys.push((EntityKind::Connector, id.clone()));
            if let Some(c) = self.doc.connectors.remove(id) {
                removed_conns.push(c);
            }
        }
        self.spatial.remove_batch(&spatial_keys);
        self.doc.touch();
        self.crdt
            .remove_strokes_and_connectors(&stroke_ids, &conn_ids, self.doc.updated_at_ms);
        self.push_undo(WorkUndoOp::EraseInkAndConnectors {
            strokes: removed_strokes,
            connectors: removed_conns,
        });
        self.dirty = true;
        (stroke_ids, conn_ids)
    }

    /// Viewport Culling: returns only entities intersecting the visible viewport via `rstar`.
    pub fn viewport_cull(&self, viewport: Rect2D) -> ViewportVisibleSet {
        let hits = self.spatial.query_rect(WORK_BOARD_PAGE_ID, viewport, None);
        let mut out = ViewportVisibleSet::default();
        for hit in hits {
            match hit.kind {
                EntityKind::WorkObject => out.object_ids.push(hit.id),
                EntityKind::Connector => out.connector_ids.push(hit.id),
                EntityKind::Stroke => out.stroke_ids.push(hit.id),
            }
        }
        out
    }

    pub fn apply_command(&mut self, cmd: CoreCommand) {
        match cmd {
            CoreCommand::SelectAt { pos, additive } => {
                let hit = self.spatial.hit_test_point(
                    WORK_BOARD_PAGE_ID,
                    pos,
                    2.0,
                    Some(EntityKind::WorkObject),
                );
                if !additive {
                    self.selected_object_ids.clear();
                }
                if let Some(entry) = hit {
                    self.selected_object_ids.insert(entry.id);
                }
            }
            CoreCommand::DeselectAll => {
                self.selected_object_ids.clear();
            }
            CoreCommand::MarqueeSelect { rect } => {
                let hits = self.spatial.query_rect(
                    WORK_BOARD_PAGE_ID,
                    rect,
                    Some(EntityKind::WorkObject),
                );
                self.selected_object_ids = hits.into_iter().map(|e| e.id).collect();
            }
            CoreCommand::TranslateSelection { dx, dy } => {
                if self.selected_object_ids.is_empty() || (dx == 0.0 && dy == 0.0) {
                    return;
                }
                let ids: Vec<EntityId> = self
                    .selected_object_ids
                    .iter()
                    .filter(|id| self.doc.objects.get(*id).is_some_and(|o| !o.locked))
                    .cloned()
                    .collect();
                if ids.is_empty() {
                    return;
                }
                self.translate_objects_raw(&ids, dx, dy);
                self.doc.touch();
                self.sync_object_positions_to_crdt(&ids);
                if let Some(WorkUndoOp::TranslateObjects {
                    ids: prev_ids,
                    dx: prev_dx,
                    dy: prev_dy,
                }) = self.undo_stack.last_mut()
                    && *prev_ids == ids
                {
                    *prev_dx += dx;
                    *prev_dy += dy;
                    self.redo_stack.clear();
                } else {
                    self.push_undo(WorkUndoOp::TranslateObjects { ids, dx, dy });
                }
                self.dirty = true;
            }
            CoreCommand::ConnectObjects { from, to } => {
                let _ = self.connect_or_toggle_points(from, to);
            }
            // Per SPEC app.md: Work Eraser ONLY deletes vector ink & connectors,
            // NEVER large board objects like Folders or Post-its!
            CoreCommand::EraseAt { pos, radius } => {
                let _ = self.erase_at_returning_ids(pos, radius);
            }
            CoreCommand::Undo => {
                self.undo();
            }
            CoreCommand::Redo => {
                self.redo();
            }
            _ => {}
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(op) = self.undo_stack.pop() else {
            return false;
        };
        self.doc.touch();
        self.apply_undo_op(&op);
        self.redo_stack.push(op);
        self.dirty = true;
        true
    }

    fn apply_undo_op(&mut self, op: &WorkUndoOp) {
        match op {
            WorkUndoOp::AddObject(obj) => {
                self.doc.objects.remove(&obj.id);
                self.spatial.remove(EntityKind::WorkObject, &obj.id);
                self.selected_object_ids.remove(&obj.id);
                self.crdt.remove_objects_and_connectors(
                    std::slice::from_ref(&obj.id),
                    &[],
                    self.doc.updated_at_ms,
                );
            }
            WorkUndoOp::UpdateObject { id, before, after } => {
                // Apply fine-grained diff to Loro first, then re-materialize so concurrent
                // peer edits to other fields/items on this card stay intact in `self.doc`.
                self.crdt
                    .upsert_object_diff(Some(after), before, self.doc.updated_at_ms);
                let merged = self
                    .crdt
                    .materialize_object(id)
                    .unwrap_or_else(|| before.clone());
                if merged.visible {
                    self.spatial.upsert_work_object(&merged);
                } else {
                    self.spatial.remove(EntityKind::WorkObject, id);
                }
                self.doc.objects.insert(id.clone(), merged);
                self.reindex_connectors_for(std::slice::from_ref(id));
            }
            WorkUndoOp::DeleteObjects {
                objects,
                connectors,
            } => {
                for obj in objects {
                    self.doc.objects.insert(obj.id.clone(), obj.clone());
                }
                self.spatial.upsert_work_objects_batch(objects.iter());
                let mut conn_entries = Vec::with_capacity(connectors.len());
                for conn in connectors {
                    if let Some((a, b)) = self.doc.connector_endpoints(conn) {
                        conn_entries.push((conn, a, b));
                    }
                    self.doc.connectors.insert(conn.id.clone(), conn.clone());
                }
                self.spatial.upsert_connectors_batch(conn_entries);
                self.crdt
                    .upsert_objects_full(objects.iter(), self.doc.updated_at_ms);
                self.crdt
                    .upsert_connectors(connectors.iter(), self.doc.updated_at_ms);
            }
            WorkUndoOp::TranslateObjects { ids, dx, dy } => {
                self.translate_objects_raw(ids, -dx, -dy);
                self.sync_object_positions_to_crdt(ids);
            }
            WorkUndoOp::AddConnector(conn) => {
                self.doc.connectors.remove(&conn.id);
                self.spatial.remove(EntityKind::Connector, &conn.id);
                self.crdt
                    .remove_connectors(std::slice::from_ref(&conn.id), self.doc.updated_at_ms);
            }
            WorkUndoOp::AddConnectors(conns) => {
                let mut keys = Vec::with_capacity(conns.len());
                let mut ids = Vec::with_capacity(conns.len());
                for conn in conns {
                    self.doc.connectors.remove(&conn.id);
                    keys.push((EntityKind::Connector, conn.id.clone()));
                    ids.push(conn.id.clone());
                }
                self.spatial.remove_batch(&keys);
                self.crdt.remove_connectors(&ids, self.doc.updated_at_ms);
            }
            WorkUndoOp::RemoveConnectors(conns) => {
                let mut conn_entries = Vec::with_capacity(conns.len());
                for conn in conns {
                    if let Some((a, b)) = self.doc.connector_endpoints(conn) {
                        conn_entries.push((conn, a, b));
                    }
                    self.doc.connectors.insert(conn.id.clone(), conn.clone());
                }
                self.spatial.upsert_connectors_batch(conn_entries);
                self.crdt
                    .upsert_connectors(conns.iter(), self.doc.updated_at_ms);
            }
            WorkUndoOp::AddStroke(stroke) => {
                self.doc.strokes.remove(&stroke.id);
                self.spatial.remove(EntityKind::Stroke, &stroke.id);
                self.crdt.remove_strokes_and_connectors(
                    std::slice::from_ref(&stroke.id),
                    &[],
                    self.doc.updated_at_ms,
                );
            }
            WorkUndoOp::EraseInkAndConnectors {
                strokes,
                connectors,
            } => {
                for s in strokes {
                    self.doc.strokes.insert(s.id.clone(), s.clone());
                }
                self.spatial.upsert_strokes_batch(strokes.iter());
                let mut conn_entries = Vec::with_capacity(connectors.len());
                for c in connectors {
                    if let Some((a, b)) = self.doc.connector_endpoints(c) {
                        conn_entries.push((c, a, b));
                    }
                    self.doc.connectors.insert(c.id.clone(), c.clone());
                }
                self.spatial.upsert_connectors_batch(conn_entries);
                self.crdt
                    .upsert_strokes(strokes.iter(), self.doc.updated_at_ms);
                self.crdt
                    .upsert_connectors(connectors.iter(), self.doc.updated_at_ms);
            }
            WorkUndoOp::Batch(ops) => {
                for sub in ops.iter().rev() {
                    self.apply_undo_op(sub);
                }
            }
        }
    }

    pub fn redo(&mut self) -> bool {
        let Some(op) = self.redo_stack.pop() else {
            return false;
        };
        self.doc.touch();
        self.apply_redo_op(&op);
        self.undo_stack.push(op);
        self.dirty = true;
        true
    }

    fn apply_redo_op(&mut self, op: &WorkUndoOp) {
        match op {
            WorkUndoOp::AddObject(obj) => {
                self.doc.objects.insert(obj.id.clone(), obj.clone());
                if obj.visible {
                    self.spatial.upsert_work_object(obj);
                }
                self.crdt
                    .upsert_object_diff(None, obj, self.doc.updated_at_ms);
            }
            WorkUndoOp::UpdateObject { id, before, after } => {
                self.crdt
                    .upsert_object_diff(Some(before), after, self.doc.updated_at_ms);
                let merged = self
                    .crdt
                    .materialize_object(id)
                    .unwrap_or_else(|| after.clone());
                if merged.visible {
                    self.spatial.upsert_work_object(&merged);
                } else {
                    self.spatial.remove(EntityKind::WorkObject, id);
                }
                self.doc.objects.insert(id.clone(), merged);
                self.reindex_connectors_for(std::slice::from_ref(id));
            }
            WorkUndoOp::DeleteObjects {
                objects,
                connectors,
            } => {
                let mut keys = Vec::with_capacity(objects.len() + connectors.len());
                let mut obj_ids = Vec::with_capacity(objects.len());
                let mut conn_ids = Vec::with_capacity(connectors.len());
                for c in connectors {
                    self.doc.connectors.remove(&c.id);
                    keys.push((EntityKind::Connector, c.id.clone()));
                    conn_ids.push(c.id.clone());
                }
                for obj in objects {
                    self.doc.objects.remove(&obj.id);
                    keys.push((EntityKind::WorkObject, obj.id.clone()));
                    obj_ids.push(obj.id.clone());
                    self.selected_object_ids.remove(&obj.id);
                }
                self.spatial.remove_batch(&keys);
                self.crdt
                    .remove_objects_and_connectors(&obj_ids, &conn_ids, self.doc.updated_at_ms);
            }
            WorkUndoOp::TranslateObjects { ids, dx, dy } => {
                self.translate_objects_raw(ids, *dx, *dy);
                self.sync_object_positions_to_crdt(ids);
            }
            WorkUndoOp::AddConnector(conn) => {
                if let Some((a, b)) = self.doc.connector_endpoints(conn) {
                    self.spatial.upsert_connector(conn, a, b);
                }
                self.doc.connectors.insert(conn.id.clone(), conn.clone());
                self.crdt
                    .upsert_connectors(std::iter::once(conn), self.doc.updated_at_ms);
            }
            WorkUndoOp::AddConnectors(conns) => {
                let mut conn_entries = Vec::with_capacity(conns.len());
                for conn in conns {
                    if let Some((a, b)) = self.doc.connector_endpoints(conn) {
                        conn_entries.push((conn, a, b));
                    }
                    self.doc.connectors.insert(conn.id.clone(), conn.clone());
                }
                self.spatial.upsert_connectors_batch(conn_entries);
                self.crdt
                    .upsert_connectors(conns.iter(), self.doc.updated_at_ms);
            }
            WorkUndoOp::RemoveConnectors(conns) => {
                let mut keys = Vec::with_capacity(conns.len());
                let mut ids = Vec::with_capacity(conns.len());
                for conn in conns {
                    self.doc.connectors.remove(&conn.id);
                    keys.push((EntityKind::Connector, conn.id.clone()));
                    ids.push(conn.id.clone());
                }
                self.spatial.remove_batch(&keys);
                self.crdt.remove_connectors(&ids, self.doc.updated_at_ms);
            }
            WorkUndoOp::AddStroke(stroke) => {
                self.spatial.upsert_stroke(stroke);
                self.doc.strokes.insert(stroke.id.clone(), stroke.clone());
                self.crdt
                    .upsert_strokes(std::iter::once(stroke), self.doc.updated_at_ms);
            }
            WorkUndoOp::EraseInkAndConnectors {
                strokes,
                connectors,
            } => {
                let mut keys = Vec::with_capacity(strokes.len() + connectors.len());
                let mut stroke_ids = Vec::with_capacity(strokes.len());
                let mut conn_ids = Vec::with_capacity(connectors.len());
                for s in strokes {
                    self.doc.strokes.remove(&s.id);
                    keys.push((EntityKind::Stroke, s.id.clone()));
                    stroke_ids.push(s.id.clone());
                }
                for c in connectors {
                    self.doc.connectors.remove(&c.id);
                    keys.push((EntityKind::Connector, c.id.clone()));
                    conn_ids.push(c.id.clone());
                }
                self.spatial.remove_batch(&keys);
                self.crdt
                    .remove_strokes_and_connectors(&stroke_ids, &conn_ids, self.doc.updated_at_ms);
            }
            WorkUndoOp::Batch(ops) => {
                for sub in ops {
                    self.apply_redo_op(sub);
                }
            }
        }
    }

    fn translate_objects_raw(&mut self, ids: &[EntityId], dx: f32, dy: f32) {
        let mut updated_ids = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(obj) = self.doc.objects.get_mut(id) {
                obj.rect.x += dx;
                obj.rect.y += dy;
                if obj.visible {
                    updated_ids.push(id.as_str());
                }
            }
        }
        let refs: Vec<&WorkObject> = updated_ids
            .iter()
            .filter_map(|id| self.doc.objects.get(*id))
            .collect();
        self.spatial.upsert_work_objects_batch(refs);
        self.reindex_connectors_for(ids);
    }

    fn sync_object_positions_to_crdt(&self, ids: &[EntityId]) {
        let refs: Vec<&WorkObject> = ids.iter().filter_map(|id| self.doc.objects.get(id)).collect();
        if !refs.is_empty() {
            self.crdt
                .update_object_positions(refs, self.doc.updated_at_ms);
        }
    }

    fn reindex_connectors_for(&mut self, ids: &[EntityId]) {
        let moved_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let affected: Vec<(&WorkConnector, Point2D, Point2D)> = self
            .doc
            .connectors
            .values()
            .filter(|c| {
                moved_set.contains(c.from_object_id.as_str())
                    || moved_set.contains(c.to_object_id.as_str())
            })
            .filter_map(|conn| {
                self.doc
                    .connector_endpoints(conn)
                    .map(|(a, b)| (conn, a, b))
            })
            .collect();
        self.spatial.upsert_connectors_batch(affected);
    }

    fn push_undo(&mut self, op: WorkUndoOp) {
        if let Some(batch) = self.active_batch.as_mut() {
            batch.push(op);
            return;
        }
        self.redo_stack.clear();
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(op);
    }
}
