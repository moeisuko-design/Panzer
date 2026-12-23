<script lang="ts">
  let {
    slotIndex,
    hex,
    onChange,
    onReset,
    onClose,
  }: {
    slotIndex: number;
    hex: string;
    onChange: (nextHex: string) => void;
    onReset: () => void;
    onClose: () => void;
  } = $props();

  const WHEEL_SIZE = 156;
  const RADIUS = WHEEL_SIZE / 2 - 4;

  function clamp(v: number, lo: number, hi: number): number {
    return Math.min(hi, Math.max(lo, v));
  }

  function hexToHsv(raw: string): { h: number; s: number; v: number } {
    const clean = raw.replace("#", "").trim();
    if (!/^[0-9a-fA-F]{6}$/.test(clean)) return { h: 0, s: 0, v: 0.1 };
    const r = parseInt(clean.slice(0, 2), 16) / 255;
    const g = parseInt(clean.slice(2, 4), 16) / 255;
    const b = parseInt(clean.slice(4, 6), 16) / 255;
    const max = Math.max(r, g, b);
    const min = Math.min(r, g, b);
    const d = max - min;
    let h = 0;
    if (d > 1e-6) {
      if (max === r) h = ((g - b) / d + (g < b ? 6 : 0)) * 60;
      else if (max === g) h = ((b - r) / d + 2) * 60;
      else h = ((r - g) / d + 4) * 60;
    }
    const s = max <= 1e-6 ? 0 : d / max;
    return { h, s, v: max };
  }

  function hsvToHex(h: number, s: number, v: number): string {
    const hh = ((h % 360) + 360) % 360;
    const c = v * s;
    const x = c * (1 - Math.abs(((hh / 60) % 2) - 1));
    const m = v - c;
    let r = 0;
    let g = 0;
    let b = 0;
    if (hh < 60) [r, g, b] = [c, x, 0];
    else if (hh < 120) [r, g, b] = [x, c, 0];
    else if (hh < 180) [r, g, b] = [0, c, x];
    else if (hh < 240) [r, g, b] = [0, x, c];
    else if (hh < 300) [r, g, b] = [x, 0, c];
    else [r, g, b] = [c, 0, x];
    const toHex = (n: number) =>
      Math.round(clamp(n + m, 0, 1) * 255)
        .toString(16)
        .padStart(2, "0");
    return `#${toHex(r)}${toHex(g)}${toHex(b)}`;
  }

  let hue = $state(0);
  let sat = $state(0);
  let val = $state(1);
  let hexInput = $state("#111111");
  let wheelCanvas = $state<HTMLCanvasElement | undefined>(undefined);
  let dragging = false;
  let lastSyncedHex = "";

  $effect(() => {
    const incoming = hex.toLowerCase();
    if (incoming !== lastSyncedHex) {
      lastSyncedHex = incoming;
      const parsed = hexToHsv(incoming);
      hue = parsed.h;
      sat = parsed.s;
      val = parsed.v;
      hexInput = incoming;
    }
  });

  function drawWheel(cv: HTMLCanvasElement, h: number, s: number, v: number) {
    const ctx = cv.getContext("2d");
    if (!ctx) return;
    const size = WHEEL_SIZE;
    cv.width = size;
    cv.height = size;
    const cx = size / 2;
    const cy = size / 2;
    const img = ctx.createImageData(size, size);
    const data = img.data;

    for (let y = 0; y < size; y++) {
      for (let x = 0; x < size; x++) {
        const dx = x - cx;
        const dy = y - cy;
        const dist = Math.hypot(dx, dy);
        if (dist > RADIUS) continue;
        const angle = (Math.atan2(dy, dx) * 180) / Math.PI;
        const pxH = (angle + 360) % 360;
        const pxS = clamp(dist / RADIUS, 0, 1);

        const c = v * pxS;
        const xx = c * (1 - Math.abs(((pxH / 60) % 2) - 1));
        const m = v - c;
        let r = 0;
        let g = 0;
        let b = 0;
        if (pxH < 60) [r, g, b] = [c, xx, 0];
        else if (pxH < 120) [r, g, b] = [xx, c, 0];
        else if (pxH < 180) [r, g, b] = [0, c, xx];
        else if (pxH < 240) [r, g, b] = [0, xx, c];
        else if (pxH < 300) [r, g, b] = [xx, 0, c];
        else [r, g, b] = [c, 0, xx];

        const off = (y * size + x) * 4;
        data[off] = Math.round((r + m) * 255);
        data[off + 1] = Math.round((g + m) * 255);
        data[off + 2] = Math.round((b + m) * 255);
        data[off + 3] = 255;
      }
    }
    ctx.putImageData(img, 0, 0);

    // Subtle circular border
    ctx.strokeStyle = "rgba(255, 255, 255, 0.35)";
    ctx.lineWidth = 1.25;
    ctx.beginPath();
    ctx.arc(cx, cy, RADIUS, 0, Math.PI * 2);
    ctx.stroke();

    // Active selector marker
    const rad = (h * Math.PI) / 180;
    const mx = cx + Math.cos(rad) * s * RADIUS;
    const my = cy + Math.sin(rad) * s * RADIUS;
    ctx.strokeStyle = "#000000";
    ctx.lineWidth = 3;
    ctx.beginPath();
    ctx.arc(mx, my, 6, 0, Math.PI * 2);
    ctx.stroke();
    ctx.strokeStyle = "#ffffff";
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.arc(mx, my, 6, 0, Math.PI * 2);
    ctx.stroke();
  }

  $effect(() => {
    if (wheelCanvas) {
      drawWheel(wheelCanvas, hue, sat, val);
    }
  });

  function commitColor(nextH: number, nextS: number, nextV: number) {
    hue = nextH;
    sat = nextS;
    val = nextV;
    const nextHex = hsvToHex(nextH, nextS, nextV);
    hexInput = nextHex;
    lastSyncedHex = nextHex;
    onChange(nextHex);
  }

  function pickAtEvent(e: PointerEvent) {
    if (!wheelCanvas) return;
    const rect = wheelCanvas.getBoundingClientRect();
    const x = e.clientX - rect.left - WHEEL_SIZE / 2;
    const y = e.clientY - rect.top - WHEEL_SIZE / 2;
    const dist = Math.hypot(x, y);
    const nextS = clamp(dist / RADIUS, 0, 1);
    const nextH = ((Math.atan2(y, x) * 180) / Math.PI + 360) % 360;
    // If picking on a pitch-black slot (v == 0), lift brightness slightly so chosen hue is visible
    const nextV = val < 0.08 && nextS > 0.05 ? 0.85 : val;
    commitColor(nextH, nextS, nextV);
  }

  function handleHexApply() {
    const raw = hexInput.trim();
    const normalized = raw.startsWith("#") ? raw : `#${raw}`;
    if (/^#[0-9a-fA-F]{6}$/.test(normalized)) {
      const lower = normalized.toLowerCase();
      const parsed = hexToHsv(lower);
      hue = parsed.h;
      sat = parsed.s;
      val = parsed.v;
      hexInput = lower;
      lastSyncedHex = lower;
      onChange(lower);
    }
  }
</script>

<div class="cw-popover" role="dialog" aria-label="Color Wheel">
  <div class="cw-head">
    <span>Slot #{slotIndex + 1} Color</span>
    <button class="ghost" onclick={onClose} title="Close">x</button>
  </div>

  <canvas
    bind:this={wheelCanvas}
    class="cw-canvas"
    width={WHEEL_SIZE}
    height={WHEEL_SIZE}
    onpointerdown={(e) => {
      dragging = true;
      e.currentTarget.setPointerCapture(e.pointerId);
      pickAtEvent(e);
    }}
    onpointermove={(e) => {
      if (dragging) pickAtEvent(e);
    }}
    onpointerup={(e) => {
      dragging = false;
      if (e.currentTarget.hasPointerCapture(e.pointerId)) {
        e.currentTarget.releasePointerCapture(e.pointerId);
      }
    }}
  ></canvas>

  <label class="cw-slider">
    <span>Brightness</span>
    <input
      type="range"
      min="0"
      max="100"
      value={Math.round(val * 100)}
      oninput={(e) => {
        const nextV = Number((e.currentTarget as HTMLInputElement).value) / 100;
        commitColor(hue, sat, nextV);
      }}
    />
  </label>

  <div class="cw-hex-row">
    <span class="cw-preview" style={`background: ${hexInput}`}></span>
    <input
      type="text"
      maxlength="7"
      bind:value={hexInput}
      onchange={handleHexApply}
      onkeydown={(e) => {
        if (e.key === "Enter") handleHexApply();
        if (e.key === "Escape") onClose();
      }}
    />
  </div>

  <div class="cw-actions">
    <button class="ghost" onclick={onReset} title="Restore default 8 colors">Reset</button>
    <button class="primary" onclick={onClose}>Done</button>
  </div>
</div>

<style>
  .cw-popover {
    position: absolute;
    top: 42px;
    left: 260px;
    z-index: 60;
    width: 184px;
    padding: 8px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.55);
  }

  .cw-head {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-muted);
  }

  .cw-canvas {
    width: 156px;
    height: 156px;
    cursor: crosshair;
    touch-action: none;
    display: block;
  }

  .cw-slider {
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-muted);
  }

  .cw-slider input {
    width: 100%;
    accent-color: #ffffff;
  }

  .cw-hex-row {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .cw-preview {
    width: 22px;
    height: 22px;
    border: 1px solid var(--border-strong);
    flex-shrink: 0;
  }

  .cw-hex-row input {
    flex: 1;
    min-width: 0;
    padding: 3px 6px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .cw-actions {
    width: 100%;
    display: flex;
    justify-content: space-between;
    gap: 6px;
  }

  .cw-actions button {
    padding: 3px 8px;
    font-size: 11px;
    font-family: var(--font-mono);
  }
</style>
