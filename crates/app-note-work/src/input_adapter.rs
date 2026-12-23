use app_core::{CoreCommand, InputProfile, Point2D, Rect2D, StrokePoint};
use serde::{Deserialize, Serialize};

/// Euclidean distance threshold (4px–6px per spec) separating Tap from Drag on Windows.
pub const WIN_DRAG_THRESHOLD_PX: f32 = 5.0;
pub const DEFAULT_ERASER_RADIUS: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKey {
    Escape,
    Undo,
    Redo,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RawInputEvent {
    PointerDown {
        pos: Point2D,
        button: MouseButton,
        modifiers: Modifiers,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        timestamp_ms: u64,
        hit_object: bool,
        hit_selected_object: bool,
        hit_lasso_bounds: bool,
    },
    PointerMove {
        pos: Point2D,
        modifiers: Modifiers,
        pressure: f32,
        tilt_x: f32,
        tilt_y: f32,
        timestamp_ms: u64,
    },
    PointerUp {
        pos: Point2D,
        button: MouseButton,
        modifiers: Modifiers,
        timestamp_ms: u64,
    },
    Wheel {
        delta_y: f32,
        pos: Point2D,
        modifiers: Modifiers,
    },
    KeyDown {
        key: InputKey,
    },
}

fn euclidean_dist(a: Point2D, b: Point2D) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    (dx * dx + dy * dy).sqrt()
}

fn rect_from_points(a: Point2D, b: Point2D) -> Rect2D {
    Rect2D {
        x: a.x.min(b.x),
        y: a.y.min(b.y),
        width: (b.x - a.x).abs(),
        height: (b.y - a.y).abs(),
    }
}

fn wheel_zoom_factor(delta_y: f32) -> f32 {
    if delta_y < 0.0 { 1.1 } else { 1.0 / 1.1 }
}

// ---------------------------------------------------------------------------
// WinWorkAdapter — Controlling (Windows; Work) per SPEC app.md
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum WorkPointerState {
    Idle,
    Pending {
        start: Point2D,
        button: MouseButton,
        modifiers: Modifiers,
        hit_object: bool,
        hit_selected_object: bool,
    },
    Panning {
        last: Point2D,
    },
    DraggingSelection {
        last: Point2D,
    },
    Marquee {
        start: Point2D,
        current: Point2D,
    },
    Wiring {
        start: Point2D,
        current: Point2D,
    },
    Erasing,
}

/// Windows Work Input Adapter (`InputProfile::WinWork`):
/// - Left-Click (Hold > 5px) on object -> Drag object; on empty -> Pan viewport
/// - Left-Click (Tap <= 5px) -> Select object (or Interact if already selected) / Deselect on empty
/// - Shift + Left-Click (Hold) -> Forced Pan viewport
/// - Shift + Right-Click (Hold) -> Wire connector between two objects (`ConnectObjects`)
/// - Right-Click (Hold > 5px) -> Marquee Select (`MarqueeSelect`)
/// - Right-Click (Tap <= 5px) -> Open Context Menu (`OpenContextMenu`)
/// - Alt + Right-Click (Tap) -> Toggle Layer Inspector (`ToggleLayerInspector`)
pub struct WinWorkAdapter {
    state: WorkPointerState,
    drag_threshold: f32,
    eraser_active: bool,
    eraser_radius: f32,
}

impl Default for WinWorkAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl WinWorkAdapter {
    pub fn new() -> Self {
        Self {
            state: WorkPointerState::Idle,
            drag_threshold: WIN_DRAG_THRESHOLD_PX,
            eraser_active: false,
            eraser_radius: DEFAULT_ERASER_RADIUS,
        }
    }

    pub fn profile(&self) -> InputProfile {
        InputProfile::WinWork
    }

    pub fn is_eraser_active(&self) -> bool {
        self.eraser_active
    }

    pub fn toggle_eraser(&mut self) -> CoreCommand {
        self.eraser_active = !self.eraser_active;
        CoreCommand::ToggleEraser
    }

    pub fn marquee_preview(&self) -> Option<Rect2D> {
        match self.state {
            WorkPointerState::Marquee { start, current } => Some(rect_from_points(start, current)),
            _ => None,
        }
    }

    pub fn wiring_preview(&self) -> Option<(Point2D, Point2D)> {
        match self.state {
            WorkPointerState::Wiring { start, current } => Some((start, current)),
            _ => None,
        }
    }

    pub fn handle_event(&mut self, event: RawInputEvent) -> Vec<CoreCommand> {
        let mut cmds = Vec::new();
        match event {
            RawInputEvent::KeyDown { key } => match key {
                InputKey::Escape => {
                    self.state = WorkPointerState::Idle;
                    if self.eraser_active {
                        self.eraser_active = false;
                        cmds.push(CoreCommand::ExitEraser);
                    } else {
                        cmds.push(CoreCommand::DeselectAll);
                    }
                }
                InputKey::Undo => cmds.push(CoreCommand::Undo),
                InputKey::Redo => cmds.push(CoreCommand::Redo),
            },
            RawInputEvent::Wheel {
                delta_y,
                pos,
                modifiers,
            } => {
                if modifiers.ctrl {
                    cmds.push(CoreCommand::ZoomAt {
                        factor: wheel_zoom_factor(delta_y),
                        anchor: pos,
                    });
                } else if modifiers.shift {
                    cmds.push(CoreCommand::PanViewport {
                        dx: -delta_y,
                        dy: 0.0,
                    });
                } else {
                    cmds.push(CoreCommand::PanViewport {
                        dx: 0.0,
                        dy: -delta_y,
                    });
                }
            }
            RawInputEvent::PointerDown {
                pos,
                button,
                modifiers,
                hit_object,
                hit_selected_object,
                ..
            } => {
                if button == MouseButton::Middle {
                    self.eraser_active = !self.eraser_active;
                    self.state = WorkPointerState::Idle;
                    cmds.push(CoreCommand::ToggleEraser);
                    return cmds;
                }
                if button == MouseButton::Left && self.eraser_active && !modifiers.shift {
                    self.state = WorkPointerState::Erasing;
                    cmds.push(CoreCommand::EraseAt {
                        pos,
                        radius: self.eraser_radius,
                    });
                    return cmds;
                }
                self.state = WorkPointerState::Pending {
                    start: pos,
                    button,
                    modifiers,
                    hit_object,
                    hit_selected_object,
                };
            }
            RawInputEvent::PointerMove { pos, .. } => match self.state {
                WorkPointerState::Idle => {}
                WorkPointerState::Erasing => {
                    cmds.push(CoreCommand::EraseAt {
                        pos,
                        radius: self.eraser_radius,
                    });
                }
                WorkPointerState::Pending {
                    start,
                    button,
                    modifiers,
                    hit_object,
                    hit_selected_object,
                } => {
                    if euclidean_dist(start, pos) <= self.drag_threshold {
                        return cmds;
                    }
                    let dx = pos.x - start.x;
                    let dy = pos.y - start.y;
                    match button {
                        MouseButton::Left => {
                            if modifiers.shift || !hit_object {
                                self.state = WorkPointerState::Panning { last: pos };
                                cmds.push(CoreCommand::PanViewport { dx, dy });
                            } else {
                                if !hit_selected_object {
                                    cmds.push(CoreCommand::SelectAt {
                                        pos: start,
                                        additive: false,
                                    });
                                }
                                self.state = WorkPointerState::DraggingSelection { last: pos };
                                cmds.push(CoreCommand::TranslateSelection { dx, dy });
                            }
                        }
                        MouseButton::Right => {
                            if modifiers.shift {
                                self.state = WorkPointerState::Wiring {
                                    start,
                                    current: pos,
                                };
                            } else if !modifiers.alt {
                                self.state = WorkPointerState::Marquee {
                                    start,
                                    current: pos,
                                };
                                cmds.push(CoreCommand::MarqueeSelect {
                                    rect: rect_from_points(start, pos),
                                });
                            }
                        }
                        MouseButton::Middle => {}
                    }
                }
                WorkPointerState::Panning { last } => {
                    let dx = pos.x - last.x;
                    let dy = pos.y - last.y;
                    self.state = WorkPointerState::Panning { last: pos };
                    cmds.push(CoreCommand::PanViewport { dx, dy });
                }
                WorkPointerState::DraggingSelection { last } => {
                    let dx = pos.x - last.x;
                    let dy = pos.y - last.y;
                    self.state = WorkPointerState::DraggingSelection { last: pos };
                    cmds.push(CoreCommand::TranslateSelection { dx, dy });
                }
                WorkPointerState::Marquee { start, .. } => {
                    self.state = WorkPointerState::Marquee {
                        start,
                        current: pos,
                    };
                    cmds.push(CoreCommand::MarqueeSelect {
                        rect: rect_from_points(start, pos),
                    });
                }
                WorkPointerState::Wiring { start, .. } => {
                    self.state = WorkPointerState::Wiring {
                        start,
                        current: pos,
                    };
                }
            },
            RawInputEvent::PointerUp { pos, .. } => {
                let prev = self.state;
                self.state = WorkPointerState::Idle;
                match prev {
                    WorkPointerState::Pending {
                        button,
                        modifiers,
                        hit_object,
                        hit_selected_object,
                        ..
                    } => match button {
                        MouseButton::Left => {
                            if hit_selected_object && !modifiers.shift {
                                cmds.push(CoreCommand::InteractAt { pos });
                            } else if hit_object {
                                cmds.push(CoreCommand::SelectAt {
                                    pos,
                                    additive: modifiers.shift,
                                });
                            } else {
                                cmds.push(CoreCommand::DeselectAll);
                            }
                        }
                        MouseButton::Right => {
                            if modifiers.alt {
                                cmds.push(CoreCommand::ToggleLayerInspector);
                            } else if !modifiers.shift {
                                cmds.push(CoreCommand::OpenContextMenu { pos });
                            }
                        }
                        MouseButton::Middle => {}
                    },
                    WorkPointerState::Wiring { start, .. } => {
                        cmds.push(CoreCommand::ConnectObjects { from: start, to: pos });
                    }
                    WorkPointerState::Marquee { start, .. } => {
                        cmds.push(CoreCommand::MarqueeSelect {
                            rect: rect_from_points(start, pos),
                        });
                    }
                    _ => {}
                }
            }
        }
        cmds
    }
}

// ---------------------------------------------------------------------------
// WinNoteAdapter — Controlling (Windows; Note) per SPEC app.md
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum NotePointerState {
    Idle,
    Drawing {
        stroke_id: String,
    },
    Erasing,
    DraggingSelection {
        last: Point2D,
    },
    RightPending {
        start: Point2D,
    },
    Panning {
        last: Point2D,
    },
    Lassoing,
}

/// Windows Note Input Adapter (`InputProfile::WinNote`):
/// - Left-Click (Click/Hold) -> Draw vector ink (or Erase if Eraser active, or Drag if inside Lasso bounds)
/// - Middle-Click -> Toggle Stroke Eraser mode (`ToggleEraser`); `Esc` exits Eraser (`ExitEraser`)
/// - Right-Click (Hold > 5px) -> Forced Pan viewport (`PanViewport`)
/// - Right-Click (Tap <= 5px) -> Open Context Menu (`OpenContextMenu`)
/// - Shift + Right-Click (Hold) -> Circle-to-move / Circle-to-cut Lasso (`LassoBegin`/`LassoPoints`/`LassoEnd`)
/// - Mouse Wheel -> Vertical scroll (`PanViewport`); `Ctrl + Mouse Wheel` -> Zoom-to-Cursor (`ZoomAt`)
pub struct WinNoteAdapter {
    state: NotePointerState,
    drag_threshold: f32,
    eraser_active: bool,
    eraser_radius: f32,
    next_stroke_id: u64,
}

impl Default for WinNoteAdapter {
    fn default() -> Self {
        Self::new(1)
    }
}

impl WinNoteAdapter {
    pub fn new(initial_stroke_id: u64) -> Self {
        Self {
            state: NotePointerState::Idle,
            drag_threshold: WIN_DRAG_THRESHOLD_PX,
            eraser_active: false,
            eraser_radius: DEFAULT_ERASER_RADIUS,
            next_stroke_id: initial_stroke_id.max(1),
        }
    }

    pub fn profile(&self) -> InputProfile {
        InputProfile::WinNote
    }

    pub fn is_eraser_active(&self) -> bool {
        self.eraser_active
    }

    pub fn set_eraser_radius(&mut self, radius: f32) {
        self.eraser_radius = radius.max(2.0);
    }

    pub fn handle_event(&mut self, event: RawInputEvent) -> Vec<CoreCommand> {
        let mut cmds = Vec::new();
        match event {
            RawInputEvent::KeyDown { key } => match key {
                InputKey::Escape => {
                    self.state = NotePointerState::Idle;
                    if self.eraser_active {
                        self.eraser_active = false;
                        cmds.push(CoreCommand::ExitEraser);
                    } else {
                        cmds.push(CoreCommand::DeselectAll);
                    }
                }
                InputKey::Undo => cmds.push(CoreCommand::Undo),
                InputKey::Redo => cmds.push(CoreCommand::Redo),
            },
            RawInputEvent::Wheel {
                delta_y,
                pos,
                modifiers,
            } => {
                if modifiers.ctrl {
                    cmds.push(CoreCommand::ZoomAt {
                        factor: wheel_zoom_factor(delta_y),
                        anchor: pos,
                    });
                } else {
                    cmds.push(CoreCommand::PanViewport {
                        dx: 0.0,
                        dy: -delta_y,
                    });
                }
            }
            RawInputEvent::PointerDown {
                pos,
                button,
                modifiers,
                pressure,
                tilt_x,
                tilt_y,
                timestamp_ms,
                hit_lasso_bounds,
                ..
            } => match button {
                MouseButton::Middle => {
                    self.eraser_active = !self.eraser_active;
                    self.state = NotePointerState::Idle;
                    cmds.push(CoreCommand::ToggleEraser);
                }
                MouseButton::Left => {
                    if self.eraser_active {
                        self.state = NotePointerState::Erasing;
                        cmds.push(CoreCommand::EraseAt {
                            pos,
                            radius: self.eraser_radius,
                        });
                    } else if hit_lasso_bounds {
                        self.state = NotePointerState::DraggingSelection { last: pos };
                    } else {
                        let stroke_id = format!("local:{}", self.next_stroke_id);
                        self.next_stroke_id += 1;
                        self.state = NotePointerState::Drawing {
                            stroke_id: stroke_id.clone(),
                        };
                        cmds.push(CoreCommand::DrawStrokeBegin {
                            stroke_id,
                            start: StrokePoint {
                                x: pos.x,
                                y: pos.y,
                                pressure,
                                tilt_x,
                                tilt_y,
                                timestamp_ms,
                            },
                        });
                    }
                }
                MouseButton::Right => {
                    if modifiers.shift {
                        self.state = NotePointerState::Lassoing;
                        cmds.push(CoreCommand::LassoBegin { start: pos });
                    } else {
                        self.state = NotePointerState::RightPending { start: pos };
                    }
                }
            },
            RawInputEvent::PointerMove {
                pos,
                pressure,
                tilt_x,
                tilt_y,
                timestamp_ms,
                ..
            } => match &self.state {
                NotePointerState::Idle => {}
                NotePointerState::Drawing { stroke_id } => {
                    cmds.push(CoreCommand::DrawStrokePoints {
                        stroke_id: stroke_id.clone(),
                        points: vec![StrokePoint {
                            x: pos.x,
                            y: pos.y,
                            pressure,
                            tilt_x,
                            tilt_y,
                            timestamp_ms,
                        }],
                    });
                }
                NotePointerState::Erasing => {
                    cmds.push(CoreCommand::EraseAt {
                        pos,
                        radius: self.eraser_radius,
                    });
                }
                NotePointerState::DraggingSelection { last } => {
                    let dx = pos.x - last.x;
                    let dy = pos.y - last.y;
                    self.state = NotePointerState::DraggingSelection { last: pos };
                    cmds.push(CoreCommand::TranslateSelection { dx, dy });
                }
                NotePointerState::RightPending { start } => {
                    let start = *start;
                    if euclidean_dist(start, pos) > self.drag_threshold {
                        self.state = NotePointerState::Panning { last: pos };
                        cmds.push(CoreCommand::PanViewport {
                            dx: pos.x - start.x,
                            dy: pos.y - start.y,
                        });
                    }
                }
                NotePointerState::Panning { last } => {
                    let dx = pos.x - last.x;
                    let dy = pos.y - last.y;
                    self.state = NotePointerState::Panning { last: pos };
                    cmds.push(CoreCommand::PanViewport { dx, dy });
                }
                NotePointerState::Lassoing => {
                    cmds.push(CoreCommand::LassoPoints { points: vec![pos] });
                }
            },
            RawInputEvent::PointerUp { pos, .. } => {
                let prev = std::mem::replace(&mut self.state, NotePointerState::Idle);
                match prev {
                    NotePointerState::Drawing { stroke_id } => {
                        cmds.push(CoreCommand::DrawStrokeEnd { stroke_id });
                    }
                    NotePointerState::RightPending { .. } => {
                        cmds.push(CoreCommand::OpenContextMenu { pos });
                    }
                    NotePointerState::Lassoing => {
                        cmds.push(CoreCommand::LassoEnd);
                    }
                    _ => {}
                }
            }
        }
        cmds
    }
}
