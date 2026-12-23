<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import { shell } from "./lib/stores/shell.svelte";
  import type { ModuleId } from "./lib/types";
  import Dashboard from "./modules/Dashboard.svelte";
  import Browser from "./modules/Browser.svelte";
  import NoteWork from "./modules/NoteWork.svelte";
  import ChessPlaceholder from "./modules/ChessPlaceholder.svelte";
  import CalculatorPopup from "./modules/CalculatorPopup.svelte";

  const NAV_ITEMS: { id: ModuleId; label: string }[] = [
    { id: "dashboard", label: "Dashboard" },
    { id: "browser", label: "Browser" },
    { id: "note_work", label: "Workspace" },
  ];

  function moduleLabel(id: ModuleId): string {
    switch (id) {
      case "dashboard":
        return "Dashboard";
      case "browser":
        return "Browser";
      case "note_work":
        return "Workspace";
      case "chess":
        return "Chess";
    }
  }

  const showCalcButton = $derived(
    shell.activeModule === "browser" || shell.activeModule === "note_work",
  );

  const showFps = $derived(
    shell.settings.developer_tools_enabled &&
      shell.settings.show_fps &&
      shell.popupMode === null,
  );

  const showTopbar = $derived(shell.isPopout || shell.activeModule !== "dashboard");

  let fpsValue = $state<number | null>(null);
  let frameMs = $state<number | null>(null);

  $effect(() => {
    if (!showFps) {
      fpsValue = null;
      frameMs = null;
      return;
    }

    let raf = 0;
    let frames = 0;
    let lastSample = performance.now();

    const tick = (now: number) => {
      frames += 1;
      const elapsed = now - lastSample;
      if (elapsed >= 300) {
        fpsValue = Math.round((frames * 1000) / elapsed);
        frameMs = Math.round((elapsed / frames) * 10) / 10;
        frames = 0;
        lastSample = now;
      }
      raf = requestAnimationFrame(tick);
    };

    raf = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(raf);
    };
  });

  function handleGlobalKeydown(e: KeyboardEvent) {
    if (shell.popupMode !== null || e.repeat) return;
    if (e.altKey && !e.ctrlKey && !e.shiftKey && !e.metaKey && e.code === "KeyC") {
      const canCalcOnDashboard =
        shell.activeModule === "dashboard" &&
        shell.settings.tools_enabled &&
        shell.settings.tool_calculator_enabled;
      if (
        shell.activeModule === "browser" ||
        shell.activeModule === "note_work" ||
        canCalcOnDashboard
      ) {
        e.preventDefault();
        void shell.toggleCalculator();
      }
    }
  }

  onMount(() => {
    if (shell.popupMode === null) {
      window.addEventListener("keydown", handleGlobalKeydown);
      void shell.init();
    }
  });

  onDestroy(() => {
    window.removeEventListener("keydown", handleGlobalKeydown);
    if (shell.popupMode === null) {
      shell.dispose();
    }
  });
</script>

{#if shell.popupMode === "calc"}
  <CalculatorPopup />
{:else}
<div class="shell">
  {#if showTopbar}
    <header class="topbar">
      <div class="left">
        <span class="brand" title="Meitnerium Study Suite">Mt</span>
        {#if !shell.isPopout}
          <nav class="nav" aria-label="Modules">
            {#each NAV_ITEMS as item (item.id)}
              <button
                class={["nav-btn", shell.activeModule === item.id && "active"]}
                onclick={() => shell.openModule(item.id)}
              >
                {item.label}
              </button>
            {/each}
          </nav>
        {:else}
          <span class="popout-label">Pop-out: {moduleLabel(shell.activeModule)}</span>
        {/if}
      </div>

      <div class="right">
        {#if showFps}
          <span
            class="fps-pill"
            title={frameMs !== null ? `Frame time: ${frameMs} ms` : "UI frame rate"}
          >
            {fpsValue !== null ? `${fpsValue} FPS` : "-- FPS"}
          </span>
        {/if}

        {#if shell.activeModules.length > 0}
          <div class="ram-pills" title="Currently loaded modules in memory">
            {#each shell.activeModules as usage (usage.module)}
              <span class="ram-pill">
                {moduleLabel(usage.module)} ({usage.window_count})
              </span>
            {/each}
          </div>
        {/if}

        {#if showCalcButton}
          <button
            class="calc-btn"
            title="Scientific Calculator (Alt+C)"
            onclick={() => shell.toggleCalculator()}
          >
            Calc
          </button>
        {/if}

        {#if !shell.isPopout && shell.activeModule !== "dashboard"}
          <button
            class="icon-btn"
            title="Pop out module into a separate window"
            aria-label="Pop out module"
            onclick={() => shell.popoutCurrent()}
          >
            ↗
          </button>
        {/if}
      </div>
    </header>
  {/if}

  {#if !showTopbar && showFps}
    <span
      class="fps-pill fps-floating"
      title={frameMs !== null ? `Frame time: ${frameMs} ms` : "UI frame rate"}
    >
      {fpsValue !== null ? `${fpsValue} FPS` : "-- FPS"}
    </span>
  {/if}

  {#if shell.errorMessage}
    <div class="error-banner">
      <span>{shell.errorMessage}</span>
      <button class="ghost" onclick={() => (shell.errorMessage = null)}>✕</button>
    </div>
  {/if}

  <main class="viewport">
    {#if shell.activeModule === "dashboard"}
      <Dashboard />
    {:else if shell.activeModule === "browser"}
      <Browser />
    {:else if shell.activeModule === "note_work"}
      <NoteWork />
    {:else if shell.activeModule === "chess"}
      <ChessPlaceholder />
    {/if}
  </main>
</div>
{/if}

<style>
  .shell {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
  }

  .topbar {
    height: 40px;
    padding: 0 10px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elevated);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-shrink: 0;
  }

  .left,
  .right {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .brand {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border-radius: var(--radius);
    background: var(--text);
    border: 1px solid var(--text);
    color: var(--bg);
    font-weight: 700;
    font-size: 12px;
    font-family: var(--font-mono);
  }

  .nav {
    display: flex;
    gap: 4px;
  }

  .nav-btn {
    padding: 4px 10px;
    font-size: 13px;
    border-color: transparent;
    background: transparent;
    color: var(--text-muted);
  }

  .nav-btn:hover {
    color: var(--text);
    background: var(--bg-hover);
  }

  .nav-btn.active {
    color: var(--text);
    background: var(--bg);
    border-color: var(--border);
  }

  .popout-label {
    font-size: 13px;
    color: var(--text-muted);
  }

  .ram-pills {
    display: flex;
    gap: 4px;
  }

  .ram-pill,
  .fps-pill {
    font-size: 11px;
    font-family: var(--font-mono);
    color: var(--text);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 1px 7px;
  }

  .fps-pill {
    min-width: 56px;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .fps-floating {
    position: fixed;
    left: 14px;
    bottom: 12px;
    z-index: 45;
    pointer-events: none;
    background: rgba(24, 24, 27, 0.85);
    border-color: rgba(255, 255, 255, 0.24);
    backdrop-filter: blur(8px);
  }

  .calc-btn {
    height: 28px;
    padding: 0 9px;
    font-size: 12px;
    font-family: var(--font-mono);
  }

  .icon-btn {
    width: 28px;
    height: 28px;
    padding: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    font-size: 14px;
  }

  .error-banner {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 12px;
    background: var(--text);
    border-bottom: 1px solid var(--border);
    color: var(--bg);
    font-size: 13px;
    font-weight: 600;
  }

  .viewport {
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }
</style>
