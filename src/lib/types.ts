export type ModuleId = "dashboard" | "browser" | "note_work" | "chess";

export type FileKind = "note" | "work";

export interface RecentFile {
  id: number;
  path: string;
  title: string;
  kind: FileKind;
  last_opened_at: number;
}

export interface Bookmark {
  id: number;
  url: string;
  title: string;
  folder: string;
  created_at: number;
}

export interface HistoryEntry {
  id: number;
  url: string;
  title: string;
  visited_at: number;
}

export interface BrowserBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface BrowserTabInfo {
  id: number;
  webview_label: string;
  url: string;
  title: string;
  is_loading: boolean;
  is_playing_audio: boolean;
  hibernated: boolean;
  last_active_ms: number;
}

export interface BrowserStateSnapshot {
  tabs: BrowserTabInfo[];
  active_tab_id: number | null;
  blocked_count: number;
}

export interface DownloadNotice {
  id: number;
  file_path: string;
  file_name: string;
  url: string;
  is_pdf: boolean;
  state: "in_progress" | "completed" | "interrupted";
}

export interface SectionSummary {
  id: number;
  level: number;
  heading: string;
  char_count: number;
  preview: string;
}

export interface PageSection {
  id: number;
  level: number;
  heading: string;
  body: string;
}

export interface ReaderOutlineResponse {
  url: string;
  title: string;
  sections: SectionSummary[];
}

export interface PendingWorkNote {
  title: string;
  source_url: string;
  content: string;
}

export interface AppSettings {
  adblock_enabled: boolean;
  phishing_protection_enabled: boolean;
  study_focus_enabled: boolean;
  tools_enabled: boolean;
  tool_calculator_enabled: boolean;
  tool_popout_enabled: boolean;
  tool_timer_enabled: boolean;
  tool_translate_enabled: boolean;
  tool_vanishing_pen_enabled: boolean;
  developer_tools_enabled: boolean;
  show_fps: boolean;
  default_search_engine: string;
  ai_provider: string;
  ai_endpoint: string;
  ai_model: string;
}

export interface ModuleUsage {
  module: ModuleId;
  window_count: number;
}

export interface DashboardSnapshot {
  recent_files: RecentFile[];
  bookmarks: Bookmark[];
  settings: AppSettings;
  active_modules: ModuleUsage[];
}

export const DEFAULT_SETTINGS: AppSettings = {
  adblock_enabled: true,
  phishing_protection_enabled: true,
  study_focus_enabled: false,
  tools_enabled: true,
  tool_calculator_enabled: true,
  tool_popout_enabled: true,
  tool_timer_enabled: true,
  tool_translate_enabled: true,
  tool_vanishing_pen_enabled: true,
  developer_tools_enabled: true,
  show_fps: false,
  default_search_engine: "duckduckgo",
  ai_provider: "ollama",
  ai_endpoint: "http://127.0.0.1:11434",
  ai_model: "llama3.2",
};

export type AngleMode = "deg" | "rad";

export interface CalcHistoryEntry {
  id: number;
  expression: string;
  result: string;
  is_approx: boolean;
  angle_mode: AngleMode;
}

export interface CalcVariable {
  name: string;
  value: string;
  is_approx: boolean;
}

export interface CalcStateSnapshot {
  angle_mode: AngleMode;
  expression: string;
  last_result: string;
  last_is_approx: boolean;
  history: CalcHistoryEntry[];
  variables: CalcVariable[];
}

export interface CalcEvalOutput {
  result: string;
  is_approx: boolean;
  assigned_var: string | null;
  state: CalcStateSnapshot;
}

export type PenKind = "ballpoint" | "fountain" | "highlighter";

export type EntityId = string;

export interface Point2D {
  x: number;
  y: number;
}

export interface Rect2D {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface StrokePoint {
  x: number;
  y: number;
  pressure: number;
  tilt_x: number;
  tilt_y: number;
  timestamp_ms: number;
}

export type PageBackground =
  | { type: "blank" }
  | { type: "grid"; spacing: number }
  | { type: "ruled"; spacing: number }
  | { type: "dotted"; spacing: number }
  | { type: "pdf_page"; pdf_page_index: number };

export interface NotePage {
  id: EntityId;
  width: number;
  height: number;
  background: PageBackground;
}

export interface InkStroke {
  id: EntityId;
  page_id: EntityId;
  pen: PenKind;
  color: string;
  width: number;
  opacity: number;
  z_index: number;
  points: StrokePoint[];
  bbox: Rect2D;
}

export interface NoteStateSnapshot {
  doc_generation: number;
  file_path: string | null;
  title: string;
  dirty: boolean;
  has_embedded_pdf: boolean;
  pdf_original_name: string | null;
  pages: NotePage[];
  strokes: InkStroke[];
  selected_stroke_ids: EntityId[];
  selection_bounds: Rect2D | null;
  active_pen: PenKind;
  active_color: string;
  active_width: number;
  can_undo: boolean;
  can_redo: boolean;
}

export interface NoteDeltaPatch {
  doc_generation: number;
  dirty: boolean;
  can_undo: boolean;
  can_redo: boolean;
  upserted_strokes: InkStroke[];
  removed_stroke_ids: EntityId[];
  added_pages: NotePage[];
  selected_stroke_ids: EntityId[] | null;
  selection_bounds: Rect2D | null | undefined;
  full_snapshot: NoteStateSnapshot | null;
}

export interface ChecklistItem {
  id: EntityId;
  text: string;
  checked: boolean;
}

export interface CalendarEvent {
  id: EntityId;
  day: number;
  label: string;
}

export type NoteImportMode =
  | { mode: "path_ref"; path: string }
  | {
      mode: "rendered_image";
      asset_name: string;
      source_note_path: string | null;
      page_index: number;
    };

export type WorkObjectKind =
  | { kind: "post_it"; title: string; body: string; color: string }
  | { kind: "checklist"; title: string; items: ChecklistItem[] }
  | { kind: "table"; title: string; headers: string[]; rows: string[][] }
  | {
      kind: "calendar";
      title: string;
      year: number;
      month: number;
      events: CalendarEvent[];
    }
  | { kind: "link"; url: string; title: string; description: string }
  | { kind: "photo"; asset_name: string; caption: string }
  | { kind: "folder"; title: string; child_ids: EntityId[]; collapsed: boolean }
  | { kind: "note_import"; note_title: string; import: NoteImportMode };

export interface WorkObject {
  id: EntityId;
  rect: Rect2D;
  z_index: number;
  locked: boolean;
  visible: boolean;
  kind: WorkObjectKind;
}

export interface WorkConnector {
  id: EntityId;
  from_object_id: EntityId;
  to_object_id: EntityId;
  label: string;
  color: string;
}

export interface WorkStateSnapshot {
  doc_generation: number;
  file_path: string | null;
  title: string;
  dirty: boolean;
  grid_size: number;
  snap_to_grid: boolean;
  objects: WorkObject[];
  connectors: WorkConnector[];
  strokes: InkStroke[];
  selected_object_ids: EntityId[];
  can_undo: boolean;
  can_redo: boolean;
  pending_browser_notes_count: number;
}

export interface WorkDeltaPatch {
  doc_generation: number;
  dirty: boolean;
  can_undo: boolean;
  can_redo: boolean;
  title: string | null;
  snap_to_grid: boolean | null;
  pending_browser_notes_count: number | null;
  upserted_objects: WorkObject[];
  removed_object_ids: EntityId[];
  upserted_connectors: WorkConnector[];
  removed_connector_ids: EntityId[];
  upserted_strokes: InkStroke[];
  removed_stroke_ids: EntityId[];
  selected_object_ids: EntityId[] | null;
  full_snapshot: WorkStateSnapshot | null;
}

export interface AiStatusSnapshot {
  provider: string;
  endpoint: string;
  model: string;
  has_api_key: boolean;
  api_key_hint: string | null;
  requires_api_key: boolean;
}

export interface AiTestResult {
  ok: boolean;
  message: string;
  models: string[];
}

export interface AiChatMessage {
  role: "user" | "assistant";
  content: string;
}

export interface AiSummarizeOutput {
  title: string;
  source_url: string;
  summary: string;
  provider: string;
  model: string;
}

export interface WorkAgentChatOutput {
  reply: string;
  applied_actions: string[];
  provider: string;
  model: string;
  work_snapshot: WorkStateSnapshot;
}

export type RoomDocKind = "note" | "work";

export type PermissionTier = "view_only" | "co_editor" | "host";

export type JoinApprovalMode = "open" | "require_approval";

export interface PendingJoinRequest {
  peer_id: string;
  display_name: string;
  requested_at_ms: number;
}

export interface PeerInfo {
  peer_id: string;
  display_name: string;
  role: PermissionTier;
  muted: boolean;
}

export interface ChatMessage {
  id: number;
  sender_id: string;
  sender_name: string;
  text: string;
  timestamp_ms: number;
  is_system: boolean;
}

export interface P2pRoomSnapshot {
  active: boolean;
  doc_kind: RoomDocKind | null;
  room_title: string;
  ticket: string;
  my_peer_id: string;
  display_name: string;
  my_role: PermissionTier | null;
  am_muted: boolean;
  local_muted: boolean;
  room_locked: boolean;
  approval_mode: JoinApprovalMode;
  pending_joins: PendingJoinRequest[];
  peers: PeerInfo[];
  chat_messages: ChatMessage[];
  last_notice: string | null;
}
