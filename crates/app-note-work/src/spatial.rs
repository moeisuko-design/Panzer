use std::collections::{BTreeMap, HashMap};

use app_core::{Point2D, Rect2D};
use rstar::{AABB, PointDistance, RTree, RTreeObject};

use crate::schema::{
    EntityId, InkStroke, NoteDocument, WORK_BOARD_PAGE_ID, WorkConnector, WorkDocument, WorkObject,
    point_to_segment_dist_sq,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Stroke,
    WorkObject,
    Connector,
}

/// Compact `Copy` entry stored inside the `rstar` R-Tree (zero heap `String` clones
/// in the spatial tree; entity/page `String` IDs are interned in `SpatialIndex`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialEntry {
    pub slot: u64,
    pub kind: EntityKind,
    pub page_slot: u64,
    pub z_index: i32,
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl SpatialEntry {
    fn from_rect(
        slot: u64,
        kind: EntityKind,
        page_slot: u64,
        z_index: i32,
        rect: Rect2D,
    ) -> Self {
        let (x0, x1) = if rect.width >= 0.0 {
            (rect.x, rect.x + rect.width)
        } else {
            (rect.x + rect.width, rect.x)
        };
        let (y0, y1) = if rect.height >= 0.0 {
            (rect.y, rect.y + rect.height)
        } else {
            (rect.y + rect.height, rect.y)
        };
        Self {
            slot,
            kind,
            page_slot,
            z_index,
            min: [x0, y0],
            max: [x1, y1],
        }
    }

    fn from_segment(slot: u64, kind: EntityKind, page_slot: u64, a: Point2D, b: Point2D) -> Self {
        Self {
            slot,
            kind,
            page_slot,
            z_index: -100,
            min: [a.x.min(b.x), a.y.min(b.y)],
            max: [a.x.max(b.x), a.y.max(b.y)],
        }
    }
}

impl RTreeObject for SpatialEntry {
    type Envelope = AABB<[f32; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(self.min, self.max)
    }
}

impl PointDistance for SpatialEntry {
    fn distance_2(&self, point: &[f32; 2]) -> f32 {
        self.envelope().distance_2(point)
    }
}

/// Resolved spatial query hit carrying stable CRDT-safe `EntityId`s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpatialHit {
    pub id: EntityId,
    pub kind: EntityKind,
    pub page_id: EntityId,
    pub z_index: i32,
}

#[derive(Debug, Default)]
struct IdInterner {
    to_slot: HashMap<EntityId, u64>,
    from_slot: Vec<EntityId>,
}

impl IdInterner {
    fn clear(&mut self) {
        self.to_slot.clear();
        self.from_slot.clear();
    }

    fn intern(&mut self, id: &str) -> u64 {
        if id.is_empty() || id == WORK_BOARD_PAGE_ID {
            return 0;
        }
        if let Some(&slot) = self.to_slot.get(id) {
            return slot;
        }
        let slot = (self.from_slot.len() as u64) + 1;
        let owned = id.to_string();
        self.from_slot.push(owned.clone());
        self.to_slot.insert(owned, slot);
        slot
    }

    fn lookup(&self, id: &str) -> Option<u64> {
        if id.is_empty() || id == WORK_BOARD_PAGE_ID {
            return Some(0);
        }
        self.to_slot.get(id).copied()
    }

    fn resolve(&self, slot: u64) -> &str {
        if slot == 0 {
            return WORK_BOARD_PAGE_ID;
        }
        self.from_slot
            .get((slot - 1) as usize)
            .map(String::as_str)
            .unwrap_or(WORK_BOARD_PAGE_ID)
    }
}

/// Spatial index backed by `rstar` R-Tree for O(log N) collision detection,
/// Marquee Select, Viewport Culling, Lasso broad-phase, and Stroke Eraser.
#[derive(Debug, Default)]
pub struct SpatialIndex {
    tree: RTree<SpatialEntry>,
    by_key: HashMap<(EntityKind, u64), SpatialEntry>,
    interner: IdInterner,
}

impl SpatialIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    pub fn clear(&mut self) {
        self.tree = RTree::new();
        self.by_key.clear();
        self.interner.clear();
    }

    pub fn rebuild_from_note(&mut self, doc: &NoteDocument) {
        let mut entries = Vec::with_capacity(doc.strokes.len());
        self.by_key.clear();
        self.interner.clear();
        for stroke in doc.strokes.values() {
            let entry = self.make_stroke_entry(stroke);
            self.by_key.insert((entry.kind, entry.slot), entry);
            entries.push(entry);
        }
        self.tree = RTree::bulk_load(entries);
    }

    pub fn rebuild_from_work(&mut self, doc: &WorkDocument) {
        let cap = doc.objects.len() + doc.connectors.len() + doc.strokes.len();
        let mut entries = Vec::with_capacity(cap);
        self.by_key.clear();
        self.interner.clear();

        for obj in doc.objects.values() {
            if obj.visible {
                let entry = self.make_work_object_entry(obj);
                self.by_key.insert((entry.kind, entry.slot), entry);
                entries.push(entry);
            }
        }
        for conn in doc.connectors.values() {
            if let Some((a, b)) = doc.connector_endpoints(conn) {
                let entry = self.make_connector_entry(conn, a, b);
                self.by_key.insert((entry.kind, entry.slot), entry);
                entries.push(entry);
            }
        }
        for stroke in doc.strokes.values() {
            let entry = self.make_stroke_entry(stroke);
            self.by_key.insert((entry.kind, entry.slot), entry);
            entries.push(entry);
        }

        self.tree = RTree::bulk_load(entries);
    }

    fn make_stroke_entry(&mut self, stroke: &InkStroke) -> SpatialEntry {
        let slot = self.interner.intern(&stroke.id);
        let page_slot = self.interner.intern(&stroke.page_id);
        SpatialEntry::from_rect(slot, EntityKind::Stroke, page_slot, stroke.z_index, stroke.bbox)
    }

    fn make_work_object_entry(&mut self, obj: &WorkObject) -> SpatialEntry {
        let slot = self.interner.intern(&obj.id);
        SpatialEntry::from_rect(slot, EntityKind::WorkObject, 0, obj.z_index, obj.rect)
    }

    fn make_connector_entry(
        &mut self,
        conn: &WorkConnector,
        a: Point2D,
        b: Point2D,
    ) -> SpatialEntry {
        let slot = self.interner.intern(&conn.id);
        SpatialEntry::from_segment(slot, EntityKind::Connector, 0, a, b)
    }

    fn upsert_raw(&mut self, entry: SpatialEntry) {
        let key = (entry.kind, entry.slot);
        if let Some(old) = self.by_key.insert(key, entry) {
            self.tree.remove(&old);
        }
        self.tree.insert(entry);
    }

    fn upsert_batch_raw(&mut self, batch: Vec<SpatialEntry>) {
        if batch.is_empty() {
            return;
        }
        if batch.len() < 8 {
            for entry in batch {
                self.upsert_raw(entry);
            }
            return;
        }
        for entry in batch {
            self.by_key.insert((entry.kind, entry.slot), entry);
        }
        let all: Vec<SpatialEntry> = self.by_key.values().copied().collect();
        self.tree = RTree::bulk_load(all);
    }

    pub fn upsert_stroke(&mut self, stroke: &InkStroke) {
        let entry = self.make_stroke_entry(stroke);
        self.upsert_raw(entry);
    }

    pub fn upsert_work_object(&mut self, obj: &WorkObject) {
        let entry = self.make_work_object_entry(obj);
        self.upsert_raw(entry);
    }

    pub fn upsert_connector(&mut self, conn: &WorkConnector, a: Point2D, b: Point2D) {
        let entry = self.make_connector_entry(conn, a, b);
        self.upsert_raw(entry);
    }

    pub fn upsert_strokes_batch<'a>(&mut self, strokes: impl IntoIterator<Item = &'a InkStroke>) {
        let batch: Vec<SpatialEntry> = strokes
            .into_iter()
            .map(|s| self.make_stroke_entry(s))
            .collect();
        self.upsert_batch_raw(batch);
    }

    pub fn upsert_work_objects_batch<'a>(
        &mut self,
        objects: impl IntoIterator<Item = &'a WorkObject>,
    ) {
        let batch: Vec<SpatialEntry> = objects
            .into_iter()
            .filter(|o| o.visible)
            .map(|o| self.make_work_object_entry(o))
            .collect();
        self.upsert_batch_raw(batch);
    }

    pub fn upsert_connectors_batch<'a>(
        &mut self,
        connectors: impl IntoIterator<Item = (&'a WorkConnector, Point2D, Point2D)>,
    ) {
        let batch: Vec<SpatialEntry> = connectors
            .into_iter()
            .map(|(c, a, b)| self.make_connector_entry(c, a, b))
            .collect();
        self.upsert_batch_raw(batch);
    }

    pub fn remove(&mut self, kind: EntityKind, id: &str) -> bool {
        let Some(slot) = self.interner.lookup(id) else {
            return false;
        };
        if let Some(old) = self.by_key.remove(&(kind, slot)) {
            self.tree.remove(&old);
            true
        } else {
            false
        }
    }

    /// Batch remove: removes many entries in O(N) via `RTree::bulk_load` instead of
    /// triggering repeated node underflows and subtree re-insertions per deleted item.
    pub fn remove_batch(&mut self, keys: &[(EntityKind, EntityId)]) -> usize {
        if keys.is_empty() {
            return 0;
        }
        if keys.len() < 8 {
            let mut removed = 0;
            for (kind, id) in keys {
                if self.remove(*kind, id) {
                    removed += 1;
                }
            }
            return removed;
        }
        let mut removed = 0;
        for (kind, id) in keys {
            if let Some(slot) = self.interner.lookup(id)
                && self.by_key.remove(&(*kind, slot)).is_some()
            {
                removed += 1;
            }
        }
        if removed > 0 {
            let remaining: Vec<SpatialEntry> = self.by_key.values().copied().collect();
            self.tree = RTree::bulk_load(remaining);
        }
        removed
    }

    fn resolve_hit(&self, entry: SpatialEntry) -> SpatialHit {
        SpatialHit {
            id: self.interner.resolve(entry.slot).to_string(),
            kind: entry.kind,
            page_id: self.interner.resolve(entry.page_slot).to_string(),
            z_index: entry.z_index,
        }
    }

    /// Returns the topmost (highest `z_index`) entity at `pos` within `tolerance`.
    pub fn hit_test_point(
        &self,
        page_id: &str,
        pos: Point2D,
        tolerance: f32,
        kind_filter: Option<EntityKind>,
    ) -> Option<SpatialHit> {
        let page_slot = self.interner.lookup(page_id)?;
        let tol = tolerance.max(0.0);
        let env = AABB::from_corners([pos.x - tol, pos.y - tol], [pos.x + tol, pos.y + tol]);
        let best = self
            .tree
            .locate_in_envelope_intersecting(&env)
            .filter(|e| e.page_slot == page_slot && kind_filter.is_none_or(|k| e.kind == k))
            .copied()
            .max_by(|a, b| {
                a.z_index
                    .cmp(&b.z_index)
                    .then_with(|| self.interner.resolve(a.slot).cmp(self.interner.resolve(b.slot)))
            })?;
        Some(self.resolve_hit(best))
    }

    /// Queries all entities intersecting `rect` (used for Marquee Select & Viewport Culling).
    pub fn query_rect(
        &self,
        page_id: &str,
        rect: Rect2D,
        kind_filter: Option<EntityKind>,
    ) -> Vec<SpatialHit> {
        let Some(page_slot) = self.interner.lookup(page_id) else {
            return Vec::new();
        };
        let env = rect_to_aabb(rect);
        let mut hits: Vec<SpatialHit> = self
            .tree
            .locate_in_envelope_intersecting(&env)
            .filter(|e| e.page_slot == page_slot && kind_filter.is_none_or(|k| e.kind == k))
            .copied()
            .map(|e| self.resolve_hit(e))
            .collect();
        hits.sort_by(|a, b| a.z_index.cmp(&b.z_index).then_with(|| a.id.cmp(&b.id)));
        hits
    }

    /// Two-phase Stroke Eraser query:
    /// 1) O(log N) broad-phase AABB via `rstar`
    /// 2) Exact narrow-phase circle-vs-polyline distance check
    pub fn query_eraser_strokes(
        &self,
        page_id: &str,
        center: Point2D,
        radius: f32,
        strokes: &BTreeMap<EntityId, InkStroke>,
    ) -> Vec<EntityId> {
        let Some(page_slot) = self.interner.lookup(page_id) else {
            return Vec::new();
        };
        let r = radius.max(0.5);
        let env = AABB::from_corners([center.x - r, center.y - r], [center.x + r, center.y + r]);
        let mut hits = Vec::new();
        for entry in self.tree.locate_in_envelope_intersecting(&env) {
            if entry.kind == EntityKind::Stroke && entry.page_slot == page_slot {
                let id = self.interner.resolve(entry.slot);
                if let Some(stroke) = strokes.get(id)
                    && stroke.intersects_circle(center, r)
                {
                    hits.push(id.to_string());
                }
            }
        }
        hits.sort_unstable();
        hits
    }

    /// Two-phase Lasso (Circle-to-move / Circle-to-cut) query:
    /// 1) Broad-phase polygon AABB via `rstar`
    /// 2) Narrow-phase point-in-polygon check
    pub fn query_lasso_strokes(
        &self,
        page_id: &str,
        polygon: &[Point2D],
        strokes: &BTreeMap<EntityId, InkStroke>,
    ) -> Vec<EntityId> {
        let Some(page_slot) = self.interner.lookup(page_id) else {
            return Vec::new();
        };
        let Some(env) = polygon_aabb(polygon) else {
            return Vec::new();
        };
        let mut hits = Vec::new();
        for entry in self.tree.locate_in_envelope_intersecting(&env) {
            if entry.kind == EntityKind::Stroke && entry.page_slot == page_slot {
                let id = self.interner.resolve(entry.slot);
                if let Some(stroke) = strokes.get(id)
                    && stroke.selected_by_lasso(polygon)
                {
                    hits.push(id.to_string());
                }
            }
        }
        hits.sort_unstable();
        hits
    }

    /// Two-phase connector eraser query for Work mode (erases wires without touching objects).
    pub fn query_eraser_connectors(
        &self,
        center: Point2D,
        radius: f32,
        doc: &WorkDocument,
    ) -> Vec<EntityId> {
        let r = radius.max(1.0);
        let r_sq = r * r;
        let env = AABB::from_corners([center.x - r, center.y - r], [center.x + r, center.y + r]);
        let mut hits = Vec::new();
        for entry in self.tree.locate_in_envelope_intersecting(&env) {
            if entry.kind == EntityKind::Connector {
                let id = self.interner.resolve(entry.slot);
                if let Some(conn) = doc.connectors.get(id)
                    && let Some((a, b)) = doc.connector_endpoints(conn)
                    && point_to_segment_dist_sq(center, a, b) <= r_sq
                {
                    hits.push(id.to_string());
                }
            }
        }
        hits.sort_unstable();
        hits
    }
}

fn rect_to_aabb(rect: Rect2D) -> AABB<[f32; 2]> {
    let (x0, x1) = if rect.width >= 0.0 {
        (rect.x, rect.x + rect.width)
    } else {
        (rect.x + rect.width, rect.x)
    };
    let (y0, y1) = if rect.height >= 0.0 {
        (rect.y, rect.y + rect.height)
    } else {
        (rect.y + rect.height, rect.y)
    };
    AABB::from_corners([x0, y0], [x1, y1])
}

fn polygon_aabb(poly: &[Point2D]) -> Option<AABB<[f32; 2]>> {
    let first = *poly.first()?;
    if poly.len() < 3 {
        return None;
    }
    let mut min_x = first.x;
    let mut min_y = first.y;
    let mut max_x = first.x;
    let mut max_y = first.y;
    for pt in &poly[1..] {
        min_x = min_x.min(pt.x);
        min_y = min_y.min(pt.y);
        max_x = max_x.max(pt.x);
        max_y = max_y.max(pt.y);
    }
    Some(AABB::from_corners([min_x, min_y], [max_x, max_y]))
}
