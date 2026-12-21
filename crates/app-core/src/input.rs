use serde::{Deserialize, Serialize};

/// Input profile identifying platform and canvas mode for the Input Abstraction Layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputProfile { //plan ที่จะสร้าง Work กับ Note - Meo
    WinWork,
    WinNote,
    AndroidWork,
    AndroidNote,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)] //Sectionนี้ไว้รับค่าและกําหนดตัวแปล - Moi
pub struct Point2D {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)] //Sectionนี้ไว้รับค่าและกําหนดตัวแปล - Moei
pub struct Rect2D {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)] //Sectionนี้ไว้รับค่าและกําหนดตัวแปล - Moei
pub struct StrokePoint {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub timestamp_ms: u64,
}

/// Platform-agnostic core commands emitted by the 4 Input Adapters
/// (`WinWork`, `WinNote`, `AndroidWork`, `AndroidNote`).
///
/// Ink strokes are rendered optimistically on the Canvas 2D layer first and
/// batched into `DrawStrokePoints` to avoid per-frame IPC overhead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)] //Function หลักๆที่จะต้องมีในการใช้งานModuleของNote/Work - Moei
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CoreCommand {
    PanViewport { dx: f32, dy: f32 },
    ZoomAt { factor: f32, anchor: Point2D },
    SelectAt { pos: Point2D, additive: bool },
    /// Two-stage activation: tapping an already-selected Work object enters edit mode.
    InteractAt { pos: Point2D },
    DeselectAll,
    TranslateSelection { dx: f32, dy: f32 },
    MarqueeSelect { rect: Rect2D },
    /// Node-edge wiring (`Shift + Right-Click` drag from source to target in Work).
    ConnectObjects { from: Point2D, to: Point2D },
    OpenContextMenu { pos: Point2D },
    ToggleLayerInspector,
    ToggleEraser,
    ExitEraser,
    EraseAt { pos: Point2D, radius: f32 },
    DrawStrokeBegin { stroke_id: u64, start: StrokePoint },
    DrawStrokePoints { stroke_id: u64, points: Vec<StrokePoint> },
    DrawStrokeEnd { stroke_id: u64 },
    LassoBegin { start: Point2D },
    LassoPoints { points: Vec<Point2D> },
    LassoEnd,
    Undo,
    Redo,
}
