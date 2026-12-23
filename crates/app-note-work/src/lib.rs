//! `.note` (portable PDF-embedded archive + vector ink + `rstar` R-Tree + `loro` CRDT)
//! and `.work` (infinite grid + connectors + spatial culling + fine-grained `loro` CRDT) engine.

pub mod crdt;
pub mod engine;
pub mod input_adapter;
pub mod pdf;
pub mod pdf_export;
pub mod schema;
pub mod spatial;
pub mod storage;

pub use crdt::{CrdtError, CrdtResult, NoteCrdt, WorkCrdt};
pub use engine::{NoteEngine, ViewportVisibleSet, WorkEngine};
pub use input_adapter::{
    DEFAULT_ERASER_RADIUS, InputKey, Modifiers, MouseButton, RawInputEvent, WIN_DRAG_THRESHOLD_PX,
    WinNoteAdapter, WinWorkAdapter,
};
pub use pdf::{
    MAX_CACHED_PDF_PAGES, PdfCacheKey, PdfError, PdfRenderLruCache, PdfRenderer, PdfResult,
    extract_pdfium_from_tgz, find_pdfium_library, pdfium_download_url, pdfium_library_filename,
    quantize_render_width, render_note_page_snapshot_png,
};
pub use pdf_export::{export_note_to_pdf_bytes, export_png_image_to_pdf_bytes};
pub use schema::{
    CalendarEvent, ChecklistItem, DEFAULT_PAGE_HEIGHT, DEFAULT_PAGE_WIDTH, EntityId, InkStroke,
    NOTE_SCHEMA_VERSION, NoteDocument, NoteImportMode, NotePage, PageBackground, PenKind,
    WORK_BOARD_PAGE_ID, WORK_SCHEMA_VERSION, WorkConnector, WorkDocument, WorkObject,
    WorkObjectKind,
};
pub use spatial::{EntityKind, SpatialEntry, SpatialHit, SpatialIndex};
pub use storage::{
    LoadedNoteFile, LoadedWorkFile, StorageError, StorageResult, load_note_file,
    load_note_manifest_only, load_work_file, save_note_file, save_work_file,
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use app_core::{CoreCommand, Point2D, Rect2D, StrokePoint};

    use super::*;

    fn pt(x: f32, y: f32) -> Point2D {
        Point2D { x, y }
    }

    fn spt(x: f32, y: f32) -> StrokePoint {
        StrokePoint {
            x,
            y,
            pressure: 0.7,
            tilt_x: 0.0,
            tilt_y: 0.0,
            timestamp_ms: 1,
        }
    }

    #[test]
    fn portable_note_archive_v2_embeds_pdf_crdt_and_supports_manifest_only_load() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("meitnerium_note_test_{}", std::process::id()));
        let note_path = dir.join("lecture1.note");

        let mut engine = NoteEngine::new(NoteDocument::new_for_pdf(
            "Calculus Ch1",
            "ch1.pdf",
            &[(595.0, 842.0)],
        ));
        let p1 = engine.doc.pages[0].id.clone();
        let committed = engine
            .commit_stroke_batch(&p1, &[spt(10.0, 20.0), spt(60.0, 80.0)])
            .expect("commit stroke");

        let crdt_bytes = engine.export_crdt_snapshot().expect("export note crdt");
        let fake_pdf = b"%PDF-1.7\n%portable-embedded-test\n%%EOF";
        save_note_file(&note_path, &engine.doc, Some(fake_pdf), Some(&crdt_bytes))
            .expect("save portable .note");

        let loaded = load_note_file(&note_path).expect("load portable .note");
        assert!(loaded.doc.has_embedded_pdf);
        assert_eq!(loaded.doc.schema_version, NOTE_SCHEMA_VERSION);
        assert_eq!(loaded.doc.pdf_original_name.as_deref(), Some("ch1.pdf"));
        assert_eq!(loaded.doc.strokes.len(), 1);
        assert_eq!(loaded.embedded_pdf.as_deref(), Some(fake_pdf.as_slice()));
        assert!(loaded.crdt_snapshot.is_some());

        let restored = NoteEngine::from_crdt_snapshot(loaded.crdt_snapshot.as_deref().unwrap())
            .expect("restore note from crdt snapshot");
        assert!(restored.doc.strokes.contains_key(&committed.id));
        assert_eq!(restored.doc.title, "Calculus Ch1");

        let manifest_only = load_note_manifest_only(&note_path).expect("load manifest only");
        assert_eq!(manifest_only.title, "Calculus Ch1");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_v1_numeric_ids_deserialize_cleanly_into_v2_schema() {
        let v1_work_json = r##"{
            "schema_version": 1,
            "title": "Legacy Board",
            "grid_size": 24.0,
            "snap_to_grid": true,
            "objects": {
                "1": {
                    "id": 1,
                    "rect": { "x": 10.0, "y": 20.0, "width": 200.0, "height": 120.0 },
                    "z_index": 1,
                    "locked": false,
                    "visible": true,
                    "kind": {
                        "kind": "checklist",
                        "title": "Old Tasks",
                        "items": [
                            { "id": 1, "text": "Task A", "checked": false },
                            { "id": 2, "text": "Task B", "checked": true }
                        ]
                    }
                },
                "2": {
                    "id": 2,
                    "rect": { "x": 300.0, "y": 20.0, "width": 200.0, "height": 120.0 },
                    "z_index": 2,
                    "locked": false,
                    "visible": true,
                    "kind": { "kind": "folder", "title": "Archive", "child_ids": [1], "collapsed": false }
                }
            },
            "connectors": {
                "3": { "id": 3, "from_object_id": 1, "to_object_id": 2, "label": "in", "color": "#ffffff" }
            },
            "strokes": {},
            "next_id": 4
        }"##;
        let doc: WorkDocument = serde_json::from_str(v1_work_json).expect("parse v1 .work json");
        assert!(doc.objects.contains_key("1"));
        assert!(doc.objects.contains_key("2"));
        assert!(doc.connectors.contains_key("3"));
        if let WorkObjectKind::Folder { child_ids, .. } = &doc.objects["2"].kind {
            assert_eq!(child_ids, &vec!["1".to_string()]);
        } else {
            panic!("expected folder");
        }
        let engine = WorkEngine::new(doc);
        assert_eq!(engine.doc.objects.len(), 2);
        assert_eq!(engine.doc.connectors.len(), 1);
    }

    #[test]
    fn portable_work_archive_v2_roundtrips_objects_connectors_crdt_and_assets() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("meitnerium_work_test_{}", std::process::id()));
        let work_path = dir.join("physics.work");

        let mut engine = WorkEngine::new(WorkDocument::new("Physics Board"));
        let a = engine.add_object(
            Rect2D {
                x: 10.0,
                y: 20.0,
                width: 200.0,
                height: 120.0,
            },
            WorkObjectKind::PostIt {
                title: "Newton".to_string(),
                body: "F = m * a".to_string(),
                color: "#ffffff".to_string(),
            },
        );
        let b = engine.add_object(
            Rect2D {
                x: 320.0,
                y: 20.0,
                width: 200.0,
                height: 120.0,
            },
            WorkObjectKind::NoteImport {
                note_title: "Lecture 1".to_string(),
                import: NoteImportMode::RenderedImage {
                    asset_name: "page0.png".to_string(),
                    source_note_path: Some("D:/notes/lec1.note".to_string()),
                    page_index: 0,
                },
            },
        );
        engine.connect_object_ids(&[a.clone(), b.clone()]);

        let mut assets = BTreeMap::new();
        assets.insert("page0.png".to_string(), vec![0x89, b'P', b'N', b'G']);
        let crdt_bytes = engine.export_crdt_snapshot().expect("export work crdt");

        save_work_file(&work_path, &engine.doc, &assets, Some(&crdt_bytes)).expect("save .work");
        let loaded = load_work_file(&work_path).expect("load .work");
        assert_eq!(loaded.doc.schema_version, WORK_SCHEMA_VERSION);
        assert_eq!(loaded.doc.objects.len(), 2);
        assert_eq!(loaded.doc.connectors.len(), 1);
        assert!(loaded.crdt_snapshot.is_some());
        assert_eq!(
            loaded.assets.get("page0.png").map(Vec::as_slice),
            Some(&[0x89, b'P', b'N', b'G'][..])
        );

        let restored = WorkEngine::from_crdt_snapshot(loaded.crdt_snapshot.as_deref().unwrap())
            .expect("restore work from crdt");
        assert_eq!(restored.doc.objects.len(), 2);
        assert_eq!(restored.doc.connectors.len(), 1);
        assert!(restored.doc.objects.contains_key(&a));
        assert!(restored.doc.objects.contains_key(&b));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loro_note_two_peers_concurrent_strokes_converge_without_id_collision() {
        let mut peer_a = NoteEngine::new(NoteDocument::new_blank(
            "Shared Lecture",
            PageBackground::Ruled { spacing: 28.0 },
        ));
        let page_id = peer_a.doc.pages[0].id.clone();

        // Peer B joins from Peer A's initial snapshot
        let init_snap = peer_a.export_crdt_snapshot().expect("init snapshot");
        let mut peer_b = NoteEngine::from_crdt_snapshot(&init_snap).expect("peer b join");
        assert_ne!(peer_a.peer_id(), peer_b.peer_id());

        let vv_a_before = peer_a.version_vector_bytes();
        let vv_b_before = peer_b.version_vector_bytes();

        // Both peers concurrently draw strokes offline on the same page
        let stroke_a = peer_a
            .commit_stroke_batch(&page_id, &[spt(10.0, 10.0), spt(90.0, 90.0)])
            .expect("peer a stroke");
        let stroke_b = peer_b
            .commit_stroke_batch(&page_id, &[spt(200.0, 50.0), spt(280.0, 120.0)])
            .expect("peer b stroke");
        assert_ne!(stroke_a.id, stroke_b.id);

        // Exchange incremental Loro updates only
        let delta_a = peer_a
            .export_crdt_updates_since(&vv_b_before)
            .expect("delta a");
        let delta_b = peer_b
            .export_crdt_updates_since(&vv_a_before)
            .expect("delta b");

        peer_a.apply_remote_crdt_bytes(&delta_b).expect("a merge b");
        peer_b.apply_remote_crdt_bytes(&delta_a).expect("b merge a");

        assert_eq!(peer_a.doc.strokes.len(), 2);
        assert_eq!(peer_b.doc.strokes.len(), 2);
        assert!(peer_a.doc.strokes.contains_key(&stroke_a.id));
        assert!(peer_a.doc.strokes.contains_key(&stroke_b.id));
        assert!(peer_b.doc.strokes.contains_key(&stroke_a.id));
        assert!(peer_b.doc.strokes.contains_key(&stroke_b.id));
    }

    #[test]
    fn loro_work_two_peers_concurrent_checklist_table_and_cards_merge_without_clobber() {
        let mut peer_a = WorkEngine::new(WorkDocument::new("Group Project"));

        let list_id = peer_a.add_object(
            Rect2D {
                x: 0.0,
                y: 0.0,
                width: 240.0,
                height: 192.0,
            },
            WorkObjectKind::Checklist {
                title: "Sprint".into(),
                items: vec![
                    ChecklistItem {
                        id: "item:1".into(),
                        text: "Read paper".into(),
                        checked: false,
                    },
                    ChecklistItem {
                        id: "item:2".into(),
                        text: "Write code".into(),
                        checked: false,
                    },
                ],
            },
        );
        let table_id = peer_a.add_object(
            Rect2D {
                x: 300.0,
                y: 0.0,
                width: 320.0,
                height: 192.0,
            },
            WorkObjectKind::Table {
                title: "Metrics".into(),
                headers: vec!["Model".into(), "RAM".into()],
                rows: vec![
                    vec!["A".into(), "".into()],
                    vec!["B".into(), "".into()],
                ],
            },
        );

        let snap = peer_a.export_crdt_snapshot().expect("work init snap");
        let mut peer_b = WorkEngine::from_crdt_snapshot(&snap).expect("peer b join work");

        let vv_a0 = peer_a.version_vector_bytes();
        let vv_b0 = peer_b.version_vector_bytes();

        // Peer A checks item:1, fills table cell (0, 1), and adds Post-it A
        assert!(peer_a.toggle_checklist_item(&list_id, "item:1"));
        assert!(peer_a.set_table_cell(&table_id, 0, 1, "42 MB".into()));
        let card_a = peer_a.add_object(
            Rect2D {
                x: 0.0,
                y: 260.0,
                width: 240.0,
                height: 168.0,
            },
            WorkObjectKind::PostIt {
                title: "From A".into(),
                body: "Hello from A".into(),
                color: "#18181b".into(),
            },
        );

        // Concurrently, Peer B checks item:2, adds item:3 via update_object_kind diff,
        // fills table cell (1, 1), and adds Post-it B
        let mut b_list = match peer_b.doc.objects[&list_id].kind.clone() {
            WorkObjectKind::Checklist { title, items } => (title, items),
            _ => unreachable!(),
        };
        b_list.1[1].checked = true;
        b_list.1.push(ChecklistItem {
            id: peer_b.doc.alloc_id(),
            text: "Test CRDT".into(),
            checked: false,
        });
        assert!(peer_b.update_object_kind(
            &list_id,
            WorkObjectKind::Checklist {
                title: b_list.0,
                items: b_list.1,
            },
        ));
        assert!(peer_b.set_table_cell(&table_id, 1, 1, "38 MB".into()));
        let card_b = peer_b.add_object(
            Rect2D {
                x: 300.0,
                y: 260.0,
                width: 240.0,
                height: 168.0,
            },
            WorkObjectKind::PostIt {
                title: "From B".into(),
                body: "Hello from B".into(),
                color: "#18181b".into(),
            },
        );

        // Exchange incremental Loro deltas
        let upd_a = peer_a.export_crdt_updates_since(&vv_b0).expect("upd a");
        let upd_b = peer_b.export_crdt_updates_since(&vv_a0).expect("upd b");
        peer_a.apply_remote_crdt_bytes(&upd_b).expect("a merge b");
        peer_b.apply_remote_crdt_bytes(&upd_a).expect("b merge a");

        // Both peers converge with ALL concurrent edits preserved!
        for peer in [&peer_a, &peer_b] {
            assert_eq!(peer.doc.objects.len(), 4);
            assert!(peer.doc.objects.contains_key(&card_a));
            assert!(peer.doc.objects.contains_key(&card_b));

            match &peer.doc.objects[&list_id].kind {
                WorkObjectKind::Checklist { items, .. } => {
                    assert_eq!(items.len(), 3);
                    assert!(items.iter().find(|i| i.id == "item:1").unwrap().checked);
                    assert!(items.iter().find(|i| i.id == "item:2").unwrap().checked);
                    assert!(items.iter().any(|i| i.text == "Test CRDT"));
                }
                _ => panic!("expected checklist"),
            }
            match &peer.doc.objects[&table_id].kind {
                WorkObjectKind::Table { rows, .. } => {
                    assert_eq!(rows[0][1], "42 MB");
                    assert_eq!(rows[1][1], "38 MB");
                }
                _ => panic!("expected table"),
            }
        }
    }

    #[test]
    fn note_engine_rstar_stroke_eraser_lasso_move_cut_and_undo_redo() {
        let doc = NoteDocument::new_blank("Scratch", PageBackground::Grid { spacing: 24.0 });
        let mut engine = NoteEngine::new(doc);

        // Draw diagonal stroke from (0, 0) to (100, 100)
        let sid = "test:10".to_string();
        engine.apply_command(CoreCommand::DrawStrokeBegin {
            stroke_id: sid.clone(),
            start: spt(0.0, 0.0),
        });
        engine.apply_command(CoreCommand::DrawStrokePoints {
            stroke_id: sid.clone(),
            points: vec![spt(50.0, 50.0), spt(100.0, 100.0)],
        });
        engine.apply_command(CoreCommand::DrawStrokeEnd {
            stroke_id: sid.clone(),
        });
        assert_eq!(engine.doc.strokes.len(), 1);

        // Clicking empty corner of the diagonal stroke's AABB (90, 10) must NOT erase it!
        engine.apply_command(CoreCommand::EraseAt {
            pos: pt(90.0, 10.0),
            radius: 6.0,
        });
        assert_eq!(engine.doc.strokes.len(), 1);

        // Lasso circle around the stroke selects it
        engine.apply_command(CoreCommand::LassoBegin {
            start: pt(-10.0, -10.0),
        });
        engine.apply_command(CoreCommand::LassoPoints {
            points: vec![pt(110.0, -10.0), pt(110.0, 110.0), pt(-10.0, 110.0)],
        });
        engine.apply_command(CoreCommand::LassoEnd);
        assert!(engine.selected_stroke_ids.contains(&sid));
        assert!(engine.selection_bounds().is_some());

        // Move selected stroke by (+20, +10)
        engine.apply_command(CoreCommand::TranslateSelection { dx: 20.0, dy: 10.0 });
        assert_eq!(engine.doc.strokes[&sid].points[0].x, 20.0);
        assert_eq!(engine.doc.strokes[&sid].points[0].y, 10.0);

        // Hitting the moved stroke midpoint (70, 60) erases it cleanly
        engine.apply_command(CoreCommand::EraseAt {
            pos: pt(70.0, 60.0),
            radius: 8.0,
        });
        assert!(engine.doc.strokes.is_empty());

        // Undo restores erased stroke; Undo again reverses translation
        assert!(engine.undo());
        assert_eq!(engine.doc.strokes.len(), 1);
        assert!(engine.undo());
        assert_eq!(engine.doc.strokes[&sid].points[0].x, 0.0);
        assert!(engine.redo());
        assert_eq!(engine.doc.strokes[&sid].points[0].x, 20.0);

        // Circle-to-cut removes selected strokes & returns them
        engine.selected_stroke_ids.insert(sid);
        let cut = engine.cut_selection();
        assert_eq!(cut.len(), 1);
        assert!(engine.doc.strokes.is_empty());
        assert!(engine.undo());
        assert_eq!(engine.doc.strokes.len(), 1);
    }

    #[test]
    fn work_engine_marquee_wiring_viewport_culling_and_safe_eraser() {
        let mut engine = WorkEngine::new(WorkDocument::new("Study Map"));
        let folder_id = engine.add_object(
            Rect2D {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 80.0,
            },
            WorkObjectKind::Folder {
                title: "Math".to_string(),
                child_ids: vec![],
                collapsed: false,
            },
        );
        let postit_id = engine.add_object(
            Rect2D {
                x: 200.0,
                y: 0.0,
                width: 100.0,
                height: 80.0,
            },
            WorkObjectKind::PostIt {
                title: "Theorem".to_string(),
                body: "a^2 + b^2 = c^2".to_string(),
                color: "#ffffff".to_string(),
            },
        );
        let far_id = engine.add_object(
            Rect2D {
                x: 2000.0,
                y: 2000.0,
                width: 100.0,
                height: 80.0,
            },
            WorkObjectKind::Link {
                url: "https://rust-lang.org".to_string(),
                title: "Rust".to_string(),
                description: String::new(),
            },
        );

        // Wire folder -> post-it via ConnectObjects
        engine.apply_command(CoreCommand::ConnectObjects {
            from: pt(50.0, 40.0),
            to: pt(250.0, 40.0),
        });
        assert_eq!(engine.doc.connectors.len(), 1);

        // Add ink stroke over the folder
        let stroke = InkStroke::new(
            "",
            WORK_BOARD_PAGE_ID,
            PenKind::Ballpoint,
            "#ffffff",
            2.0,
            5,
            spt(20.0, 20.0),
        );
        engine.add_stroke(stroke);

        // Viewport culling excludes far object at (2000, 2000)
        let visible = engine.viewport_cull(Rect2D {
            x: -50.0,
            y: -50.0,
            width: 500.0,
            height: 300.0,
        });
        assert!(visible.object_ids.contains(&folder_id));
        assert!(visible.object_ids.contains(&postit_id));
        assert!(!visible.object_ids.contains(&far_id));

        // Work Eraser on connector & ink deletes them, NEVER deletes Folder or Post-it!
        engine.apply_command(CoreCommand::EraseAt {
            pos: pt(150.0, 40.0),
            radius: 10.0,
        });
        engine.apply_command(CoreCommand::EraseAt {
            pos: pt(20.0, 20.0),
            radius: 10.0,
        });
        assert!(engine.doc.connectors.is_empty());
        assert!(engine.doc.strokes.is_empty());
        assert!(engine.doc.objects.contains_key(&folder_id));
        assert!(engine.doc.objects.contains_key(&postit_id));

        // Marquee Select captures both nearby objects
        engine.apply_command(CoreCommand::MarqueeSelect {
            rect: Rect2D {
                x: -10.0,
                y: -10.0,
                width: 320.0,
                height: 120.0,
            },
        });
        assert_eq!(engine.selected_object_ids.len(), 2);
    }

    #[test]
    fn win_work_adapter_distinguishes_5px_tap_vs_drag_marquee_wire_and_layer_inspector() {
        let mut adapter = WinWorkAdapter::new();
        let none = Modifiers::default();

        adapter.handle_event(RawInputEvent::PointerDown {
            pos: pt(100.0, 100.0),
            button: MouseButton::Right,
            modifiers: none,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            timestamp_ms: 1,
            hit_object: false,
            hit_selected_object: false,
            hit_lasso_bounds: false,
        });
        assert!(
            adapter
                .handle_event(RawInputEvent::PointerMove {
                    pos: pt(103.0, 102.0),
                    modifiers: none,
                    pressure: 1.0,
                    tilt_x: 0.0,
                    tilt_y: 0.0,
                    timestamp_ms: 2,
                })
                .is_empty()
        );
        let up = adapter.handle_event(RawInputEvent::PointerUp {
            pos: pt(103.0, 102.0),
            button: MouseButton::Right,
            modifiers: none,
            timestamp_ms: 3,
        });
        assert_eq!(
            up,
            vec![CoreCommand::OpenContextMenu {
                pos: pt(103.0, 102.0)
            }]
        );

        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        adapter.handle_event(RawInputEvent::PointerDown {
            pos: pt(50.0, 50.0),
            button: MouseButton::Right,
            modifiers: alt,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            timestamp_ms: 4,
            hit_object: false,
            hit_selected_object: false,
            hit_lasso_bounds: false,
        });
        let up = adapter.handle_event(RawInputEvent::PointerUp {
            pos: pt(50.0, 50.0),
            button: MouseButton::Right,
            modifiers: alt,
            timestamp_ms: 5,
        });
        assert_eq!(up, vec![CoreCommand::ToggleLayerInspector]);

        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        adapter.handle_event(RawInputEvent::PointerDown {
            pos: pt(10.0, 10.0),
            button: MouseButton::Right,
            modifiers: shift,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            timestamp_ms: 6,
            hit_object: true,
            hit_selected_object: false,
            hit_lasso_bounds: false,
        });
        adapter.handle_event(RawInputEvent::PointerMove {
            pos: pt(200.0, 80.0),
            modifiers: shift,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            timestamp_ms: 7,
        });
        assert_eq!(
            adapter.wiring_preview(),
            Some((pt(10.0, 10.0), pt(200.0, 80.0)))
        );
        let wire_up = adapter.handle_event(RawInputEvent::PointerUp {
            pos: pt(200.0, 80.0),
            button: MouseButton::Right,
            modifiers: shift,
            timestamp_ms: 8,
        });
        assert_eq!(
            wire_up,
            vec![CoreCommand::ConnectObjects {
                from: pt(10.0, 10.0),
                to: pt(200.0, 80.0),
            }]
        );
    }

    #[test]
    fn win_note_adapter_handles_eraser_toggle_esc_lasso_pan_and_wheel_zoom() {
        let mut adapter = WinNoteAdapter::new(1);
        let none = Modifiers::default();

        let mid = adapter.handle_event(RawInputEvent::PointerDown {
            pos: pt(10.0, 10.0),
            button: MouseButton::Middle,
            modifiers: none,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            timestamp_ms: 1,
            hit_object: false,
            hit_selected_object: false,
            hit_lasso_bounds: false,
        });
        assert_eq!(mid, vec![CoreCommand::ToggleEraser]);
        assert!(adapter.is_eraser_active());

        let erase = adapter.handle_event(RawInputEvent::PointerDown {
            pos: pt(25.0, 25.0),
            button: MouseButton::Left,
            modifiers: none,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            timestamp_ms: 2,
            hit_object: false,
            hit_selected_object: false,
            hit_lasso_bounds: false,
        });
        assert!(matches!(erase.as_slice(), [CoreCommand::EraseAt { .. }]));

        let esc = adapter.handle_event(RawInputEvent::KeyDown {
            key: InputKey::Escape,
        });
        assert_eq!(esc, vec![CoreCommand::ExitEraser]);
        assert!(!adapter.is_eraser_active());

        let scroll = adapter.handle_event(RawInputEvent::Wheel {
            delta_y: 120.0,
            pos: pt(300.0, 200.0),
            modifiers: none,
        });
        assert_eq!(
            scroll,
            vec![CoreCommand::PanViewport {
                dx: 0.0,
                dy: -120.0
            }]
        );

        let zoom = adapter.handle_event(RawInputEvent::Wheel {
            delta_y: -120.0,
            pos: pt(300.0, 200.0),
            modifiers: Modifiers {
                ctrl: true,
                ..Default::default()
            },
        });
        assert!(
            matches!(zoom.as_slice(), [CoreCommand::ZoomAt { anchor, .. }] if *anchor == pt(300.0, 200.0))
        );
    }

    #[test]
    fn work_engine_supports_update_resize_layers_delete_and_undo_redo() {
        let mut engine = WorkEngine::new(WorkDocument::new("Board"));
        let id1 = engine.add_object(
            Rect2D {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 120.0,
            },
            WorkObjectKind::PostIt {
                title: "A".to_string(),
                body: "old".to_string(),
                color: "#ffffff".to_string(),
            },
        );
        let id2 = engine.add_object(
            Rect2D {
                x: 300.0,
                y: 0.0,
                width: 200.0,
                height: 120.0,
            },
            WorkObjectKind::PostIt {
                title: "B".to_string(),
                body: "target".to_string(),
                color: "#ffffff".to_string(),
            },
        );
        engine.apply_command(CoreCommand::ConnectObjects {
            from: pt(50.0, 50.0),
            to: pt(350.0, 50.0),
        });
        assert_eq!(engine.doc.connectors.len(), 1);

        assert!(engine.resize_object(&id1, 260.0, 180.0));
        assert_eq!(engine.doc.objects[&id1].rect.width, 260.0);

        // Lock object -> cannot be deleted while locked
        assert!(engine.set_object_layer(&id1, None, Some(true), Some(5)));
        assert!(engine.delete_objects(std::slice::from_ref(&id1)).0.is_empty());

        // Unlock & hide -> removed from spatial index
        assert!(engine.set_object_layer(&id1, Some(false), Some(false), None));
        assert!(
            engine
                .spatial
                .hit_test_point(
                    WORK_BOARD_PAGE_ID,
                    pt(50.0, 50.0),
                    2.0,
                    Some(EntityKind::WorkObject)
                )
                .is_none()
        );

        // Show again & delete -> removes object and attached connector; undo restores both!
        assert!(engine.set_object_layer(&id1, Some(true), None, None));
        assert_eq!(engine.delete_objects(std::slice::from_ref(&id1)).0.len(), 1);
        assert!(!engine.doc.objects.contains_key(&id1));
        assert!(engine.doc.connectors.is_empty());

        assert!(engine.undo());
        assert!(engine.doc.objects.contains_key(&id1));
        assert_eq!(engine.doc.connectors.len(), 1);
        assert!(engine.redo());
        assert!(!engine.doc.objects.contains_key(&id1));
        assert!(engine.doc.objects.contains_key(&id2));
    }

    #[test]
    fn render_note_page_snapshot_png_draws_paper_and_strokes() {
        let mut doc = NoteDocument::new_blank("Diagram", PageBackground::Grid { spacing: 24.0 });
        let p1 = doc.pages[0].id.clone();
        let mut stroke = InkStroke::new(
            doc.alloc_id(),
            p1,
            PenKind::Ballpoint,
            "#1d4ed8",
            3.0,
            1,
            spt(40.0, 40.0),
        );
        stroke.push_points(&[spt(120.0, 80.0), spt(200.0, 140.0)]);
        doc.strokes.insert(stroke.id.clone(), stroke);

        let png = render_note_page_snapshot_png(&doc, 0, None, 400).expect("render snapshot png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() > 256);
    }

    #[test]
    fn work_engine_connect_object_ids_chains_and_undoes_atomically() {
        let mut engine = WorkEngine::new(WorkDocument::new("Chain"));
        let a = engine.add_object(
            Rect2D {
                x: 0.0,
                y: 0.0,
                width: 140.0,
                height: 90.0,
            },
            WorkObjectKind::PostIt {
                title: "A".into(),
                body: String::new(),
                color: "#18181b".into(),
            },
        );
        let b = engine.add_object(
            Rect2D {
                x: 200.0,
                y: 0.0,
                width: 140.0,
                height: 90.0,
            },
            WorkObjectKind::PostIt {
                title: "B".into(),
                body: String::new(),
                color: "#18181b".into(),
            },
        );
        let c = engine.add_object(
            Rect2D {
                x: 400.0,
                y: 0.0,
                width: 140.0,
                height: 90.0,
            },
            WorkObjectKind::PostIt {
                title: "C".into(),
                body: String::new(),
                color: "#18181b".into(),
            },
        );

        assert_eq!(
            engine
                .connect_object_ids(&[a.clone(), b.clone(), c.clone()])
                .len(),
            2
        );
        assert_eq!(engine.doc.connectors.len(), 2);
        // Repeating the same chain skips duplicates cleanly
        assert_eq!(
            engine
                .connect_object_ids(&[a.clone(), b.clone(), c.clone()])
                .len(),
            0
        );
        // Single Undo removes both connectors from the batch
        assert!(engine.undo());
        assert!(engine.doc.connectors.is_empty());
        assert!(engine.redo());
        assert_eq!(engine.doc.connectors.len(), 2);

        // Additive select_by_id toggles off if already selected
        engine.select_by_id(&a, false);
        engine.select_by_id(&b, true);
        assert_eq!(engine.selected_object_ids.len(), 2);
        engine.select_by_id(&b, true);
        assert_eq!(engine.selected_object_ids.len(), 1);
        assert!(engine.selected_object_ids.contains(&a));
    }

    #[test]
    fn work_engine_bulk_delete_500_objects_and_connectors_maintains_spatial_index() {
        let mut engine = WorkEngine::new(WorkDocument::new("Stress"));
        let mut ids = Vec::with_capacity(500);
        for i in 0..500u32 {
            let id = engine.add_object(
                Rect2D {
                    x: (i % 25) as f32 * 220.0,
                    y: (i / 25) as f32 * 150.0,
                    width: 180.0,
                    height: 110.0,
                },
                WorkObjectKind::PostIt {
                    title: format!("Card {i}"),
                    body: String::new(),
                    color: "#18181b".into(),
                },
            );
            ids.push(id);
        }
        assert_eq!(engine.connect_object_ids(&ids).len(), 499);
        assert_eq!(engine.spatial.len(), 999);

        assert_eq!(engine.delete_objects(&ids).0.len(), 500);
        assert!(engine.doc.objects.is_empty());
        assert!(engine.doc.connectors.is_empty());
        assert!(engine.spatial.is_empty());

        assert!(engine.undo());
        assert_eq!(engine.doc.objects.len(), 500);
        assert_eq!(engine.doc.connectors.len(), 499);
        assert_eq!(engine.spatial.len(), 999);

        assert!(engine.redo());
        assert!(engine.spatial.is_empty());
    }

    #[test]
    fn work_engine_undo_batch_collapses_multiple_actions_into_one_undo_step() {
        let mut engine = WorkEngine::new(WorkDocument::new("AI Turn"));
        engine.with_undo_batch(|eng| {
            let a = eng.add_object(
                Rect2D {
                    x: 0.0,
                    y: 0.0,
                    width: 200.0,
                    height: 120.0,
                },
                WorkObjectKind::PostIt {
                    title: "A".into(),
                    body: String::new(),
                    color: "#18181b".into(),
                },
            );
            let b = eng.add_object(
                Rect2D {
                    x: 260.0,
                    y: 0.0,
                    width: 200.0,
                    height: 120.0,
                },
                WorkObjectKind::PostIt {
                    title: "B".into(),
                    body: String::new(),
                    color: "#18181b".into(),
                },
            );
            eng.connect_object_ids(&[a, b]);
        });
        assert_eq!(engine.doc.objects.len(), 2);
        assert_eq!(engine.doc.connectors.len(), 1);

        // Single undo removes both cards and their connector together
        assert!(engine.undo());
        assert!(engine.doc.objects.is_empty());
        assert!(engine.doc.connectors.is_empty());
        assert!(engine.spatial.is_empty());

        // Single redo restores all three in exact order
        assert!(engine.redo());
        assert_eq!(engine.doc.objects.len(), 2);
        assert_eq!(engine.doc.connectors.len(), 1);
    }

    #[test]
    fn undo_on_shared_checklist_preserves_concurrent_peer_item_in_doc() {
        let mut peer_a = WorkEngine::new(WorkDocument::new("Shared Checklist"));
        let card_id = peer_a.add_object(
            Rect2D {
                x: 0.0,
                y: 0.0,
                width: 240.0,
                height: 180.0,
            },
            WorkObjectKind::Checklist {
                title: "Tasks".into(),
                items: vec![
                    ChecklistItem {
                        id: "item-1".into(),
                        text: "Task 1".into(),
                        checked: false,
                    },
                    ChecklistItem {
                        id: "item-2".into(),
                        text: "Task 2".into(),
                        checked: false,
                    },
                ],
            },
        );

        let snap = peer_a.export_crdt_snapshot().expect("snapshot");
        let mut peer_b = WorkEngine::from_crdt_snapshot(&snap).expect("peer b");

        // Peer A toggles item-1
        assert!(peer_a.toggle_checklist_item(&card_id, "item-1"));

        // Peer B concurrently adds item-3 and sends delta to Peer A
        let vv_b = peer_b.version_vector_bytes();
        peer_b.update_object_kind(
            &card_id,
            WorkObjectKind::Checklist {
                title: "Tasks".into(),
                items: vec![
                    ChecklistItem {
                        id: "item-1".into(),
                        text: "Task 1".into(),
                        checked: false,
                    },
                    ChecklistItem {
                        id: "item-2".into(),
                        text: "Task 2".into(),
                        checked: false,
                    },
                    ChecklistItem {
                        id: "item-3".into(),
                        text: "Peer B Task 3".into(),
                        checked: true,
                    },
                ],
            },
        );
        let delta_b = peer_b.export_crdt_updates_since(&vv_b).expect("delta b");
        peer_a.apply_remote_crdt_bytes(&delta_b).expect("merge b");

        // Peer A presses Undo -> item-1 reverts to false, AND Peer B's item-3 MUST remain in `peer_a.doc`!
        assert!(peer_a.undo());
        let WorkObjectKind::Checklist { items, .. } = &peer_a.doc.objects[&card_id].kind else {
            panic!("expected checklist");
        };
        let item1 = items.iter().find(|i| i.id == "item-1").expect("item-1");
        let item3 = items
            .iter()
            .find(|i| i.id == "item-3")
            .expect("Peer B's item-3 must not vanish on local Undo");
        assert!(!item1.checked);
        assert!(item3.checked);
    }

    #[test]
    fn table_crdt_shrink_and_regrow_does_not_resurrect_ghost_cells() {
        let mut engine = WorkEngine::new(WorkDocument::new("Table Test"));
        let id = engine.add_object(
            Rect2D {
                x: 0.0,
                y: 0.0,
                width: 320.0,
                height: 200.0,
            },
            WorkObjectKind::Table {
                title: "Scores".into(),
                headers: vec!["A".into(), "B".into(), "GhostCol".into()],
                rows: vec![
                    vec!["1".into(), "2".into(), "SecretC".into()],
                    vec!["GhostR1".into(), "GhostR2".into(), "GhostR3".into()],
                ],
            },
        );

        // Shrink to 2 cols x 1 row
        assert!(engine.update_object_kind(
            &id,
            WorkObjectKind::Table {
                title: "Scores".into(),
                headers: vec!["A".into(), "B".into()],
                rows: vec![vec!["1".into(), "2".into()]],
            }
        ));

        // Re-grow to 3 cols x 2 rows with blank values -> old ghost text must NOT return!
        assert!(engine.update_object_kind(
            &id,
            WorkObjectKind::Table {
                title: "Scores".into(),
                headers: vec!["A".into(), "B".into(), "NewCol".into()],
                rows: vec![
                    vec!["1".into(), "2".into(), String::new()],
                    vec![String::new(), String::new(), String::new()],
                ],
            }
        ));

        let snap = engine.export_crdt_snapshot().expect("snapshot");
        let reloaded = WorkEngine::from_crdt_snapshot(&snap).expect("reload");
        let WorkObjectKind::Table { headers, rows, .. } = &reloaded.doc.objects[&id].kind else {
            panic!("expected table");
        };
        assert_eq!(headers, &vec!["A", "B", "NewCol"]);
        assert_eq!(rows[0][2], "");
        assert_eq!(rows[1], vec!["", "", ""]);
    }

    #[test]
    fn work_wire_same_direction_drag_toggles_off_and_supports_undo() {
        let mut engine = WorkEngine::new(WorkDocument::new("Wire Toggle"));
        let a = engine.add_object(
            Rect2D {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 80.0,
            },
            WorkObjectKind::PostIt {
                title: "A".into(),
                body: String::new(),
                color: "#18181b".into(),
            },
        );
        let b = engine.add_object(
            Rect2D {
                x: 200.0,
                y: 0.0,
                width: 100.0,
                height: 80.0,
            },
            WorkObjectKind::PostIt {
                title: "B".into(),
                body: String::new(),
                color: "#18181b".into(),
            },
        );
        let _ = (&a, &b);

        // First drag A -> B creates wire
        let (added, removed) = engine.connect_or_toggle_points(pt(50.0, 40.0), pt(250.0, 40.0));
        assert_eq!(added.len(), 1);
        assert!(removed.is_empty());
        assert_eq!(engine.doc.connectors.len(), 1);

        // Second drag A -> B (same direction) removes that wire!
        let (added2, removed2) = engine.connect_or_toggle_points(pt(50.0, 40.0), pt(250.0, 40.0));
        assert!(added2.is_empty());
        assert_eq!(removed2.len(), 1);
        assert!(engine.doc.connectors.is_empty());

        // Undo restores the removed wire cleanly!
        assert!(engine.undo());
        assert_eq!(engine.doc.connectors.len(), 1);
    }
}
