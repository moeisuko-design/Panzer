<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import {
    calcClearHistory,
    calcClearVariables,
    calcDeleteVariable,
    calcEvaluate,
    calcGetState,
    calcSetAngleMode,
    calcSetExpression,
    onCalcStateChanged,
  } from "../lib/api";
  import type {
    AngleMode,
    CalcHistoryEntry,
    CalcStateSnapshot,
    CalcVariable,
  } from "../lib/types";

  let angleMode = $state<AngleMode>("deg");
  let expression = $state("");
  let lastResult = $state("");
  let lastIsApprox = $state(false);
  let history = $state<CalcHistoryEntry[]>([]);
  let variables = $state<CalcVariable[]>([]);
  let errorText = $state<string | null>(null);
  let copyNotice = $state(false);
  let drawer = $state<"none" | "history" | "vars">("none");
  let historyCursor = $state(-1);

  let inputEl: HTMLInputElement | undefined;
  let unlistenState: (() => void) | null = null;
  let draftTimer: ReturnType<typeof setTimeout> | null = null;
  let copyTimer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;

  function applyState(snap: CalcStateSnapshot, overwriteInput = false) {
    angleMode = snap.angle_mode;
    if (overwriteInput) {
      expression = snap.expression;
    }
    lastResult = snap.last_result;
    lastIsApprox = snap.last_is_approx;
    history = snap.history;
    variables = snap.variables;
  }

  function scheduleSaveDraft(value: string) {
    if (draftTimer !== null) clearTimeout(draftTimer);
    draftTimer = setTimeout(() => {
      draftTimer = null;
      void calcSetExpression(value).catch(() => {});
    }, 220);
  }

  function flushDraftNow() {
    if (draftTimer !== null) {
      clearTimeout(draftTimer);
      draftTimer = null;
    }
    void calcSetExpression(expression).catch(() => {});
  }

  function insertAtCursor(snippet: string) {
    errorText = null;
    historyCursor = -1;
    if (!inputEl) {
      expression += snippet;
      scheduleSaveDraft(expression);
      return;
    }
    const start = inputEl.selectionStart ?? expression.length;
    const end = inputEl.selectionEnd ?? expression.length;
    const next = expression.slice(0, start) + snippet + expression.slice(end);
    expression = next;
    scheduleSaveDraft(next);
    const nextPos = start + snippet.length;
    requestAnimationFrame(() => {
      if (!disposed && inputEl) {
        inputEl.focus();
        inputEl.setSelectionRange(nextPos, nextPos);
      }
    });
  }

  function backspaceAtCursor() {
    errorText = null;
    historyCursor = -1;
    if (!expression) return;
    if (!inputEl) {
      expression = expression.slice(0, -1);
      scheduleSaveDraft(expression);
      return;
    }
    const start = inputEl.selectionStart ?? expression.length;
    const end = inputEl.selectionEnd ?? expression.length;
    if (start !== end) {
      expression = expression.slice(0, start) + expression.slice(end);
      scheduleSaveDraft(expression);
      requestAnimationFrame(() => {
        inputEl?.focus();
        inputEl?.setSelectionRange(start, start);
      });
    } else if (start > 0) {
      expression = expression.slice(0, start - 1) + expression.slice(start);
      scheduleSaveDraft(expression);
      const nextPos = start - 1;
      requestAnimationFrame(() => {
        inputEl?.focus();
        inputEl?.setSelectionRange(nextPos, nextPos);
      });
    }
  }

  function clearInput() {
    expression = "";
    errorText = null;
    historyCursor = -1;
    scheduleSaveDraft("");
    inputEl?.focus();
  }

  async function handleEvaluate() {
    const trimmed = expression.trim();
    if (!trimmed) return;
    errorText = null;
    historyCursor = -1;
    if (draftTimer !== null) {
      clearTimeout(draftTimer);
      draftTimer = null;
    }
    try {
      const out = await calcEvaluate(trimmed);
      if (disposed) return;
      applyState(out.state, true);
    } catch (err) {
      if (!disposed) {
        errorText = String(err);
      }
    } finally {
      if (!disposed) {
        inputEl?.focus();
      }
    }
  }

  async function handleToggleAngleMode() {
    const next: AngleMode = angleMode === "deg" ? "rad" : "deg";
    errorText = null;
    try {
      const snap = await calcSetAngleMode(next);
      if (!disposed) applyState(snap, false);
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
    inputEl?.focus();
  }

  async function handleCopyResult() {
    if (!lastResult || !navigator.clipboard) return;
    try {
      await navigator.clipboard.writeText(lastResult);
      copyNotice = true;
      if (copyTimer !== null) clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copyNotice = false;
      }, 1400);
    } catch {
      // Ignore clipboard failures
    }
  }

  async function handleClearHistory() {
    try {
      const snap = await calcClearHistory();
      if (!disposed) applyState(snap, false);
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
  }

  async function handleClearVariables() {
    try {
      const snap = await calcClearVariables();
      if (!disposed) applyState(snap, false);
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
  }

  async function handleDeleteVariable(name: string) {
    try {
      const snap = await calcDeleteVariable(name);
      if (!disposed) applyState(snap, false);
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
  }

  function handleInputKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") {
      e.preventDefault();
      void handleEvaluate();
    } else if (e.key === "Escape") {
      e.preventDefault();
      clearInput();
    } else if (e.key === "ArrowUp" && history.length > 0) {
      e.preventDefault();
      const nextIdx = Math.min(historyCursor + 1, history.length - 1);
      historyCursor = nextIdx;
      expression = history[nextIdx].expression;
      errorText = null;
    } else if (e.key === "ArrowDown" && historyCursor >= 0) {
      e.preventDefault();
      const nextIdx = historyCursor - 1;
      historyCursor = nextIdx;
      expression = nextIdx >= 0 ? history[nextIdx].expression : "";
      errorText = null;
    }
  }

  function handleBeforeUnload() {
    flushDraftNow();
  }

  onMount(async () => {
    disposed = false;
    window.addEventListener("beforeunload", handleBeforeUnload);
    try {
      const snap = await calcGetState();
      if (disposed) return;
      applyState(snap, true);

      const off = await onCalcStateChanged((nextSnap) => {
        if (!disposed) applyState(nextSnap, false);
      });
      if (disposed) {
        off();
        return;
      }
      unlistenState = off;
    } catch (err) {
      if (!disposed) errorText = String(err);
    }
    requestAnimationFrame(() => {
      if (!disposed) inputEl?.focus();
    });
  });

  onDestroy(() => {
    flushDraftNow();
    disposed = true;
    window.removeEventListener("beforeunload", handleBeforeUnload);
    if (copyTimer !== null) clearTimeout(copyTimer);
    unlistenState?.();
    unlistenState = null;
  });
</script>

<div class="calc-shell">
  <header class="calc-bar">
    <button
      class={["mode-btn", "primary"]}
      title="Toggle Degrees / Radians"
      onclick={handleToggleAngleMode}
    >
      {angleMode.toUpperCase()}
    </button>

    <div class="bar-group">
      <button
        class={["bar-btn", drawer === "history" && "active"]}
        onclick={() => (drawer = drawer === "history" ? "none" : "history")}
      >
        Hist ({history.length})
      </button>
      <button
        class={["bar-btn", drawer === "vars" && "active"]}
        onclick={() => (drawer = drawer === "vars" ? "none" : "vars")}
      >
        Vars ({variables.length})
      </button>
      <button
        class="bar-btn"
        disabled={!lastResult}
        title="Copy result"
        onclick={handleCopyResult}
      >
        {copyNotice ? "Copied" : "Copy"}
      </button>
    </div>
  </header>

  <section class="display" aria-label="Calculator display">
    <input
      class="expr-input"
      bind:this={inputEl}
      bind:value={expression}
      oninput={() => {
        errorText = null;
        historyCursor = -1;
        scheduleSaveDraft(expression);
      }}
      onkeydown={handleInputKeydown}
      placeholder="e.g. sin(30) + 2pi, x = 9.81"
      spellcheck="false"
      autocomplete="off"
    />

    <div class="result-row">
      {#if errorText}
        <span class="err-msg" title={errorText}>{errorText}</span>
      {:else if lastResult}
        <span class="approx-tag" title={lastIsApprox ? "f64 approximation" : "Exact Decimal"}>
          {lastIsApprox ? "≈" : "="}
        </span>
        <span class="result-val" title={lastResult}>{lastResult}</span>
      {:else}
        <span class="result-placeholder">0</span>
      {/if}
    </div>
  </section>

  {#if drawer === "history"}
    <section class="drawer" aria-label="Calculation history">
      <div class="drawer-head">
        <span>History</span>
        <button class="mini-btn" disabled={history.length === 0} onclick={handleClearHistory}>
          Clear
        </button>
      </div>
      {#if history.length === 0}
        <p class="drawer-empty">No history yet.</p>
      {:else}
        <ul class="drawer-list">
          {#each history as item (item.id)}
            <li>
              <button
                class="drawer-item ghost"
                onclick={() => {
                  expression = item.expression;
                  scheduleSaveDraft(item.expression);
                  drawer = "none";
                  inputEl?.focus();
                }}
              >
                <span class="hist-expr">{item.expression}</span>
                <span class="hist-res">
                  {item.is_approx ? "≈ " : "= "}{item.result}
                </span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  {:else if drawer === "vars"}
    <section class="drawer" aria-label="Session variables">
      <div class="drawer-head">
        <span>Variables (type e.g. x = 5)</span>
        <button class="mini-btn" disabled={variables.length === 0} onclick={handleClearVariables}>
          Clear
        </button>
      </div>
      {#if variables.length === 0}
        <p class="drawer-empty">No variables stored. Use <code>x = 12.5</code> to save.</p>
      {:else}
        <ul class="drawer-list">
          {#each variables as v (v.name)}
            <li class="var-row">
              <button
                class="drawer-item ghost"
                onclick={() => {
                  insertAtCursor(v.name);
                  drawer = "none";
                }}
              >
                <span class="hist-expr">{v.name}</span>
                <span class="hist-res">{v.is_approx ? "≈ " : "= "}{v.value}</span>
              </button>
              <button
                class="mini-btn ghost"
                title="Delete variable"
                onclick={() => handleDeleteVariable(v.name)}
              >
                ×
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  {/if}

  <section class="keypad" aria-label="Scientific keypad">
    <!-- Row 1: Primary trig & logs -->
    <button class="fn" onclick={() => insertAtCursor("sin(")}>sin</button>
    <button class="fn" onclick={() => insertAtCursor("cos(")}>cos</button>
    <button class="fn" onclick={() => insertAtCursor("tan(")}>tan</button>
    <button class="fn" onclick={() => insertAtCursor("ln(")}>ln</button>
    <button class="fn" onclick={() => insertAtCursor("log(")}>log</button>

    <!-- Row 2: Inverse trig, root, power -->
    <button class="fn" onclick={() => insertAtCursor("asin(")}>asin</button>
    <button class="fn" onclick={() => insertAtCursor("acos(")}>acos</button>
    <button class="fn" onclick={() => insertAtCursor("atan(")}>atan</button>
    <button class="fn" onclick={() => insertAtCursor("sqrt(")}>√</button>
    <button class="fn" onclick={() => insertAtCursor("^")}>x^y</button>

    <!-- Row 3: Grouping, constants, factorial -->
    <button class="fn" onclick={() => insertAtCursor("(")}>(</button>
    <button class="fn" onclick={() => insertAtCursor(")")}>)</button>
    <button class="fn" onclick={() => insertAtCursor("pi")}>π</button>
    <button class="fn" onclick={() => insertAtCursor("e")}>e</button>
    <button class="fn" onclick={() => insertAtCursor("!")}>x!</button>

    <!-- Row 4: 7 8 9 ⌫ AC -->
    <button class="num" onclick={() => insertAtCursor("7")}>7</button>
    <button class="num" onclick={() => insertAtCursor("8")}>8</button>
    <button class="num" onclick={() => insertAtCursor("9")}>9</button>
    <button class="op" title="Backspace" onclick={backspaceAtCursor}>⌫</button>
    <button class="op" title="Clear input (Esc)" onclick={clearInput}>AC</button>

    <!-- Row 5: 4 5 6 × ÷ -->
    <button class="num" onclick={() => insertAtCursor("4")}>4</button>
    <button class="num" onclick={() => insertAtCursor("5")}>5</button>
    <button class="num" onclick={() => insertAtCursor("6")}>6</button>
    <button class="op" onclick={() => insertAtCursor("*")}>×</button>
    <button class="op" onclick={() => insertAtCursor("/")}>÷</button>

    <!-- Row 6: 1 2 3 + − -->
    <button class="num" onclick={() => insertAtCursor("1")}>1</button>
    <button class="num" onclick={() => insertAtCursor("2")}>2</button>
    <button class="num" onclick={() => insertAtCursor("3")}>3</button>
    <button class="op" onclick={() => insertAtCursor("+")}>+</button>
    <button class="op" onclick={() => insertAtCursor("-")}>−</button>

    <!-- Row 7: 0 . ANS % = -->
    <button class="num" onclick={() => insertAtCursor("0")}>0</button>
    <button class="num" onclick={() => insertAtCursor(".")}>.</button>
    <button class="fn" onclick={() => insertAtCursor("ans")}>ANS</button>
    <button class="op" onclick={() => insertAtCursor("%")}>%</button>
    <button class="primary eq" onclick={() => void handleEvaluate()}>=</button>
  </section>
</div>

<style>
  .calc-shell {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
    padding: 8px;
    gap: 8px;
    background: var(--bg);
    color: var(--text);
    user-select: none;
  }

  .calc-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex-shrink: 0;
  }

  .bar-group {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .mode-btn,
  .bar-btn {
    padding: 3px 8px;
    font-size: 11px;
    font-family: var(--font-mono);
    font-weight: 600;
  }

  .bar-btn.active {
    background: var(--text);
    color: var(--bg);
    border-color: var(--text);
  }

  .bar-btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .display {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-elevated);
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    flex-shrink: 0;
  }

  .expr-input {
    width: 100%;
    border: none;
    background: transparent;
    padding: 0;
    font-family: var(--font-mono);
    font-size: 15px;
    color: var(--text);
    user-select: text;
  }

  .expr-input:focus {
    outline: none;
    border-color: transparent;
  }

  .result-row {
    display: flex;
    align-items: baseline;
    justify-content: flex-end;
    gap: 6px;
    min-height: 28px;
    font-family: var(--font-mono);
    overflow: hidden;
  }

  .approx-tag {
    color: var(--text-muted);
    font-size: 14px;
    flex-shrink: 0;
  }

  .result-val {
    font-size: 22px;
    font-weight: 700;
    color: var(--text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: text;
  }

  .result-placeholder {
    font-size: 22px;
    color: var(--text-muted);
  }

  .err-msg {
    font-size: 12px;
    color: var(--bg);
    background: var(--text);
    padding: 2px 6px;
    border-radius: var(--radius);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .drawer {
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-elevated);
    padding: 6px 8px;
    max-height: 150px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    overflow: hidden;
    flex-shrink: 0;
  }

  .drawer-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 11px;
    color: var(--text-muted);
    font-family: var(--font-mono);
  }

  .drawer-empty {
    margin: 4px 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .drawer-list {
    list-style: none;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .var-row {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .drawer-item {
    width: 100%;
    flex: 1;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
    font-family: var(--font-mono);
    font-size: 12px;
    text-align: left;
  }

  .hist-expr {
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hist-res {
    color: var(--text);
    font-weight: 600;
    flex-shrink: 0;
  }

  .mini-btn {
    padding: 1px 6px;
    font-size: 11px;
    font-family: var(--font-mono);
  }

  .keypad {
    flex: 1;
    min-height: 0;
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    grid-template-rows: repeat(7, minmax(0, 1fr));
    gap: 5px;
  }

  .keypad button {
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    font-family: var(--font-mono);
    font-size: 13px;
    border-radius: var(--radius);
  }

  .keypad button.fn {
    background: var(--bg);
    color: var(--text-muted);
    font-size: 12px;
  }

  .keypad button.fn:hover {
    color: var(--text);
    background: var(--bg-hover);
  }

  .keypad button.num {
    background: var(--bg-elevated);
    font-size: 15px;
    font-weight: 600;
  }

  .keypad button.op {
    background: var(--bg-hover);
    font-size: 15px;
    font-weight: 600;
  }

  .keypad button.eq {
    font-size: 17px;
    font-weight: 700;
  }
</style>
