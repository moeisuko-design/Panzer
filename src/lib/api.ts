import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  DEFAULT_SETTINGS,
  type AiChatMessage,
  type AiStatusSnapshot,
  type AiSummarizeOutput,
  type AiTestResult,
  type AngleMode,
  type AppSettings,
  type Bookmark,
  type BrowserBounds,
  type BrowserStateSnapshot,
  type CalcEvalOutput,
  type CalcStateSnapshot,
  type DashboardSnapshot,
  type DownloadNotice,
  type EntityId,
  type FileKind,
  type HistoryEntry,
  type JoinApprovalMode,
  type ModuleId,
  type ModuleUsage,
  type NoteDeltaPatch,
  type NoteStateSnapshot,
  type P2pRoomSnapshot,
  type PageSection,
  type PenKind,
  type PendingWorkNote,
  type PermissionTier,
  type Point2D,
  type ReaderOutlineResponse,
  type RecentFile,
  type Rect2D,
  type RoomDocKind,
  type StrokePoint,
  type WorkAgentChatOutput,
  type WorkDeltaPatch,
  type WorkObjectKind,
  type WorkStateSnapshot,
} from "./types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function getDashboardSnapshot(): Promise<DashboardSnapshot> {
  if (!isTauriRuntime()) {
    return {
      recent_files: [],
      bookmarks: [],
      settings: { ...DEFAULT_SETTINGS },
      active_modules: [],
    };
  }
  return invoke<DashboardSnapshot>("get_dashboard_snapshot");
}

export async function switchModule(module: ModuleId): Promise<ModuleUsage[]> {
  if (!isTauriRuntime()) {
    return module === "dashboard" ? [] : [{ module, window_count: 1 }];
  }
  return invoke<ModuleUsage[]>("switch_module", { module });
}

export async function popoutModule(module: ModuleId): Promise<string> {
  if (!isTauriRuntime()) {
    window.open(`?module=${module}&popout=1`, "_blank", "width=1100,height=760");
    return `browser-popout-${module}`;
  }
  return invoke<string>("popout_module", { module });
}

export async function upsertRecentFile(
  path: string,
  title: string,
  kind: FileKind,
): Promise<RecentFile> {
  if (!isTauriRuntime()) {
    return { id: Date.now(), path, title, kind, last_opened_at: Date.now() };
  }
  return invoke<RecentFile>("upsert_recent_file", { path, title, kind });
}

export async function removeRecentFile(id: number): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("remove_recent_file", { id });
}

export async function upsertBookmark(
  url: string,
  title: string,
  folder: string,
): Promise<Bookmark> {
  if (!isTauriRuntime()) {
    return { id: Date.now(), url, title, folder, created_at: Date.now() };
  }
  return invoke<Bookmark>("upsert_bookmark", { url, title, folder });
}

export async function removeBookmark(id: number): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("remove_bookmark", { id });
}

export async function saveSettings(settings: AppSettings): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("save_settings", { settings });
}

export async function onModulesChanged(
  handler: (usage: ModuleUsage[]) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<ModuleUsage[]>("shell:modules-changed", (event) => {
    handler(event.payload);
  });
}

export async function browserGetState(): Promise<BrowserStateSnapshot> {
  if (!isTauriRuntime()) return { tabs: [], active_tab_id: null, blocked_count: 0 };
  return invoke<BrowserStateSnapshot>("browser_get_state");
}

export async function browserRestorePopout(
  bounds: BrowserBounds,
): Promise<BrowserStateSnapshot> {
  if (!isTauriRuntime()) return { tabs: [], active_tab_id: null, blocked_count: 0 };
  return invoke<BrowserStateSnapshot>("browser_restore_popout", { bounds });
}

export async function browserOpenTab(
  input: string,
  bounds: BrowserBounds,
): Promise<BrowserStateSnapshot> {
  if (!isTauriRuntime()) return { tabs: [], active_tab_id: null, blocked_count: 0 };
  return invoke<BrowserStateSnapshot>("browser_open_tab", { input, bounds });
}

export async function browserNavigate(
  tabId: number,
  input: string,
): Promise<BrowserStateSnapshot> {
  if (!isTauriRuntime()) return { tabs: [], active_tab_id: null, blocked_count: 0 };
  return invoke<BrowserStateSnapshot>("browser_navigate", { tabId, input });
}

export async function browserSwitchTab(tabId: number): Promise<BrowserStateSnapshot> {
  if (!isTauriRuntime()) return { tabs: [], active_tab_id: null, blocked_count: 0 };
  return invoke<BrowserStateSnapshot>("browser_switch_tab", { tabId });
}

export async function browserCloseTab(tabId: number): Promise<BrowserStateSnapshot> {
  if (!isTauriRuntime()) return { tabs: [], active_tab_id: null, blocked_count: 0 };
  return invoke<BrowserStateSnapshot>("browser_close_tab", { tabId });
}

export async function browserReopenClosedTab(
  bounds: BrowserBounds,
): Promise<BrowserStateSnapshot> {
  if (!isTauriRuntime()) return { tabs: [], active_tab_id: null, blocked_count: 0 };
  return invoke<BrowserStateSnapshot>("browser_reopen_closed_tab", { bounds });
}

export async function browserHibernateTab(tabId: number): Promise<BrowserStateSnapshot> {
  if (!isTauriRuntime()) return { tabs: [], active_tab_id: null, blocked_count: 0 };
  return invoke<BrowserStateSnapshot>("browser_hibernate_tab", { tabId });
}

export async function browserSetBounds(bounds: BrowserBounds): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("browser_set_bounds", { bounds });
}

export async function browserAction(
  tabId: number,
  action: "back" | "forward" | "reload" | "stop",
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("browser_action", { tabId, action });
}

export async function browserListHistory(limit = 50): Promise<HistoryEntry[]> {
  if (!isTauriRuntime()) return [];
  return invoke<HistoryEntry[]>("browser_list_history", { limit });
}

export async function browserClearHistory(): Promise<number> {
  if (!isTauriRuntime()) return 0;
  return invoke<number>("browser_clear_history");
}

export async function browserClearCookies(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("browser_clear_cookies");
}

export async function browserReaderOutline(tabId: number): Promise<ReaderOutlineResponse> {
  if (!isTauriRuntime()) return { url: "", title: "", sections: [] };
  return invoke<ReaderOutlineResponse>("browser_reader_outline", { tabId });
}

export async function browserReaderReadSection(sectionId: number): Promise<PageSection> {
  if (!isTauriRuntime()) return { id: sectionId, level: 0, heading: "", body: "" };
  return invoke<PageSection>("browser_reader_read_section", { sectionId });
}

export async function browserReaderSendToWork(sectionId: number): Promise<PendingWorkNote> {
  if (!isTauriRuntime()) return { title: "", source_url: "", content: "" };
  return invoke<PendingWorkNote>("browser_reader_send_to_work", { sectionId });
}

export async function onBrowserStateChanged(
  handler: (snapshot: BrowserStateSnapshot) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<BrowserStateSnapshot>("browser:state-changed", (event) => {
    handler(event.payload);
  });
}

export async function onBrowserDownloadStarted(
  handler: (notice: DownloadNotice) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<DownloadNotice>("browser:download-started", (event) => {
    handler(event.payload);
  });
}

export type BrowserShortcut =
  | "new_tab"
  | "close_tab"
  | "reopen_tab"
  | "focus_omnibox"
  | "reload"
  | "back"
  | "forward"
  | "next_tab"
  | "prev_tab"
  | "tab_1"
  | "tab_2"
  | "tab_3"
  | "tab_4"
  | "tab_5"
  | "tab_6"
  | "tab_7"
  | "tab_8"
  | "tab_last"
  | "toggle_calc";

export async function onBrowserShortcut(
  handler: (action: BrowserShortcut) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<BrowserShortcut>("browser:shortcut", (event) => {
    handler(event.payload);
  });
}

const EMPTY_CALC_STATE: CalcStateSnapshot = {
  angle_mode: "deg",
  expression: "",
  last_result: "",
  last_is_approx: false,
  history: [],
  variables: [],
};

export async function openCalculatorPopup(): Promise<void> {
  if (!isTauriRuntime()) {
    window.open("?popup=calc", "meitnerium-calc", "width=356,height=548");
    return;
  }
  await invoke("open_calculator_popup");
}

export async function toggleCalculatorPopup(): Promise<boolean> {
  if (!isTauriRuntime()) {
    window.open("?popup=calc", "meitnerium-calc", "width=356,height=548");
    return true;
  }
  return invoke<boolean>("toggle_calculator_popup");
}

export async function calcGetState(): Promise<CalcStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_CALC_STATE };
  return invoke<CalcStateSnapshot>("calc_get_state");
}

export async function calcEvaluate(expression: string): Promise<CalcEvalOutput> {
  if (!isTauriRuntime()) {
    return {
      result: "",
      is_approx: false,
      assigned_var: null,
      state: { ...EMPTY_CALC_STATE, expression },
    };
  }
  return invoke<CalcEvalOutput>("calc_evaluate", { expression });
}

export async function calcSetAngleMode(mode: AngleMode): Promise<CalcStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_CALC_STATE, angle_mode: mode };
  return invoke<CalcStateSnapshot>("calc_set_angle_mode", { mode });
}

export async function calcSetExpression(expression: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("calc_set_expression", { expression });
}

export async function calcClearHistory(): Promise<CalcStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_CALC_STATE };
  return invoke<CalcStateSnapshot>("calc_clear_history");
}

export async function calcClearVariables(): Promise<CalcStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_CALC_STATE };
  return invoke<CalcStateSnapshot>("calc_clear_variables");
}

export async function calcDeleteVariable(name: string): Promise<CalcStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_CALC_STATE };
  return invoke<CalcStateSnapshot>("calc_delete_variable", { name });
}

export async function onCalcStateChanged(
  handler: (snapshot: CalcStateSnapshot) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<CalcStateSnapshot>("calc:state-changed", (event) => {
    handler(event.payload);
  });
}

const EMPTY_NOTE_STATE: NoteStateSnapshot = {
  doc_generation: 1,
  file_path: null,
  title: "Untitled Note",
  dirty: false,
  has_embedded_pdf: false,
  pdf_original_name: null,
  pages: [{ id: "1", width: 595, height: 842, background: { type: "ruled", spacing: 28 } }],
  strokes: [],
  selected_stroke_ids: [],
  selection_bounds: null,
  active_pen: "ballpoint",
  active_color: "#111111",
  active_width: 2.5,
  can_undo: false,
  can_redo: false,
};

const EMPTY_NOTE_DELTA: NoteDeltaPatch = {
  doc_generation: 1,
  dirty: false,
  can_undo: false,
  can_redo: false,
  upserted_strokes: [],
  removed_stroke_ids: [],
  added_pages: [],
  selected_stroke_ids: null,
  selection_bounds: undefined,
  full_snapshot: null,
};

export async function noteGetState(): Promise<NoteStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_STATE };
  return invoke<NoteStateSnapshot>("note_get_state");
}

export async function noteNewBlank(title: string, background: string): Promise<NoteStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_STATE, title };
  return invoke<NoteStateSnapshot>("note_new_blank", { title, background });
}

export async function noteAddPage(background: string): Promise<NoteDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_DELTA };
  return invoke<NoteDeltaPatch>("note_add_page", { background });
}

export async function noteImportPdf(path: string | null = null): Promise<NoteStateSnapshot | null> {
  if (!isTauriRuntime()) return null;
  return invoke<NoteStateSnapshot | null>("note_import_pdf", { path });
}

export async function noteOpenFile(path: string | null = null): Promise<NoteStateSnapshot | null> {
  if (!isTauriRuntime()) return null;
  return invoke<NoteStateSnapshot | null>("note_open_file", { path });
}

export async function noteSaveFile(saveAs = false): Promise<NoteStateSnapshot | null> {
  if (!isTauriRuntime()) return null;
  return invoke<NoteStateSnapshot | null>("note_save_file", { saveAs });
}

export async function noteSetTool(
  pen: PenKind,
  color: string,
  width: number,
): Promise<NoteStateSnapshot> {
  if (!isTauriRuntime()) {
    return { ...EMPTY_NOTE_STATE, active_pen: pen, active_color: color, active_width: width };
  }
  return invoke<NoteStateSnapshot>("note_set_tool", { pen, color, width });
}

export async function noteCommitStroke(
  pageId: EntityId,
  points: StrokePoint[],
): Promise<NoteDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_DELTA };
  return invoke<NoteDeltaPatch>("note_commit_stroke", { pageId, points });
}

export async function noteEraseAt(
  pageId: EntityId,
  x: number,
  y: number,
  radius: number,
): Promise<NoteDeltaPatch | null> {
  if (!isTauriRuntime()) return null;
  return invoke<NoteDeltaPatch | null>("note_erase_at", { pageId, x, y, radius });
}

export async function noteLassoSelect(
  pageId: EntityId,
  polygon: Point2D[],
): Promise<NoteDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_DELTA };
  return invoke<NoteDeltaPatch>("note_lasso_select", { pageId, polygon });
}

export async function noteTranslateSelection(dx: number, dy: number): Promise<NoteDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_DELTA };
  return invoke<NoteDeltaPatch>("note_translate_selection", { dx, dy });
}

export async function noteCutSelection(): Promise<NoteDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_DELTA };
  return invoke<NoteDeltaPatch>("note_cut_selection");
}

export async function noteClearSelection(): Promise<NoteDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_DELTA };
  return invoke<NoteDeltaPatch>("note_clear_selection");
}

export async function noteUndo(): Promise<NoteStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_STATE };
  return invoke<NoteStateSnapshot>("note_undo");
}

export async function noteRedo(): Promise<NoteStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_NOTE_STATE };
  return invoke<NoteStateSnapshot>("note_redo");
}

export async function noteRenderPdfPage(
  docGeneration: number,
  pageIndex: number,
  widthPx: number,
): Promise<ArrayBuffer> {
  if (!isTauriRuntime()) return new ArrayBuffer(0);
  return invoke<ArrayBuffer>("note_render_pdf_page", { docGeneration, pageIndex, widthPx });
}

export async function noteExportPdf(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  return invoke<string | null>("note_export_pdf");
}

export async function onNoteStatus(handler: (status: string) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<string>("note:status", (event) => {
    handler(event.payload);
  });
}

export async function onNoteDelta(handler: (patch: NoteDeltaPatch) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<NoteDeltaPatch>("note:delta", (event) => {
    handler(event.payload);
  });
}

const EMPTY_WORK_STATE: WorkStateSnapshot = {
  doc_generation: 1,
  file_path: null,
  title: "Untitled Work",
  dirty: false,
  grid_size: 24,
  snap_to_grid: true,
  objects: [],
  connectors: [],
  strokes: [],
  selected_object_ids: [],
  can_undo: false,
  can_redo: false,
  pending_browser_notes_count: 0,
};

const EMPTY_WORK_DELTA: WorkDeltaPatch = {
  doc_generation: 1,
  dirty: false,
  can_undo: false,
  can_redo: false,
  title: null,
  snap_to_grid: null,
  pending_browser_notes_count: null,
  upserted_objects: [],
  removed_object_ids: [],
  upserted_connectors: [],
  removed_connector_ids: [],
  upserted_strokes: [],
  removed_stroke_ids: [],
  selected_object_ids: null,
  full_snapshot: null,
};

export async function workGetState(): Promise<WorkStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_STATE };
  return invoke<WorkStateSnapshot>("work_get_state");
}

export async function workNewBoard(title: string): Promise<WorkStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_STATE, title };
  return invoke<WorkStateSnapshot>("work_new_board", { title });
}

export async function workSetTitle(title: string): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA, title };
  return invoke<WorkDeltaPatch>("work_set_title", { title });
}

export async function workOpenFile(path: string | null = null): Promise<WorkStateSnapshot | null> {
  if (!isTauriRuntime()) return null;
  return invoke<WorkStateSnapshot | null>("work_open_file", { path });
}

export async function workSaveFile(saveAs = false): Promise<WorkStateSnapshot | null> {
  if (!isTauriRuntime()) return null;
  return invoke<WorkStateSnapshot | null>("work_save_file", { saveAs });
}

export async function workAddObject(
  rect: Rect2D,
  kind: WorkObjectKind,
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_add_object", { rect, kind });
}

export async function workUpdateObject(
  id: EntityId,
  kind: WorkObjectKind,
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_update_object", { id, kind });
}

export async function workToggleChecklistItem(
  cardId: EntityId,
  itemId: EntityId,
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_toggle_checklist_item", { cardId, itemId });
}

export async function workSetTableCell(
  cardId: EntityId,
  row: number,
  col: number,
  value: string,
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_set_table_cell", { cardId, row, col, value });
}

export async function workResizeObject(
  id: EntityId,
  width: number,
  height: number,
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_resize_object", { id, width, height });
}

export async function workDeleteObjects(ids: EntityId[]): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_delete_objects", { ids });
}

export async function workDeleteSelected(): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_delete_selected");
}

export async function workSelectAt(
  x: number,
  y: number,
  additive: boolean,
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_select_at", { x, y, additive });
}

export async function workSelectById(id: EntityId, additive: boolean): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_select_by_id", { id, additive });
}

export async function workMarqueeSelect(rect: Rect2D): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_marquee_select", { rect });
}

export async function workClearSelection(): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_clear_selection");
}

export async function workTranslateSelection(dx: number, dy: number): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_translate_selection", { dx, dy });
}

export async function workConnectObjects(
  fromX: number,
  fromY: number,
  toX: number,
  toY: number,
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_connect_objects", { fromX, fromY, toX, toY });
}

export async function workConnectObjectIds(ids: EntityId[]): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_connect_object_ids", { ids });
}

export async function workDeleteConnectors(ids: EntityId[]): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_delete_connectors", { ids });
}

export async function onWorkAssetReady(
  handler: (assetName: string) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<string>("work:asset-ready", (event) => {
    handler(event.payload);
  });
}

export async function workCommitStroke(
  color: string,
  width: number,
  points: StrokePoint[],
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_commit_stroke", { color, width, points });
}

export async function workEraseAt(
  x: number,
  y: number,
  radius: number,
): Promise<WorkDeltaPatch | null> {
  if (!isTauriRuntime()) return null;
  return invoke<WorkDeltaPatch | null>("work_erase_at", { x, y, radius });
}

export async function workSetLayer(
  id: EntityId,
  visible: boolean | null,
  locked: boolean | null,
  zDelta: number | null,
): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA };
  return invoke<WorkDeltaPatch>("work_set_layer", { id, visible, locked, zDelta });
}

export async function workSetGridSnap(snap: boolean): Promise<WorkDeltaPatch> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_DELTA, snap_to_grid: snap };
  return invoke<WorkDeltaPatch>("work_set_grid_snap", { snap });
}

export async function onWorkDelta(handler: (patch: WorkDeltaPatch) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<WorkDeltaPatch>("work:delta", (event) => {
    handler(event.payload);
  });
}

export async function workUndo(): Promise<WorkStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_STATE };
  return invoke<WorkStateSnapshot>("work_undo");
}

export async function workRedo(): Promise<WorkStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_STATE };
  return invoke<WorkStateSnapshot>("work_redo");
}

export async function workDrainPendingBrowserNotes(
  anchorX: number,
  anchorY: number,
): Promise<WorkStateSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_WORK_STATE };
  return invoke<WorkStateSnapshot>("work_drain_pending_browser_notes", { anchorX, anchorY });
}

export async function workImportPhoto(x: number, y: number): Promise<WorkStateSnapshot | null> {
  if (!isTauriRuntime()) return null;
  return invoke<WorkStateSnapshot | null>("work_import_photo", { x, y });
}

export async function workImportNote(
  mode: "path" | "image",
  x: number,
  y: number,
): Promise<WorkStateSnapshot | null> {
  if (!isTauriRuntime()) return null;
  return invoke<WorkStateSnapshot | null>("work_import_note", { mode, x, y });
}

export async function workGetAsset(
  docGeneration: number,
  assetName: string,
): Promise<ArrayBuffer> {
  if (!isTauriRuntime()) return new ArrayBuffer(0);
  return invoke<ArrayBuffer>("work_get_asset", { docGeneration, assetName });
}

export async function workExportPdf(
  pngBytes: Uint8Array,
  pageWidthPt: number,
  pageHeightPt: number,
): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  return invoke<string | null>("work_export_pdf", pngBytes, {
    headers: {
      "x-page-width": String(pageWidthPt),
      "x-page-height": String(pageHeightPt),
    },
  });
}

const EMPTY_AI_STATUS: AiStatusSnapshot = {
  provider: "ollama",
  endpoint: "http://127.0.0.1:11434",
  model: "llama3.2",
  has_api_key: false,
  api_key_hint: null,
  requires_api_key: false,
};

export async function aiGetStatus(): Promise<AiStatusSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_AI_STATUS };
  return invoke<AiStatusSnapshot>("ai_get_status");
}

export async function aiSwitchProvider(provider: string): Promise<AppSettings> {
  if (!isTauriRuntime()) return { ...DEFAULT_SETTINGS, ai_provider: provider };
  return invoke<AppSettings>("ai_switch_provider", { provider });
}

export async function aiSetApiKey(
  provider: string,
  apiKey: string,
): Promise<AiStatusSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_AI_STATUS, provider };
  return invoke<AiStatusSnapshot>("ai_set_api_key", { provider, apiKey });
}

export async function aiTestConnection(): Promise<AiTestResult> {
  if (!isTauriRuntime()) {
    return { ok: false, message: "Tauri runtime unavailable", models: [] };
  }
  return invoke<AiTestResult>("ai_test_connection");
}

export async function aiBrowserSummarize(
  sectionId: number | null,
): Promise<AiSummarizeOutput> {
  if (!isTauriRuntime()) {
    return {
      title: "",
      source_url: "",
      summary: "AI summarize requires desktop runtime.",
      provider: "ollama",
      model: "llama3.2",
    };
  }
  return invoke<AiSummarizeOutput>("ai_browser_summarize", { sectionId });
}

export async function aiSendSummaryToWork(
  title: string,
  sourceUrl: string,
  summary: string,
): Promise<PendingWorkNote> {
  if (!isTauriRuntime()) return { title, source_url: sourceUrl, content: summary };
  return invoke<PendingWorkNote>("ai_send_summary_to_work", { title, sourceUrl, summary });
}

export async function aiWorkChat(
  prompt: string,
  history: AiChatMessage[],
  anchorX: number,
  anchorY: number,
): Promise<WorkAgentChatOutput> {
  if (!isTauriRuntime()) {
    return {
      reply: "AI assistant requires desktop runtime.",
      applied_actions: [],
      provider: "ollama",
      model: "llama3.2",
      work_snapshot: { ...EMPTY_WORK_STATE },
    };
  }
  return invoke<WorkAgentChatOutput>("ai_work_chat", {
    prompt,
    history,
    anchorX,
    anchorY,
  });
}

export async function aiWorkCancel(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return invoke<boolean>("ai_work_cancel");
}

const EMPTY_P2P_STATUS: P2pRoomSnapshot = {
  active: false,
  doc_kind: null,
  room_title: "",
  ticket: "",
  my_peer_id: "",
  display_name: "",
  my_role: null,
  am_muted: false,
  local_muted: false,
  room_locked: false,
  approval_mode: "open",
  pending_joins: [],
  peers: [],
  chat_messages: [],
  last_notice: null,
};

export async function p2pGetStatus(): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_get_status");
}

export async function p2pHostRoom(
  docKind: RoomDocKind,
  displayName: string,
  passcode: string | null,
  defaultRole: PermissionTier,
  approvalMode: JoinApprovalMode,
): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_host_room", {
    docKind,
    displayName,
    passcode,
    defaultRole,
    approvalMode,
  });
}

export async function p2pJoinRoom(
  ticket: string,
  displayName: string,
  passcode: string | null,
): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_join_room", {
    ticket,
    displayName,
    passcode,
  });
}

export async function p2pLeaveRoom(): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_leave_room");
}

export async function p2pSendChat(text: string): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_send_chat", { text });
}

export async function p2pSetPeerRole(
  peerId: string,
  role: PermissionTier,
): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_set_peer_role", { peerId, role });
}

export async function p2pSetRoomLocked(locked: boolean): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_set_room_locked", { locked });
}

export async function p2pSetApprovalMode(mode: JoinApprovalMode): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_set_approval_mode", { mode });
}

export async function p2pRespondJoinRequest(
  peerId: string,
  approve: boolean,
): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_respond_join_request", { peerId, approve });
}

export async function p2pSetPeerMuted(
  peerId: string,
  muted: boolean,
): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_set_peer_muted", { peerId, muted });
}

export async function p2pKickPeer(
  peerId: string,
  reason: string | null,
): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_kick_peer", { peerId, reason });
}

export async function p2pSetLocalMute(muted: boolean): Promise<P2pRoomSnapshot> {
  if (!isTauriRuntime()) return { ...EMPTY_P2P_STATUS };
  return invoke<P2pRoomSnapshot>("p2p_set_local_mute", { muted });
}

export async function onP2pStateChanged(
  handler: (snapshot: P2pRoomSnapshot) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return listen<P2pRoomSnapshot>("p2p:state-changed", (event) => {
    handler(event.payload);
  });
}
