<script lang="ts">
  import { onDestroy, onMount, untrack } from "svelte";
  import {
    noteAddPage,
    noteClearSelection,
    noteCommitStroke,
    noteCutSelection,
    noteEraseAt,
    noteExportPdf,
    noteGetState,
    noteImportPdf,
    noteLassoSelect,
    noteNewBlank,
    noteOpenFile,
    noteRedo,
    noteRenderPdfPage,
    noteSaveFile,
    noteSetTool,
    noteTranslateSelection,
    noteUndo,
    onNoteDelta,
    onNoteStatus,
    onP2pStateChanged,
    p2pGetStatus,
  } from "../lib/api";
  import ColorWheelPopover from "../components/ColorWheelPopover.svelte";
  import NoteFriendDrawer from "../components/NoteFriendDrawer.svelte";
  import { shell } from "../lib/stores/shell.svelte";
  import WorkBoard from "./WorkBoard.svelte";
  import type {
    EntityId,
    InkStroke,
    NoteDeltaPatch,
    NotePage,
    NoteStateSnapshot,
    P2pRoomSnapshot,
    PenKind,
    Point2D,
    Rect2D,
    StrokePoint,
  } from "../lib/types";

  const PAGE_GAP = 24;
  const DRAG_THRESHOLD_PX = 5;
  const ERASER_SCREEN_RADIUS = 14;
  const MAX_CLIENT_BITMAPS = 6;
  const ABSOLUTE_MIN_ZOOM = 0.45;
  const MAX_ZOOM = 4.0;
  const LASSO_BOX_PAD = 4;

  const COLOR_SLOTS_KEY = "meitnerium_note_color_slots_v1";
  const DEFAULT_COLOR_SLOTS = [
    "#111111",
    "#1d4ed8",
    "#dc2626",
    "#15803d",
    "#facc15",
    "#7c3aed",
    "#ea580c",
    "#ffffff",
  ];

  function loadColorSlots(): string[] {
    try {
      const raw = localStorage.getItem(COLOR_SLOTS_KEY);
      if (raw) {
        const parsed = JSON.parse(raw);
        if (
          Array.isArray(parsed) &&
          parsed.length === DEFAULT_COLOR_SLOTS.length &&
          parsed.every((c) => typeof c === "string" && /^#[0-9a-fA-F]{6}$/.test(c))
        ) {
          return parsed;
        }
      }
    } catch {
      // ignore storage errors
    }
    return [...DEFAULT_COLOR_SLOTS];
  }

  function saveColorSlots(slots: string[]) {
    try {
      localStorage.setItem(COLOR_SLOTS_KEY, JSON.stringify(slots));
    } catch {
      // ignore storage errors
    }
  }

  const WIDTH_PRESETS = [1.5, 2.5, 5, 14];

  type SubMode = "note" | "work";
  type PaperKind = "ruled" | "grid" | "dotted" | "blank";

  interface PageLayout {
    page: NotePage;
    worldX: number;
    worldY: number;
    width: number;
    height: number;
  }

  interface CachedBitmap {
    key: string;
    docGen: number;
    pdfPageIndex: number;
    widthBucket: number;
    bitmap: ImageBitmap;
  }

  let subMode = $state<SubMode>("note");
  let note = $state.raw<NoteStateSnapshot | null>(null);
  let paperKind = $state<PaperKind>("ruled");
  let eraserActive = $state(false);
  let penPresets: Record<PenKind, { color: string; width: number }> = {
    ballpoint: { color: "#111111", width: 2.5 },
    fountain: { color: "#111111", width: 2.5 },
    highlighter: { color: "#facc15", width: 14 },
  };
  let busyMessage = $state<string | null>(null);
  let statusNotice = $state<string | null>(null);
  let localError = $state<string | null>(null);
  let unlistenStatus: (() => void) | null = null;
  let unlistenDelta: (() => void) | null = null;
  let unlistenP2p: (() => void) | null = null;
  let showFriends = $state(false);
  let workDirty = $state(false);
  let colorSlots = $state<string[]>(loadColorSlots());
  let activeColorSlot = $state(0);
  let colorWheelOpen = $state(false);
  let scrollThumbPct = $state(100);
  let scrollTopPct = $state(0);
  let scrollTrackEl = $state<HTMLDivElement | undefined>(undefined);
  let scrollDrag: { startY: number; startPanY: number; minPanY: number; maxPanY: number; trackRange: number } | null =
    null;
  let p2pRoom = $state.raw<P2pRoomSnapshot>({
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
  });
  const isNoteReadOnly = $derived(
    p2pRoom.active && p2pRoom.doc_kind === "note" && p2pRoom.my_role === "view_only",
  );
  const hasUnsavedWorkspace = $derived(Boolean(note?.dirty || workDirty));
  let contextMenu = $state<{ x: number; y: number } | null>(null);
  let zoomDisplay = $state(100);
  let currentPageNum = $state(1);

  // Canvas & camera state (non-reactive hot-path vars for 60–120fps Canvas 2D rendering)
  let stageEl = $state<HTMLDivElement | undefined>(undefined);
  let canvasEl = $state<HTMLCanvasElement | undefined>(undefined);
  let canvasW = 800;
  let canvasH = 600;
  let dpr = 1;
  let panX = 0;
  let panY = 24;
  let zoom = 1.0;

  let layouts: PageLayout[] = [];
  let cachedStrokesByPage = new Map<EntityId, InkStroke[]>();
  let dirtyRender = true;
  let rafId: number | null = null;
  let disposed = false;

  // Client-side bounded LRU of GPU-ready PDF ImageBitmaps
  const pdfBitmaps = new Map<string, CachedBitmap>();
  const inflightPdf = new Set<string>();
  let lastBitmapDocGen = 0;

  // Optimistic live stroke / lasso / drag / pan / eraser pointer state
  let liveStroke: {
    pageId: EntityId;
    pen: PenKind;
    color: string;
    width: number;
    opacity: number;
    points: StrokePoint[];
  } | null = null;

  let activeLasso: { pageId: EntityId; points: Point2D[] } | null = null;
  let selectionDrag: {
    pageId: EntityId;
    startPagePt: Point2D;
    dx: number;
    dy: number;
  } | null = null;

  let rightPointer:
    | { mode: "pending"; startX: number; startY: number }
    | { mode: "pan"; lastX: number; lastY: number }
    | null = null;

  let erasingPointer = false;
  let lastEraseTime = 0;
  let eraseInFlight = false;
  let pendingEraseTarget: { pageId: EntityId; pagePt: Point2D } | null = null;
  let hoverPos: Point2D | null = null;
  let cursorMode = $state<"draw" | "eraser" | "lasso-outside" | "lasso-move">("draw");

  function computeMinZoom(): number {
    const widest = layouts.reduce((acc, l) => Math.max(acc, l.width), 595);
    const dynamicMin = (canvasW * 0.45) / Math.max(1, widest);
    return Math.max(ABSOLUTE_MIN_ZOOM, Math.min(0.65, dynamicMin));
  }

  function clampCamera() {
    const minZoom = computeMinZoom();
    if (zoom < minZoom) {
      zoom = minZoom;
    } else if (zoom > MAX_ZOOM) {
      zoom = MAX_ZOOM;
    }
    zoomDisplay = Math.round(zoom * 100);

    if (layouts.length === 0) {
      panX = 0;
      panY = 24;
      return;
    }

    const widest = layouts.reduce((acc, l) => Math.max(acc, l.width), 595);
    const last = layouts[layouts.length - 1];
    const totalWorldH = last.worldY + last.height;

    const padX = Math.min(80, canvasW * 0.15);
    const halfScaledW = (widest * zoom) / 2;
    const maxPanX = Math.abs(halfScaledW - (canvasW / 2 - padX));
    panX = Math.min(maxPanX, Math.max(-maxPanX, panX));

    const padY = Math.min(96, canvasH * 0.15);
    const topLimit = padY;
    const bottomLimit = canvasH - padY - totalWorldH * zoom;
    const minPanY = Math.min(topLimit, bottomLimit);
    const maxPanY = Math.max(topLimit, bottomLimit);
    panY = Math.min(maxPanY, Math.max(minPanY, panY));
    updateScrollbarMetrics(minPanY, maxPanY, totalWorldH * zoom + padY * 2);
  }

  function computePanYBounds(): { minPanY: number; maxPanY: number; totalPx: number } {
    if (layouts.length === 0) {
      return { minPanY: 24, maxPanY: 24, totalPx: canvasH };
    }
    const last = layouts[layouts.length - 1];
    const totalWorldH = last.worldY + last.height;
    const padY = Math.min(96, canvasH * 0.15);
    const topLimit = padY;
    const bottomLimit = canvasH - padY - totalWorldH * zoom;
    return {
      minPanY: Math.min(topLimit, bottomLimit),
      maxPanY: Math.max(topLimit, bottomLimit),
      totalPx: totalWorldH * zoom + padY * 2,
    };
  }

  function updateScrollbarMetrics(minPanY: number, maxPanY: number, totalPx: number) {
    const range = maxPanY - minPanY;
    if (range <= 1 || totalPx <= canvasH) {
      scrollThumbPct = 100;
      scrollTopPct = 0;
      return;
    }
    const thumb = Math.min(100, Math.max(10, (canvasH / totalPx) * 100));
    const progress = (maxPanY - panY) / range;
    scrollThumbPct = thumb;
    scrollTopPct = Math.min(100 - thumb, Math.max(0, progress * (100 - thumb)));
  }

  function handleScrollTrackPointerDown(e: PointerEvent) {
    if (!scrollTrackEl) return;
    e.preventDefault();
    e.stopPropagation();
    const { minPanY, maxPanY } = computePanYBounds();
    const range = maxPanY - minPanY;
    if (range <= 1) return;

    const rect = scrollTrackEl.getBoundingClientRect();
    const thumbPx = (scrollThumbPct / 100) * rect.height;
    const trackRange = Math.max(1, rect.height - thumbPx);
    const thumbTopPx = (scrollTopPct / 100) * rect.height;
    const localY = e.clientY - rect.top;

    if (localY < thumbTopPx || localY > thumbTopPx + thumbPx) {
      const targetProgress = Math.min(1, Math.max(0, (localY - thumbPx / 2) / trackRange));
      panY = maxPanY - targetProgress * range;
      clampCamera();
      scheduleRender();
    }

    scrollTrackEl.setPointerCapture(e.pointerId);
    scrollDrag = {
      startY: e.clientY,
      startPanY: panY,
      minPanY,
      maxPanY,
      trackRange,
    };
  }

  function handleScrollTrackPointerMove(e: PointerEvent) {
    if (!scrollDrag) return;
    const dy = e.clientY - scrollDrag.startY;
    const range = scrollDrag.maxPanY - scrollDrag.minPanY;
    panY = scrollDrag.startPanY - (dy / scrollDrag.trackRange) * range;
    clampCamera();
    scheduleRender();
  }

  function handleScrollTrackPointerUp(e: PointerEvent) {
    if (!scrollDrag) return;
    scrollDrag = null;
    if (scrollTrackEl?.hasPointerCapture(e.pointerId)) {
      scrollTrackEl.releasePointerCapture(e.pointerId);
    }
  }

  function pageOwnsSelection(pageId: EntityId): boolean {
    if (!note || note.selected_stroke_ids.length === 0) return false;
    const selectedSet = new Set(note.selected_stroke_ids);
    return note.strokes.some((s) => s.page_id === pageId && selectedSet.has(s.id));
  }

  function isPointInSelectionBox(sx: number, sy: number): { layout: PageLayout; pagePt: Point2D } | null {
    if (!note || !note.selection_bounds || note.selected_stroke_ids.length === 0) return null;
    const hit = hitTestPage(sx, sy);
    if (!hit || !pageOwnsSelection(hit.layout.page.id)) return null;
    const b = note.selection_bounds;
    const expanded: Rect2D = {
      x: b.x - LASSO_BOX_PAD,
      y: b.y - LASSO_BOX_PAD,
      width: b.width + LASSO_BOX_PAD * 2,
      height: b.height + LASSO_BOX_PAD * 2,
    };
    return rectContains(expanded, hit.pagePt) ? hit : null;
  }

  function updateCursorMode(pos: Point2D | null) {
    if (eraserActive) {
      cursorMode = "eraser";
    } else if (note && note.selected_stroke_ids.length > 0) {
      cursorMode = pos && isPointInSelectionBox(pos.x, pos.y) ? "lasso-move" : "lasso-outside";
    } else {
      cursorMode = "draw";
    }
  }

  function scheduleRender() {
    dirtyRender = true;
    if (rafId === null && !disposed) {
      rafId = requestAnimationFrame(renderFrame);
    }
  }

  function clearAllBitmaps() {
    for (const entry of pdfBitmaps.values()) {
      entry.bitmap.close();
    }
    pdfBitmaps.clear();
    inflightPdf.clear();
  }

  function evictExcessBitmaps() {
    while (pdfBitmaps.size > MAX_CLIENT_BITMAPS) {
      const oldestKey = pdfBitmaps.keys().next().value;
      if (oldestKey === undefined) break;
      const entry = pdfBitmaps.get(oldestKey);
      entry?.bitmap.close();
      pdfBitmaps.delete(oldestKey);
    }
  }

  function findBestBitmap(docGen: number, pdfPageIndex: number, desiredBucket: number): ImageBitmap | null {
    const exactKey = `${docGen}:${pdfPageIndex}:${desiredBucket}`;
    const exact = pdfBitmaps.get(exactKey);
    if (exact) {
      // Touch for LRU
      pdfBitmaps.delete(exactKey);
      pdfBitmaps.set(exactKey, exact);
      return exact.bitmap;
    }
    // Fallback to any existing resolution for the same page while new bucket renders
    for (const entry of pdfBitmaps.values()) {
      if (entry.docGen === docGen && entry.pdfPageIndex === pdfPageIndex) {
        return entry.bitmap;
      }
    }
    return null;
  }

  function quantizeWidth(px: number): number {
    const clamped = Math.min(2600, Math.max(200, Math.ceil(px)));
    return Math.min(2600, Math.max(200, Math.ceil(clamped / 128) * 128));
  }

  function requestPdfPage(docGen: number, pdfPageIndex: number, widthBucket: number) {
    const key = `${docGen}:${pdfPageIndex}:${widthBucket}`;
    if (pdfBitmaps.has(key) || inflightPdf.has(key)) return;
    inflightPdf.add(key);

    void noteRenderPdfPage(docGen, pdfPageIndex, widthBucket)
      .then(async (buf) => {
        if (disposed || !note || note.doc_generation !== docGen || buf.byteLength === 0) return;
        const blob = new Blob([buf], { type: "image/png" });
        const bitmap = await createImageBitmap(blob);
        if (disposed || !note || note.doc_generation !== docGen) {
          bitmap.close();
          return;
        }
        pdfBitmaps.set(key, { key, docGen, pdfPageIndex, widthBucket, bitmap });
        evictExcessBitmaps();
        scheduleRender();
      })
      .catch((err) => {
        if (!disposed) localError = String(err);
      })
      .finally(() => {
        inflightPdf.delete(key);
      });
  }

  function rebuildLayouts(pages: NotePage[]) {
    const next: PageLayout[] = [];
    let y = 0;
    for (const page of pages) {
      next.push({
        page,
        worldX: -page.width / 2,
        worldY: y,
        width: page.width,
        height: page.height,
      });
      y += page.height + PAGE_GAP;
    }
    layouts = next;
  }

  function rebuildStrokePageIndex(strokes: InkStroke[]) {
    const map = new Map<EntityId, InkStroke[]>();
    for (const s of strokes) {
      let arr = map.get(s.page_id);
      if (!arr) {
        arr = [];
        map.set(s.page_id, arr);
      }
      arr.push(s);
    }
    cachedStrokesByPage = map;
  }

  function applyDeltaPatch(patch: NoteDeltaPatch) {
    if (patch.full_snapshot) {
      applySnapshot(patch.full_snapshot);
      return;
    }
    if (!note || note.doc_generation !== patch.doc_generation) {
      void noteGetState().then((snap) => {
        if (!disposed) applySnapshot(snap);
      });
      return;
    }

    let pages = note.pages;
    let pagesChanged = false;
    if (patch.added_pages.length > 0) {
      const existingIds = new Set(pages.map((p) => p.id));
      const fresh = patch.added_pages.filter((p) => !existingIds.has(p.id));
      if (fresh.length > 0) {
        pages = [...pages, ...fresh];
        pagesChanged = true;
      }
    }

    let strokes = note.strokes;
    let strokesChanged = false;
    if (patch.removed_stroke_ids.length > 0 || patch.upserted_strokes.length > 0) {
      const removed = new Set(patch.removed_stroke_ids);
      const upsertedMap = new Map(patch.upserted_strokes.map((s) => [s.id, s]));
      const next: InkStroke[] = [];
      for (const s of strokes) {
        if (removed.has(s.id)) continue;
        const replacement = upsertedMap.get(s.id);
        if (replacement) {
          next.push(replacement);
          upsertedMap.delete(s.id);
        } else {
          next.push(s);
        }
      }
      for (const added of upsertedMap.values()) {
        next.push(added);
      }
      strokes = next;
      strokesChanged = true;
    }

    const nextSelected =
      patch.selected_stroke_ids !== null ? patch.selected_stroke_ids : note.selected_stroke_ids;
    const nextBounds =
      patch.selection_bounds !== undefined ? patch.selection_bounds : note.selection_bounds;

    if (strokesChanged) {
      rebuildStrokePageIndex(strokes);
    }
    note = {
      ...note,
      dirty: patch.dirty,
      can_undo: patch.can_undo,
      can_redo: patch.can_redo,
      pages,
      strokes,
      selected_stroke_ids: nextSelected,
      selection_bounds: nextBounds,
    };
    if (pagesChanged) {
      rebuildLayouts(pages);
      clampCamera();
    }
    updateCursorMode(hoverPos);
    scheduleRender();
  }

  function applySnapshot(snap: NoteStateSnapshot, resetCamera = false) {
    if (snap.doc_generation !== lastBitmapDocGen) {
      clearAllBitmaps();
      lastBitmapDocGen = snap.doc_generation;
      resetCamera = true;
    }
    rebuildStrokePageIndex(snap.strokes);
    note = snap;
    rebuildLayouts(snap.pages);
    if (resetCamera) {
      panX = 0;
      panY = 20;
      zoom = 1.0;
      currentPageNum = 1;
    }
    clampCamera();
    updateCursorMode(hoverPos);
    scheduleRender();
  }

  function screenToWorld(sx: number, sy: number): Point2D {
    return {
      x: (sx - panX - canvasW / 2) / zoom,
      y: (sy - panY) / zoom,
    };
  }

  function hitTestPage(sx: number, sy: number): { layout: PageLayout; pagePt: Point2D } | null {
    const w = screenToWorld(sx, sy);
    for (const layout of layouts) {
      if (
        w.x >= layout.worldX &&
        w.x <= layout.worldX + layout.width &&
        w.y >= layout.worldY &&
        w.y <= layout.worldY + layout.height
      ) {
        return {
          layout,
          pagePt: { x: w.x - layout.worldX, y: w.y - layout.worldY },
        };
      }
    }
    return null;
  }

  function rectContains(r: Rect2D, p: Point2D): boolean {
    return p.x >= r.x && p.x <= r.x + r.width && p.y >= r.y && p.y <= r.y + r.height;
  }

  function updateCurrentPageIndicator() {
    if (layouts.length === 0) return;
    const centerWorldY = (canvasH * 0.4 - panY) / zoom;
    for (let i = 0; i < layouts.length; i++) {
      const l = layouts[i];
      if (centerWorldY <= l.worldY + l.height + PAGE_GAP * 0.5) {
        currentPageNum = i + 1;
        return;
      }
    }
    currentPageNum = layouts.length;
  }

  function drawStrokePath(
    ctx: CanvasRenderingContext2D,
    points: StrokePoint[],
    pen: PenKind,
    color: string,
    width: number,
    opacity: number,
    offsetX = 0,
    offsetY = 0,
  ) {
    if (points.length === 0) return;
    ctx.save();
    ctx.lineCap = pen === "highlighter" ? "butt" : "round";
    ctx.lineJoin = "round";
    ctx.strokeStyle = color;
    ctx.fillStyle = color;
    ctx.globalAlpha = opacity;
    if (pen === "highlighter") {
      ctx.globalCompositeOperation = "multiply";
    }

    if (points.length === 1) {
      const p = points[0];
      ctx.beginPath();
      ctx.arc(p.x + offsetX, p.y + offsetY, Math.max(width * 0.5, 0.75), 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
      return;
    }

    if (pen === "fountain") {
      for (let i = 1; i < points.length; i++) {
        const prev = points[i - 1];
        const cur = points[i];
        const press = cur.pressure > 0 ? cur.pressure : 0.6;
        ctx.lineWidth = Math.max(0.6, width * (0.45 + press * 1.1));
        ctx.beginPath();
        ctx.moveTo(prev.x + offsetX, prev.y + offsetY);
        ctx.lineTo(cur.x + offsetX, cur.y + offsetY);
        ctx.stroke();
      }
      ctx.restore();
      return;
    }

    ctx.lineWidth = width;
    ctx.beginPath();
    ctx.moveTo(points[0].x + offsetX, points[0].y + offsetY);
    for (let i = 1; i < points.length - 1; i++) {
      const curr = points[i];
      const next = points[i + 1];
      const mx = (curr.x + next.x) * 0.5 + offsetX;
      const my = (curr.y + next.y) * 0.5 + offsetY;
      ctx.quadraticCurveTo(curr.x + offsetX, curr.y + offsetY, mx, my);
    }
    const last = points[points.length - 1];
    ctx.lineTo(last.x + offsetX, last.y + offsetY);
    ctx.stroke();
    ctx.restore();
  }

  function drawPaperPattern(ctx: CanvasRenderingContext2D, page: NotePage) {
    ctx.fillStyle = "#fafafa";
    ctx.fillRect(0, 0, page.width, page.height);

    const bg = page.background;
    if (bg.type === "ruled") {
      const step = Math.max(8, bg.spacing);
      ctx.strokeStyle = "#d8dce6";
      ctx.lineWidth = 1 / zoom;
      ctx.beginPath();
      for (let y = step; y < page.height; y += step) {
        ctx.moveTo(0, y);
        ctx.lineTo(page.width, y);
      }
      ctx.stroke();
    } else if (bg.type === "grid") {
      const step = Math.max(8, bg.spacing);
      ctx.strokeStyle = "#dfe3eb";
      ctx.lineWidth = 1 / zoom;
      ctx.beginPath();
      for (let x = step; x < page.width; x += step) {
        ctx.moveTo(x, 0);
        ctx.lineTo(x, page.height);
      }
      for (let y = step; y < page.height; y += step) {
        ctx.moveTo(0, y);
        ctx.lineTo(page.width, y);
      }
      ctx.stroke();
    } else if (bg.type === "dotted") {
      const step = Math.max(8, bg.spacing);
      ctx.fillStyle = "#b8bec9";
      const r = Math.max(0.8, 1.1 / zoom);
      for (let y = step; y < page.height; y += step) {
        for (let x = step; x < page.width; x += step) {
          ctx.fillRect(x - r, y - r, r * 2, r * 2);
        }
      }
    }
  }

  function renderFrame() {
    rafId = null;
    if (disposed || !canvasEl || !dirtyRender) return;
    dirtyRender = false;

    const ctx = canvasEl.getContext("2d");
    if (!ctx) return;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = "#0a0a0a";
    ctx.fillRect(0, 0, canvasW, canvasH);

    if (!note) return;

    const visTop = screenToWorld(0, -160).y;
    const visBottom = screenToWorld(0, canvasH + 160).y;
    const selectedSet = new Set(note.selected_stroke_ids);
    const strokesByPage = cachedStrokesByPage;

    ctx.save();
    ctx.translate(panX + canvasW / 2, panY);
    ctx.scale(zoom, zoom);

    for (let i = 0; i < layouts.length; i++) {
      const layout = layouts[i];
      const isVisible = layout.worldY + layout.height >= visTop && layout.worldY <= visBottom;

      // Lazy prefetch ±1 page buffer for embedded PDF pages
      if (layout.page.background.type === "pdf_page") {
        const inBuffer =
          layout.worldY + layout.height >= visTop - layout.height &&
          layout.worldY <= visBottom + layout.height;
        if (inBuffer) {
          const bucket = quantizeWidth(layout.width * zoom * dpr);
          requestPdfPage(note.doc_generation, layout.page.background.pdf_page_index, bucket);
        }
      }

      if (!isVisible) continue;

      ctx.save();
      ctx.translate(layout.worldX, layout.worldY);

      // Page drop border & paper background
      if (layout.page.background.type === "pdf_page") {
        ctx.fillStyle = "#ffffff";
        ctx.fillRect(0, 0, layout.width, layout.height);
        const bucket = quantizeWidth(layout.width * zoom * dpr);
        const bmp = findBestBitmap(
          note.doc_generation,
          layout.page.background.pdf_page_index,
          bucket,
        );
        if (bmp) {
          ctx.drawImage(bmp, 0, 0, layout.width, layout.height);
        } else {
          ctx.fillStyle = "#888888";
          ctx.font = `${13 / zoom}px monospace`;
          ctx.fillText("Rendering PDF page...", 16, 28);
        }
      } else {
        drawPaperPattern(ctx, layout.page);
      }

      ctx.strokeStyle = "#333333";
      ctx.lineWidth = 1 / zoom;
      ctx.strokeRect(0, 0, layout.width, layout.height);

      // Clip strokes cleanly to page bounds
      ctx.beginPath();
      ctx.rect(0, 0, layout.width, layout.height);
      ctx.clip();

      const pageStrokes = strokesByPage.get(layout.page.id) ?? [];
      for (const s of pageStrokes) {
        const isSel = selectedSet.has(s.id);
        const ox = isSel && selectionDrag ? selectionDrag.dx : 0;
        const oy = isSel && selectionDrag ? selectionDrag.dy : 0;
        drawStrokePath(ctx, s.points, s.pen, s.color, s.width, s.opacity, ox, oy);
      }

      if (liveStroke && liveStroke.pageId === layout.page.id) {
        drawStrokePath(
          ctx,
          liveStroke.points,
          liveStroke.pen,
          liveStroke.color,
          liveStroke.width,
          liveStroke.opacity,
        );
      }

      // Draw active lasso selection bounding box on the page that owns selected strokes
      if (note.selection_bounds && pageStrokes.some((s) => selectedSet.has(s.id))) {
        const b = note.selection_bounds;
        const ox = selectionDrag ? selectionDrag.dx : 0;
        const oy = selectionDrag ? selectionDrag.dy : 0;
        ctx.save();
        ctx.strokeStyle = "#2563eb";
        ctx.lineWidth = 1.5 / zoom;
        ctx.setLineDash([5 / zoom, 4 / zoom]);
        ctx.strokeRect(b.x + ox - 4, b.y + oy - 4, b.width + 8, b.height + 8);
        ctx.restore();
      }

      // Draw live Circle-to-move/cut lasso polygon
      if (activeLasso && activeLasso.pageId === layout.page.id && activeLasso.points.length > 1) {
        ctx.save();
        ctx.strokeStyle = "#2563eb";
        ctx.fillStyle = "rgba(37, 99, 235, 0.08)";
        ctx.lineWidth = 1.5 / zoom;
        ctx.setLineDash([4 / zoom, 3 / zoom]);
        ctx.beginPath();
        ctx.moveTo(activeLasso.points[0].x, activeLasso.points[0].y);
        for (let k = 1; k < activeLasso.points.length; k++) {
          ctx.lineTo(activeLasso.points[k].x, activeLasso.points[k].y);
        }
        ctx.closePath();
        ctx.fill();
        ctx.stroke();
        ctx.restore();
      }

      ctx.restore();
    }

    ctx.restore();

    // Screen-space Eraser cursor ring (spec: immediate visual feedback so user doesn't erase by accident)
    if (eraserActive && hoverPos) {
      ctx.save();
      ctx.strokeStyle = "#ffffff";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(hoverPos.x, hoverPos.y, ERASER_SCREEN_RADIUS, 0, Math.PI * 2);
      ctx.stroke();
      ctx.strokeStyle = "#000000";
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.arc(hoverPos.x, hoverPos.y, ERASER_SCREEN_RADIUS - 1.5, 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();
    }

    updateCurrentPageIndicator();
  }

  function getLocalCanvasPos(e: PointerEvent | WheelEvent): Point2D {
    if (!canvasEl) return { x: 0, y: 0 };
    const rect = canvasEl.getBoundingClientRect();
    return { x: e.clientX - rect.left, y: e.clientY - rect.top };
  }

  function triggerEraseAt(pageId: EntityId, pagePt: Point2D) {
    const now = performance.now();
    if (eraseInFlight || now - lastEraseTime < 24) {
      pendingEraseTarget = { pageId, pagePt };
      return;
    }
    eraseInFlight = true;
    lastEraseTime = now;
    pendingEraseTarget = null;
    const radius = ERASER_SCREEN_RADIUS / zoom;
    void noteEraseAt(pageId, pagePt.x, pagePt.y, radius)
      .then((patch) => {
        if (!disposed && patch) applyDeltaPatch(patch);
      })
      .catch((err) => {
        if (!disposed) localError = String(err);
      })
      .finally(() => {
        eraseInFlight = false;
        if (!disposed && pendingEraseTarget && erasingPointer) {
          const next = pendingEraseTarget;
          pendingEraseTarget = null;
          triggerEraseAt(next.pageId, next.pagePt);
        }
      });
  }

  function handlePointerDown(e: PointerEvent) {
    if (!canvasEl || !note) return;
    contextMenu = null;
    const pos = getLocalCanvasPos(e);
    hoverPos = pos;

    // Middle-Click -> Toggle Stroke Eraser mode
    if (e.button === 1) {
      e.preventDefault();
      eraserActive = !eraserActive;
      updateCursorMode(pos);
      scheduleRender();
      return;
    }

    // Right-Click -> Shift+Right = Lasso, Plain Right = 5px Pending (Pan vs Context Menu)
    if (e.button === 2) {
      e.preventDefault();
      canvasEl.setPointerCapture(e.pointerId);
      if (e.shiftKey) {
        const hit = hitTestPage(pos.x, pos.y);
        if (hit) {
          activeLasso = { pageId: hit.layout.page.id, points: [hit.pagePt] };
          scheduleRender();
        }
      } else {
        rightPointer = { mode: "pending", startX: pos.x, startY: pos.y };
      }
      return;
    }

    if (e.button !== 0) return;

    if (isNoteReadOnly) {
      statusNotice = "Read-Only room: cannot draw or edit";
      return;
    }

    // When Lasso has selected strokes (and not in Eraser mode):
    // - Left-Click inside the selection box -> drag to move selected strokes
    // - Left-Click anywhere outside -> exit Lasso selection ONLY (next Left-Click writes normally)
    if (!eraserActive && note.selected_stroke_ids.length > 0) {
      const boxHit = isPointInSelectionBox(pos.x, pos.y);
      if (boxHit) {
        canvasEl.setPointerCapture(e.pointerId);
        selectionDrag = {
          pageId: boxHit.layout.page.id,
          startPagePt: boxHit.pagePt,
          dx: 0,
          dy: 0,
        };
        scheduleRender();
        return;
      }

      note = { ...note, selected_stroke_ids: [], selection_bounds: null };
      updateCursorMode(pos);
      scheduleRender();
      void noteClearSelection()
        .then((patch) => {
          if (!disposed) applyDeltaPatch(patch);
        })
        .catch((err) => {
          if (!disposed) localError = String(err);
        });
      return;
    }

    const hit = hitTestPage(pos.x, pos.y);
    if (!hit) return;

    canvasEl.setPointerCapture(e.pointerId);

    if (eraserActive) {
      erasingPointer = true;
      lastEraseTime = 0;
      triggerEraseAt(hit.layout.page.id, hit.pagePt);
      return;
    }

    // Start optimistic ink stroke
    const pen = note.active_pen;
    liveStroke = {
      pageId: hit.layout.page.id,
      pen,
      color: note.active_color,
      width: note.active_width,
      opacity: pen === "highlighter" ? 0.35 : 1.0,
      points: [
        {
          x: hit.pagePt.x,
          y: hit.pagePt.y,
          pressure: e.pressure || 0.6,
          tilt_x: e.tiltX || 0,
          tilt_y: e.tiltY || 0,
          timestamp_ms: Math.round(e.timeStamp),
        },
      ],
    };
    scheduleRender();
  }

  function handlePointerMove(e: PointerEvent) {
    const pos = getLocalCanvasPos(e);
    hoverPos = pos;

    if (rightPointer) {
      if (rightPointer.mode === "pending") {
        const dist = Math.hypot(pos.x - rightPointer.startX, pos.y - rightPointer.startY);
        if (dist > DRAG_THRESHOLD_PX) {
          panX += pos.x - rightPointer.startX;
          panY += pos.y - rightPointer.startY;
          clampCamera();
          rightPointer = { mode: "pan", lastX: pos.x, lastY: pos.y };
          scheduleRender();
        }
      } else {
        panX += pos.x - rightPointer.lastX;
        panY += pos.y - rightPointer.lastY;
        clampCamera();
        rightPointer = { mode: "pan", lastX: pos.x, lastY: pos.y };
        scheduleRender();
      }
      return;
    }

    if (activeLasso) {
      const layout = layouts.find((l) => l.page.id === activeLasso!.pageId);
      if (layout) {
        const w = screenToWorld(pos.x, pos.y);
        activeLasso.points.push({ x: w.x - layout.worldX, y: w.y - layout.worldY });
        scheduleRender();
      }
      return;
    }

    if (erasingPointer) {
      const hit = hitTestPage(pos.x, pos.y);
      if (hit) {
        triggerEraseAt(hit.layout.page.id, hit.pagePt);
      }
      scheduleRender();
      return;
    }

    if (selectionDrag) {
      const layout = layouts.find((l) => l.page.id === selectionDrag!.pageId);
      if (layout) {
        const w = screenToWorld(pos.x, pos.y);
        const pagePt = { x: w.x - layout.worldX, y: w.y - layout.worldY };
        selectionDrag = {
          ...selectionDrag,
          dx: pagePt.x - selectionDrag.startPagePt.x,
          dy: pagePt.y - selectionDrag.startPagePt.y,
        };
        scheduleRender();
      }
      return;
    }

    if (liveStroke) {
      const layout = layouts.find((l) => l.page.id === liveStroke!.pageId);
      if (layout) {
        const events = typeof e.getCoalescedEvents === "function" ? e.getCoalescedEvents() : [e];
        const batch = events.length > 0 ? events : [e];
        for (const ev of batch) {
          const lp = getLocalCanvasPos(ev);
          const w = screenToWorld(lp.x, lp.y);
          liveStroke.points.push({
            x: w.x - layout.worldX,
            y: w.y - layout.worldY,
            pressure: ev.pressure || 0.6,
            tilt_x: ev.tiltX || 0,
            tilt_y: ev.tiltY || 0,
            timestamp_ms: Math.round(ev.timeStamp),
          });
        }
        scheduleRender();
      }
      return;
    }

    updateCursorMode(pos);
    if (eraserActive) {
      scheduleRender();
    }
  }

  function handlePointerUp(e: PointerEvent) {
    if (canvasEl?.hasPointerCapture(e.pointerId)) {
      canvasEl.releasePointerCapture(e.pointerId);
    }

    if (rightPointer) {
      const prev = rightPointer;
      rightPointer = null;
      if (prev.mode === "pending") {
        contextMenu = { x: e.clientX, y: e.clientY };
      }
      return;
    }

    if (activeLasso) {
      const { pageId, points } = activeLasso;
      activeLasso = null;
      scheduleRender();
      if (points.length >= 3) {
        void noteLassoSelect(pageId, points)
          .then((patch) => {
            if (!disposed) applyDeltaPatch(patch);
          })
          .catch((err) => {
            if (!disposed) localError = String(err);
          });
      }
      return;
    }

    if (erasingPointer) {
      erasingPointer = false;
      return;
    }

    if (selectionDrag) {
      const { dx, dy } = selectionDrag;
      selectionDrag = null;
      if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) {
        void noteTranslateSelection(dx, dy)
          .then((patch) => {
            if (!disposed) applyDeltaPatch(patch);
          })
          .catch((err) => {
            if (!disposed) localError = String(err);
          });
      } else {
        scheduleRender();
      }
      return;
    }

    if (liveStroke) {
      const finished = liveStroke;
      liveStroke = null;
      void noteCommitStroke(finished.pageId, finished.points)
        .then((patch) => {
          if (!disposed) applyDeltaPatch(patch);
        })
        .catch((err) => {
          if (!disposed) localError = String(err);
        });
      scheduleRender();
    }
  }

  function handleWheel(e: WheelEvent) {
    e.preventDefault();
    contextMenu = null;
    if (e.ctrlKey) {
      // Zoom-to-Cursor with clamped minimum zoom & viewport borders
      const pos = getLocalCanvasPos(e);
      const before = screenToWorld(pos.x, pos.y);
      const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
      const minZoom = computeMinZoom();
      const nextZoom = Math.min(MAX_ZOOM, Math.max(minZoom, zoom * factor));
      zoom = nextZoom;
      panX = pos.x - canvasW / 2 - before.x * nextZoom;
      panY = pos.y - before.y * nextZoom;
      clampCamera();
      scheduleRender();
    } else if (e.shiftKey) {
      panX -= e.deltaY;
      clampCamera();
      scheduleRender();
    } else {
      panY -= e.deltaY;
      clampCamera();
      scheduleRender();
    }
  }

  async function runAction(label: string | null, task: () => Promise<void>) {
    localError = null;
    busyMessage = label;
    try {
      await task();
    } catch (err) {
      if (!disposed) localError = String(err);
    } finally {
      if (!disposed) busyMessage = null;
    }
  }

  function confirmDiscardDirty(): boolean {
    if (!note?.dirty) return true;
    return window.confirm("You have unsaved changes in this .note file. Continue without saving?");
  }

  async function handleNewNote() {
    if (!confirmDiscardDirty()) return;
    await runAction("Creating note...", async () => {
      const snap = await noteNewBlank("Untitled Note", paperKind);
      if (!disposed) applySnapshot(snap, true);
    });
  }

  async function handleAddPage() {
    contextMenu = null;
    await runAction(null, async () => {
      const patch = await noteAddPage(paperKind);
      if (!disposed) applyDeltaPatch(patch);
    });
  }

  async function handleOpenFile(path: string | null = null, skipDirtyCheck = false) {
    contextMenu = null;
    if (!skipDirtyCheck && !confirmDiscardDirty()) return;
    await runAction("Opening file...", async () => {
      const snap = await noteOpenFile(path);
      if (!disposed && snap) applySnapshot(snap, true);
    });
  }

  async function handleImportPdf(path: string | null = null) {
    contextMenu = null;
    if (!confirmDiscardDirty()) return;
    await runAction("Importing PDF...", async () => {
      const snap = await noteImportPdf(path);
      if (!disposed && snap) applySnapshot(snap, true);
    });
  }

  async function handleSave(saveAs = false) {
    contextMenu = null;
    await runAction("Saving .note...", async () => {
      const snap = await noteSaveFile(saveAs);
      if (!disposed && snap) applySnapshot(snap);
    });
  }

  async function handleExportPdf() {
    contextMenu = null;
    statusNotice = null;
    await runAction("Exporting PDF...", async () => {
      const savedPath = await noteExportPdf();
      if (!disposed && savedPath) {
        const name = savedPath.split(/[/\\]/).pop() ?? savedPath;
        statusNotice = `Exported ${name}`;
      }
    });
  }

  async function selectTool(pen: PenKind, color: string, width: number) {
    eraserActive = false;
    penPresets[pen] = { color, width };
    updateCursorMode(hoverPos);
    await runAction(null, async () => {
      const snap = await noteSetTool(pen, color, width);
      if (!disposed) applySnapshot(snap);
    });
  }

  function selectPen(pen: PenKind) {
    const preset = penPresets[pen];
    void selectTool(pen, preset.color, preset.width);
  }

  async function handleUndo() {
    contextMenu = null;
    await runAction(null, async () => {
      const snap = await noteUndo();
      if (!disposed) applySnapshot(snap);
    });
  }

  async function handleRedo() {
    contextMenu = null;
    await runAction(null, async () => {
      const snap = await noteRedo();
      if (!disposed) applySnapshot(snap);
    });
  }

  async function selectColorSlot(index: number) {
    if (!note) return;
    activeColorSlot = index;
    const hex = colorSlots[index] ?? "#111111";
    await selectTool(note.active_pen, hex, note.active_width);
  }

  function openColorWheelForSlot(index: number) {
    activeColorSlot = index;
    colorWheelOpen = true;
    if (note) {
      void selectTool(note.active_pen, colorSlots[index] ?? "#111111", note.active_width);
    }
  }

  function handleColorWheelChange(nextHex: string) {
    const next = [...colorSlots];
    next[activeColorSlot] = nextHex;
    colorSlots = next;
    saveColorSlots(next);
    if (note) {
      void selectTool(note.active_pen, nextHex, note.active_width);
    }
  }

  function handleResetColorSlots() {
    colorSlots = [...DEFAULT_COLOR_SLOTS];
    saveColorSlots(colorSlots);
    if (note) {
      void selectTool(note.active_pen, colorSlots[activeColorSlot] ?? "#111111", note.active_width);
    }
  }

  async function handleCutSelection() {
    contextMenu = null;
    if (isNoteReadOnly) {
      localError = "Read-Only room: cannot cut strokes.";
      return;
    }
    if (note && note.selected_stroke_ids.length > 0) {
      const cutSet = new Set(note.selected_stroke_ids);
      const remaining = note.strokes.filter((s) => !cutSet.has(s.id));
      rebuildStrokePageIndex(remaining);
      note = { ...note, strokes: remaining, selected_stroke_ids: [], selection_bounds: null };
      scheduleRender();
    }
    try {
      const patch = await noteCutSelection();
      if (!disposed) applyDeltaPatch(patch);
    } catch (err) {
      if (!disposed) {
        localError = String(err);
        try {
          const fresh = await noteGetState();
          if (!disposed) applySnapshot(fresh);
        } catch {
          // ignore refresh error
        }
      }
    }
  }

  async function handleClearSelection() {
    contextMenu = null;
    await runAction(null, async () => {
      const patch = await noteClearSelection();
      if (!disposed) applyDeltaPatch(patch);
    });
  }

  function resetZoom() {
    zoom = 1.0;
    panX = 0;
    clampCamera();
    scheduleRender();
  }

  function handleKeydown(e: KeyboardEvent) {
    if (subMode !== "note") return;
    const activeTag = (document.activeElement as HTMLElement | null)?.tagName ?? "";
    const inTextField = activeTag === "INPUT" || activeTag === "TEXTAREA" || activeTag === "SELECT";
    if (e.code === "Escape") {
      contextMenu = null;
      if (inTextField) return;
      if (eraserActive) {
        eraserActive = false;
        updateCursorMode(hoverPos);
        scheduleRender();
      } else if (note && note.selected_stroke_ids.length > 0) {
        void handleClearSelection();
      }
      return;
    }
    if (inTextField) return;
    if ((e.code === "Delete" || e.code === "Backspace") && note && note.selected_stroke_ids.length > 0) {
      if (e.repeat) return;
      e.preventDefault();
      void handleCutSelection();
      return;
    }
    if (!e.ctrlKey || e.altKey || e.metaKey) return;
    if (e.code === "KeyZ" && !e.shiftKey) {
      e.preventDefault();
      void handleUndo();
    } else if (e.code === "KeyY" || (e.code === "KeyZ" && e.shiftKey)) {
      e.preventDefault();
      void handleRedo();
    } else if (e.code === "KeyS") {
      e.preventDefault();
      void handleSave(e.shiftKey);
    }
  }

  function syncCanvasSize() {
    if (!stageEl || !canvasEl) return;
    const rect = stageEl.getBoundingClientRect();
    canvasW = Math.max(1, Math.floor(rect.width));
    canvasH = Math.max(1, Math.floor(rect.height));
    dpr = window.devicePixelRatio || 1;
    canvasEl.width = Math.floor(canvasW * dpr);
    canvasEl.height = Math.floor(canvasH * dpr);
    clampCamera();
    scheduleRender();
  }

  $effect(() => {
    const el = stageEl;
    const cv = canvasEl;
    if (!el || !cv || disposed) return;
    const ro = new ResizeObserver(() => {
      if (!disposed) syncCanvasSize();
    });
    ro.observe(el);
    untrack(() => syncCanvasSize());
    return () => {
      ro.disconnect();
    };
  });

  onMount(async () => {
    disposed = false;
    window.addEventListener("keydown", handleKeydown);

    const offStatus = await onNoteStatus((msg) => {
      if (!disposed) busyMessage = msg || null;
    });
    if (disposed) {
      offStatus();
      return;
    }
    unlistenStatus = offStatus;

    const offDelta = await onNoteDelta((patch) => {
      if (!disposed) applyDeltaPatch(patch);
    });
    if (disposed) {
      offDelta();
      return;
    }
    unlistenDelta = offDelta;

    const offP2p = await onP2pStateChanged((snap) => {
      if (disposed) return;
      const wasActive = p2pRoom.active;
      p2pRoom = snap;
      if (!wasActive && snap.active && snap.doc_kind && snap.doc_kind !== subMode) {
        subMode = snap.doc_kind;
      }
    });
    if (disposed) {
      offP2p();
      return;
    }
    unlistenP2p = offP2p;

    try {
      const initialRoom = await p2pGetStatus();
      if (!disposed) {
        p2pRoom = initialRoom;
      }
    } catch {
      // ignore initial p2p query errors
    }

    const pendingTab = shell.pendingNoteWorkTab;
    shell.pendingNoteWorkTab = null;
    if (pendingTab) {
      subMode = pendingTab;
    }

    const pendingPath = shell.pendingNoteOpenPath;
    shell.pendingNoteOpenPath = null;

    if (pendingPath) {
      subMode = "note";
      await handleOpenFile(pendingPath, true);
    } else {
      await runAction(null, async () => {
        const snap = await noteGetState();
        if (!disposed) {
          penPresets[snap.active_pen] = { color: snap.active_color, width: snap.active_width };
          applySnapshot(snap, true);
        }
      });
    }
  });

  onDestroy(() => {
    disposed = true;
    unlistenStatus?.();
    unlistenStatus = null;
    unlistenDelta?.();
    unlistenDelta = null;
    unlistenP2p?.();
    unlistenP2p = null;
    window.removeEventListener("keydown", handleKeydown);
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    clearAllBitmaps();
  });
</script>

{#snippet modeSwitch()}
  <div class="group">
    <button
      class={["tab-pill", subMode === "note" && "primary"]}
      onclick={() => (subMode = "note")}
    >
      .note
    </button>
    <button
      class={["tab-pill", subMode === "work" && "primary"]}
      onclick={() => (subMode = "work")}
    >
      .work
    </button>
  </div>
{/snippet}

<div class="nw-root">
  {#if subMode === "note"}
    <div class="nw-toolbar">
      {@render modeSwitch()}

      {#if note}
        <div class="sep"></div>

        <div class="group">
          <select bind:value={paperKind} aria-label="Paper style" class="compact-select">
            <option value="ruled">Ruled</option>
            <option value="grid">Grid</option>
            <option value="dotted">Dotted</option>
            <option value="blank">Blank</option>
          </select>
          <button onclick={handleNewNote} title="Create blank note">New</button>
          <button onclick={() => handleOpenFile(null)} title="Open .note or .pdf">Open</button>
          <button onclick={() => handleImportPdf(null)} title="Import PDF (embedded portable)">
            Import PDF
          </button>
          <button class={[note.dirty && "primary"]} onclick={() => handleSave(false)} title="Save (Ctrl+S)">
            Save{note.dirty ? "*" : ""}
          </button>
          <button onclick={() => handleSave(true)} title="Save As (Ctrl+Shift+S)">As</button>
          <button onclick={handleExportPdf} title="Export pages & ink as PDF">Export PDF</button>
          <button onclick={handleAddPage} title="Append page">+Page</button>
        </div>

        <div class="sep"></div>

        <div class="group">
          <button
            class={[!eraserActive && note.active_pen === "ballpoint" && "primary"]}
            onclick={() => selectPen("ballpoint")}
          >
            Pen
          </button>
          <button
            class={[!eraserActive && note.active_pen === "fountain" && "primary"]}
            onclick={() => selectPen("fountain")}
          >
            Fountain
          </button>
          <button
            class={[!eraserActive && note.active_pen === "highlighter" && "primary"]}
            onclick={() => selectPen("highlighter")}
          >
            Highlight
          </button>
          <button
            class={[eraserActive && "primary"]}
            title="Stroke Eraser (Middle-Click to toggle, Esc to exit)"
            onclick={() => {
              eraserActive = !eraserActive;
              updateCursorMode(hoverPos);
              scheduleRender();
            }}
          >
            Eraser
          </button>
        </div>

        <div class="sep"></div>

        <div class="group colors">
          {#each colorSlots as hex, idx (idx)}
            <button
              class={[
                "swatch",
                activeColorSlot === idx && !eraserActive && "selected",
              ]}
              style={`background: ${hex}`}
              title={`Slot #${idx + 1} (${hex}) — Double-click to edit with Color Wheel`}
              aria-label={`Color slot ${idx + 1}: ${hex}`}
              onclick={() => selectColorSlot(idx)}
              ondblclick={() => openColorWheelForSlot(idx)}
            ></button>
          {/each}
          <button
            class={["wheel-btn", colorWheelOpen && "primary"]}
            title="Color Wheel — customize active color slot"
            aria-label="Open Color Wheel"
            onclick={() => (colorWheelOpen = !colorWheelOpen)}
          >
            Wheel
          </button>
        </div>

        <div class="group">
          {#each WIDTH_PRESETS as w (w)}
            <button
              class={["width-btn", Math.abs(note.active_width - w) < 0.2 && "primary"]}
              onclick={() => selectTool(note!.active_pen, note!.active_color, w)}
            >
              {w}
            </button>
          {/each}
        </div>

        <div class="sep"></div>

        <div class="group">
          <button disabled={!note.can_undo} onclick={handleUndo} title="Undo (Ctrl+Z)">Undo</button>
          <button disabled={!note.can_redo} onclick={handleRedo} title="Redo (Ctrl+Y)">Redo</button>
          {#if note.selected_stroke_ids.length > 0}
            <button class="primary" onclick={handleCutSelection} title="Cut selected strokes (Del)">
              Cut ({note.selected_stroke_ids.length})
            </button>
          {/if}
          <button onclick={resetZoom} title="Reset zoom (Ctrl+Wheel to zoom)">{zoomDisplay}%</button>
          <button
            class={[(showFriends || (p2pRoom.active && p2pRoom.doc_kind === "note")) && "primary"]}
            onclick={() => (showFriends = !showFriends)}
            title="Note Friend P2P Collaboration & Room Chat"
          >
            {p2pRoom.active ? `Friends (${p2pRoom.peers.length})` : "Friends"}
          </button>
        </div>
      {/if}
    </div>

    {#if localError}
      <div class="banner err">
        <span>{localError}</span>
        <button class="ghost" onclick={() => (localError = null)}>x</button>
      </div>
    {/if}

    <div class="status-strip">
      <span class="doc-title">
        {note?.title ?? "Untitled Note"}
        {#if note?.has_embedded_pdf}
          <span class="tag">PDF embedded</span>
        {/if}
        {#if p2pRoom.active && p2pRoom.doc_kind === "note"}
          <span class="tag">P2P · {p2pRoom.peers.length} · {p2pRoom.my_role}</span>
        {/if}
      </span>
      <span class="hints">
        Page {currentPageNum}/{note?.pages.length ?? 1} · Mid-Click: Eraser · Right-Drag: Pan · Shift+Right-Drag: Lasso · Ctrl+Wheel: Zoom
      </span>
      {#if busyMessage}
        <span class="tag">{busyMessage}</span>
      {:else if statusNotice}
        <span class="tag">{statusNotice}</span>
      {/if}
    </div>

    <div class="nw-body">
      <div class="canvas-stage" bind:this={stageEl}>
        <canvas
          bind:this={canvasEl}
          class={[
            "note-canvas",
            cursorMode === "eraser" && "eraser-cursor",
            cursorMode === "lasso-move" && "move-cursor",
            cursorMode === "lasso-outside" && "default-cursor",
          ]}
          onpointerdown={handlePointerDown}
          onpointermove={handlePointerMove}
          onpointerup={handlePointerUp}
          onpointerleave={() => {
            hoverPos = null;
            if (eraserActive) scheduleRender();
          }}
          onwheel={handleWheel}
          oncontextmenu={(e) => e.preventDefault()}
        ></canvas>

        {#if scrollThumbPct < 99.5}
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            class="note-scrollbar-track"
            bind:this={scrollTrackEl}
            title={`Page ${currentPageNum}/${note?.pages.length ?? 1} — Drag or click to scroll`}
            onpointerdown={handleScrollTrackPointerDown}
            onpointermove={handleScrollTrackPointerMove}
            onpointerup={handleScrollTrackPointerUp}
          >
            <div
              class="note-scrollbar-thumb"
              style={`top: ${scrollTopPct}%; height: ${scrollThumbPct}%;`}
            ></div>
          </div>
        {/if}
      </div>

      {#if showFriends}
        <NoteFriendDrawer
          docKind="note"
          room={p2pRoom}
          hasUnsavedChanges={hasUnsavedWorkspace}
          onClose={() => (showFriends = false)}
          onNotice={(msg) => (statusNotice = msg)}
        />
      {/if}
    </div>

    {#if colorWheelOpen}
      <ColorWheelPopover
        slotIndex={activeColorSlot}
        hex={colorSlots[activeColorSlot] ?? "#111111"}
        onChange={handleColorWheelChange}
        onReset={handleResetColorSlots}
        onClose={() => (colorWheelOpen = false)}
      />
    {/if}

    {#if contextMenu}
      <div
        class="ctx-menu"
        style={`left: ${contextMenu.x}px; top: ${contextMenu.y}px`}
        role="menu"
      >
        <button class="ghost" onclick={handleUndo} disabled={!note?.can_undo}>Undo</button>
        <button class="ghost" onclick={handleRedo} disabled={!note?.can_redo}>Redo</button>
        <button class="ghost" onclick={handleAddPage}>+ Add Page ({paperKind})</button>
        <button class="ghost" onclick={() => handleImportPdf(null)}>Import PDF...</button>
        {#if note && note.selected_stroke_ids.length > 0}
          <button class="ghost" onclick={handleCutSelection}>Cut Selected Strokes</button>
          <button class="ghost" onclick={handleClearSelection}>Clear Selection</button>
        {/if}
        <button class="ghost" onclick={() => handleSave(false)}>Save .note</button>
        <button class="ghost" onclick={handleExportPdf}>Export as PDF...</button>
      </div>
    {/if}
  {:else}
    <WorkBoard
      {modeSwitch}
      {p2pRoom}
      {showFriends}
      hasUnsavedWorkspace={hasUnsavedWorkspace}
      onDirtyChange={(dirty) => (workDirty = dirty)}
      onToggleFriends={() => (showFriends = !showFriends)}
      onCloseFriends={() => (showFriends = false)}
      onOpenNoteFile={(path) => {
        if (!confirmDiscardDirty()) return;
        subMode = "note";
        void handleOpenFile(path, true);
      }}
    />
  {/if}
</div>

<style>
  .nw-root {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    background: var(--bg);
    position: relative;
  }

  .nw-toolbar {
    min-height: 38px;
    padding: 4px 8px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elevated);
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    flex-shrink: 0;
  }

  .nw-toolbar button,
  .tab-pill,
  .compact-select {
    padding: 3px 7px;
    font-size: 12px;
    font-family: var(--font-mono);
  }

  .nw-toolbar button:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .group {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .sep {
    width: 1px;
    height: 18px;
    background: var(--border);
  }

  .colors {
    gap: 4px;
  }

  .swatch {
    width: 18px;
    height: 18px;
    padding: 0 !important;
    border-radius: 50%;
    border: 1px solid var(--border);
  }

  .swatch.selected {
    outline: 2px solid var(--text);
    outline-offset: 1px;
  }

  .wheel-btn {
    font-size: 11px !important;
    padding: 2px 6px !important;
  }

  .note-scrollbar-track {
    position: absolute;
    top: 8px;
    right: 4px;
    bottom: 8px;
    width: 12px;
    border-radius: 6px;
    background: rgba(255, 255, 255, 0.08);
    cursor: pointer;
    z-index: 15;
    touch-action: none;
  }

  .note-scrollbar-track:hover {
    background: rgba(255, 255, 255, 0.14);
  }

  .note-scrollbar-thumb {
    position: absolute;
    left: 2px;
    right: 2px;
    border-radius: 4px;
    background: rgba(255, 255, 255, 0.55);
    min-height: 24px;
  }

  .note-scrollbar-track:hover .note-scrollbar-thumb {
    background: rgba(255, 255, 255, 0.85);
  }

  .width-btn {
    min-width: 28px;
  }

  .status-strip {
    height: 24px;
    padding: 0 10px;
    border-bottom: 1px solid var(--border);
    background: var(--bg);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    font-size: 11px;
    font-family: var(--font-mono);
    color: var(--text-muted);
    flex-shrink: 0;
  }

  .doc-title {
    color: var(--text);
    display: flex;
    align-items: center;
    gap: 6px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hints {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tag {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 0 5px;
    font-size: 10px;
    color: var(--text);
  }

  .banner.err {
    padding: 4px 10px;
    background: var(--text);
    color: var(--bg);
    font-size: 12px;
    display: flex;
    justify-content: space-between;
    align-items: center;
  }

  .nw-body {
    flex: 1;
    min-height: 0;
    display: flex;
    overflow: hidden;
  }

  .canvas-stage {
    flex: 1;
    min-width: 0;
    min-height: 0;
    position: relative;
    overflow: hidden;
    background: #0a0a0a;
  }

  .note-canvas {
    display: block;
    width: 100%;
    height: 100%;
    touch-action: none;
    cursor: crosshair;
  }

  .note-canvas.eraser-cursor {
    cursor: none;
  }

  .note-canvas.move-cursor {
    cursor: move;
  }

  .note-canvas.default-cursor {
    cursor: default;
  }

  .ctx-menu {
    position: fixed;
    z-index: 40;
    min-width: 170px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    padding: 4px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .ctx-menu button {
    text-align: left;
    font-size: 12px;
    padding: 5px 8px;
  }
</style>
