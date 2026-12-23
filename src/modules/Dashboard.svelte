<script lang="ts">
  import mountainBg from "../assets/dashboard-mountain.jpg";
  import { aiGetStatus, aiSetApiKey, aiSwitchProvider, aiTestConnection } from "../lib/api";
  import { shell } from "../lib/stores/shell.svelte";
  import type { AiStatusSnapshot, AiTestResult, AppSettings } from "../lib/types";

  type BoolSettingKey = {
    [K in keyof AppSettings]: AppSettings[K] extends boolean ? K : never;
  }[keyof AppSettings];

  let searchQuery = $state("");
  let showSettings = $state(false);
  let showToolsMenu = $state(false);
  let devToolsExpanded = $state(true);

  let aiStatus = $state<AiStatusSnapshot | null>(null);
  let apiKeyInput = $state("");
  let aiTesting = $state(false);
  let aiTestResult = $state<AiTestResult | null>(null);
  let aiNotice = $state<string | null>(null);

  const hasVisibleTools = $derived(
    shell.settings.tools_enabled &&
      (shell.settings.tool_calculator_enabled ||
        shell.settings.tool_popout_enabled ||
        shell.settings.tool_timer_enabled ||
        shell.settings.tool_translate_enabled ||
        shell.settings.tool_vanishing_pen_enabled),
  );

  function toggleSetting(key: BoolSettingKey) {
    void shell.updateSettings({
      ...shell.settings,
      [key]: !shell.settings[key],
    });
  }

  function updateSettingField(
    key: "default_search_engine" | "ai_provider" | "ai_endpoint" | "ai_model",
    value: string,
  ) {
    if (key === "ai_provider") {
      aiTestResult = null;
      aiNotice = null;
      void aiSwitchProvider(value)
        .then((updated) => {
          shell.settings = updated;
          return refreshAiStatus();
        })
        .catch((err) => {
          aiNotice = String(err);
        });
      return;
    }
    void shell
      .updateSettings({
        ...shell.settings,
        [key]: value,
      })
      .then(() => {
        if (key === "ai_endpoint" || key === "ai_model") {
          void refreshAiStatus();
        }
      });
  }

  async function refreshAiStatus() {
    try {
      aiStatus = await aiGetStatus();
    } catch {
      // ignore outside desktop runtime
    }
  }

  async function handleToggleSettings() {
    showSettings = !showSettings;
    if (showSettings) {
      await refreshAiStatus();
    }
  }

  function handleSearchSubmit(e: SubmitEvent) {
    e.preventDefault();
    const query = searchQuery;
    searchQuery = "";
    void shell.openSearchInBrowser(query);
  }

  async function handleSaveApiKey() {
    aiNotice = null;
    try {
      aiStatus = await aiSetApiKey(shell.settings.ai_provider, apiKeyInput);
      apiKeyInput = "";
      aiNotice = aiStatus.has_api_key
        ? "API key encrypted (Windows DPAPI) & saved locally."
        : "API key cleared.";
    } catch (err) {
      aiNotice = String(err);
    }
  }

  async function handleClearApiKey() {
    apiKeyInput = "";
    await handleSaveApiKey();
  }

  async function handleTestAi() {
    aiTesting = true;
    aiTestResult = null;
    aiNotice = null;
    try {
      aiTestResult = await aiTestConnection();
    } catch (err) {
      aiTestResult = { ok: false, message: String(err), models: [] };
    } finally {
      aiTesting = false;
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && showSettings) {
      showSettings = false;
    }
  }

  const TOOL_TOGGLES: { key: BoolSettingKey; label: string; soon?: boolean }[] = [
    { key: "tool_calculator_enabled", label: "Calculator" },
    { key: "tool_popout_enabled", label: "Split / Pop-out", soon: true },
    { key: "tool_timer_enabled", label: "Study Timer", soon: true },
    { key: "tool_translate_enabled", label: "Translate", soon: true },
    { key: "tool_vanishing_pen_enabled", label: "Vanishing Pen", soon: true },
  ];
</script>

<svelte:window onkeydown={handleWindowKeydown} />

{#snippet pillSwitch(
  checked: boolean,
  onchange: () => void,
  ariaLabel: string,
  disabled: boolean = false,
)}
  <button
    type="button"
    role="switch"
    aria-checked={checked}
    aria-label={ariaLabel}
    {disabled}
    class={["pill-switch", checked && "on", disabled && "disabled"]}
    onclick={onchange}
  >
    <span class="switch-knob">
      {#if checked}
        <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path
            d="M2.5 6.2L5 8.6L9.5 3.6"
            stroke="currentColor"
            stroke-width="1.9"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      {:else}
        <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path
            d="M3.4 3.4L8.6 8.6M8.6 3.4L3.4 8.6"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
          />
        </svg>
      {/if}
    </span>
  </button>
{/snippet}

<div class="dash-shell">
  <div class="dash-backdrop" style={`background-image: url(${mountainBg})`} aria-hidden="true"></div>
  <div class="dash-frame-vignette" aria-hidden="true"></div>

  <!-- Left Section: Recent Notes/Work placeholder button (intentionally no-op for now) -->
  <button
    type="button"
    class="corner-btn left-btn"
    aria-label="Recent Notes & Work (coming soon)"
    title="Recent Notes & Work"
  >
    <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <path
        d="M7 3.5H14.2L18.5 7.8V19.5C18.5 20.05 18.05 20.5 17.5 20.5H7C6.45 20.5 6 20.05 6 19.5V4.5C6 3.95 6.45 3.5 7 3.5Z"
        stroke="currentColor"
        stroke-width="1.9"
        stroke-linejoin="round"
      />
      <path d="M14 3.5V8H18.5" stroke="currentColor" stroke-width="1.9" stroke-linejoin="round" />
    </svg>
  </button>

  <!-- Top Section: Daily Tools icon strip -->
  {#if hasVisibleTools}
    <div class="tools-strip" role="toolbar" aria-label="Daily tools">
      {#if shell.settings.tool_calculator_enabled}
        <button
          type="button"
          class="tool-chip"
          title="Scientific Calculator (Alt+C)"
          aria-label="Open Scientific Calculator"
          onclick={() => shell.toggleCalculator()}
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <rect x="2.5" y="1.8" width="11" height="12.4" rx="1.6" stroke="currentColor" stroke-width="1.4" />
            <rect x="4.5" y="3.8" width="7" height="2.4" rx="0.5" fill="currentColor" opacity="0.85" />
            <circle cx="5.4" cy="8.7" r="0.8" fill="currentColor" />
            <circle cx="8" cy="8.7" r="0.8" fill="currentColor" />
            <circle cx="10.6" cy="8.7" r="0.8" fill="currentColor" />
            <circle cx="5.4" cy="11.4" r="0.8" fill="currentColor" />
            <circle cx="8" cy="11.4" r="0.8" fill="currentColor" />
            <circle cx="10.6" cy="11.4" r="0.8" fill="currentColor" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_popout_enabled}
        <button
          type="button"
          class="tool-chip placeholder"
          title="Window Pop-out / Split (Coming soon)"
          aria-label="Window Pop-out / Split (Coming soon)"
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <rect x="2" y="2.8" width="12" height="10.4" rx="1.5" stroke="currentColor" stroke-width="1.4" />
            <path d="M8 2.8V13.2" stroke="currentColor" stroke-width="1.4" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_timer_enabled}
        <button
          type="button"
          class="tool-chip placeholder"
          title="Study Timer (Coming soon)"
          aria-label="Study Timer (Coming soon)"
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <circle cx="8" cy="8.6" r="5" stroke="currentColor" stroke-width="1.4" />
            <path d="M8 6V8.8L9.8 10" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
            <path d="M6.4 1.9H9.6" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_translate_enabled}
        <button
          type="button"
          class="tool-chip placeholder"
          title="Translate (Coming soon)"
          aria-label="Translate (Coming soon)"
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M2.5 4.2H8.5M5.5 2.5V4.2M7.2 4.2C6.6 6.7 5.2 8.7 3 10.2" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" />
            <path d="M8.8 12.8L11.2 6.8L13.6 12.8M9.6 10.8H12.8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
      {/if}

      {#if shell.settings.tool_vanishing_pen_enabled}
        <button
          type="button"
          class="tool-chip placeholder"
          title="Vanishing Pen (Coming soon)"
          aria-label="Vanishing Pen (Coming soon)"
        >
          <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M10.8 2.6L13.4 5.2L6.2 12.4L2.8 13.2L3.6 9.8L10.8 2.6Z" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
            <path d="M9.4 4L12 6.6" stroke="currentColor" stroke-width="1.3" />
          </svg>
        </button>
      {/if}
    </div>
  {/if}

  <!-- Right Section Trigger: Settings gear button -->
  <button
    type="button"
    class={["corner-btn right-btn", showSettings && "open"]}
    aria-label={showSettings ? "Close Settings" : "Open Settings"}
    aria-expanded={showSettings}
    title="Settings"
    onclick={handleToggleSettings}
  >
    <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <circle cx="12" cy="12" r="3.4" stroke="currentColor" stroke-width="1.9" />
      <path
        d="M19.4 15A1.65 1.65 0 0 0 19.73 16.82L19.79 16.88A2 2 0 1 1 16.96 19.71L16.9 19.65A1.65 1.65 0 0 0 15.08 19.32A1.65 1.65 0 0 0 14.08 20.83V21A2 2 0 1 1 10.08 21V20.91A1.65 1.65 0 0 0 9 19.4A1.65 1.65 0 0 0 7.18 19.73L7.12 19.79A2 2 0 1 1 4.29 16.96L4.35 16.9A1.65 1.65 0 0 0 4.68 15.08A1.65 1.65 0 0 0 3.17 14.08H3A2 2 0 1 1 3 10.08H3.09A1.65 1.65 0 0 0 4.6 9A1.65 1.65 0 0 0 4.27 7.18L4.21 7.12A2 2 0 1 1 7.04 4.29L7.1 4.35A1.65 1.65 0 0 0 8.92 4.68H9A1.65 1.65 0 0 0 10 3.17V3A2 2 0 1 1 14 3V3.09A1.65 1.65 0 0 0 15 4.6A1.65 1.65 0 0 0 16.82 4.27L16.88 4.21A2 2 0 1 1 19.71 7.04L19.65 7.1A1.65 1.65 0 0 0 19.32 8.92V9A1.65 1.65 0 0 0 20.83 10H21A2 2 0 1 1 21 14H20.91A1.65 1.65 0 0 0 19.4 15Z"
        stroke="currentColor"
        stroke-width="1.65"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
  </button>

  <!-- Middle Section: Sharp mountain hero card -->
  <section class="hero-card" style={`background-image: url(${mountainBg})`} aria-label="Dashboard launcher">
    <form class="search-shell" onsubmit={handleSearchSubmit}>
      <div class="search-inner">
        <input
          type="text"
          class={["search-input", searchQuery.length > 0 && "has-value"]}
          placeholder="Search"
          aria-label="Search the web"
          bind:value={searchQuery}
        />
        <button type="submit" class="search-icon-btn" aria-label="Search in Browser" title="Search in Browser">
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <circle cx="11" cy="11" r="6.8" stroke="currentColor" stroke-width="2.1" />
            <path d="M16.2 16.2L20.5 20.5" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" />
          </svg>
        </button>
      </div>
    </form>

    <div class="module-dock" aria-label="Launch modules">
      <button type="button" class="tile-btn" onclick={() => shell.openModule("browser")}>
        <span class="tile-box">
          <svg viewBox="0 0 40 40" fill="none" aria-hidden="true">
            <circle cx="20" cy="20" r="14.5" stroke="currentColor" stroke-width="2.3" />
            <ellipse cx="20" cy="20" rx="6.4" ry="14.5" stroke="currentColor" stroke-width="2.1" />
            <path d="M5.8 20H34.2" stroke="currentColor" stroke-width="2.1" />
            <path d="M8.5 12.2H31.5" stroke="currentColor" stroke-width="1.9" />
            <path d="M8.5 27.8H31.5" stroke="currentColor" stroke-width="1.9" />
          </svg>
        </span>
        <span class="tile-label">Browser</span>
      </button>

      <button type="button" class="tile-btn" onclick={() => shell.openModule("note_work")}>
        <span class="tile-box">
          <svg viewBox="0 0 40 40" fill="none" aria-hidden="true">
            <path
              d="M20 5.5L32.8 12.6V27.4L20 34.5L7.2 27.4V12.6L20 5.5Z"
              stroke="currentColor"
              stroke-width="2.3"
              stroke-linejoin="round"
            />
            <path d="M7.2 12.6L20 19.8L32.8 12.6" stroke="currentColor" stroke-width="2.1" stroke-linejoin="round" />
            <path d="M20 19.8V34.5" stroke="currentColor" stroke-width="2.1" stroke-linejoin="round" />
            <path d="M13.5 9.2L26.5 16.4" stroke="currentColor" stroke-width="1.7" opacity="0.7" />
          </svg>
        </span>
        <span class="tile-label">Workspace</span>
      </button>
    </div>
  </section>

  <!-- Right Section: Settings Overlay Drawer -->
  {#if showSettings}
    <button
      type="button"
      class="drawer-backdrop"
      aria-label="Close Settings overlay"
      onclick={() => (showSettings = false)}
    ></button>

    <aside class="settings-drawer" aria-label="Settings">
      <div class="drawer-title-pill">Setting</div>

      <div class="setting-block">
        <div class="setting-row">
          <span class="setting-pill">Study Focus Mode</span>
          {@render pillSwitch(
            shell.settings.study_focus_enabled,
            () => toggleSetting("study_focus_enabled"),
            "Toggle Study Focus Mode",
          )}
        </div>
        <p class="setting-desc">Enabling blocks any distraction website.</p>
      </div>

      <div class="setting-block">
        <div class="setting-row">
          <span class="setting-pill">Adblocker</span>
          {@render pillSwitch(
            shell.settings.adblock_enabled,
            () => toggleSetting("adblock_enabled"),
            "Toggle Adblocker",
          )}
        </div>
        <p class="setting-desc">Enabling blocks Ads (exempt Streaming platform)</p>
      </div>

      <div class="setting-block">
        <div class="setting-row">
          <span class="setting-pill">Phishing Protection</span>
          {@render pillSwitch(
            shell.settings.phishing_protection_enabled,
            () => toggleSetting("phishing_protection_enabled"),
            "Toggle Phishing Protection",
          )}
        </div>
        <p class="setting-desc">
          Enabling phishing &amp; Malware Protection,<br />
          Protects you from phishing and malware
        </p>
      </div>

      <div class="setting-block">
        <div class="setting-row">
          <div class="pill-with-action">
            <span class="setting-pill">Tools</span>
            <button
              type="button"
              class={["row-icon-btn dots-btn", showToolsMenu && "active"]}
              title="Choose which tools appear"
              aria-label="Configure individual tools"
              aria-expanded={showToolsMenu}
              onclick={() => (showToolsMenu = !showToolsMenu)}
            >
              •••
            </button>
          </div>
          {@render pillSwitch(
            shell.settings.tools_enabled,
            () => toggleSetting("tools_enabled"),
            "Toggle Daily Tools",
          )}
        </div>
        <p class="setting-desc">Enabling Daily tools</p>

        {#if showToolsMenu}
          <div class="sub-panel">
            {#each TOOL_TOGGLES as tool (tool.key)}
              <div class={["sub-row", !shell.settings.tools_enabled && "dimmed"]}>
                <span class="sub-label">
                  {tool.label}
                  {#if tool.soon}
                    <span class="soon-badge">Soon</span>
                  {/if}
                </span>
                {@render pillSwitch(
                  shell.settings[tool.key],
                  () => toggleSetting(tool.key),
                  `Toggle ${tool.label}`,
                  !shell.settings.tools_enabled,
                )}
              </div>
            {/each}
          </div>
        {/if}
      </div>

      <div class="setting-block">
        <div class="setting-row">
          <div class="pill-with-action">
            <span class="setting-pill">Developer tools</span>
            <button
              type="button"
              class={["row-icon-btn chevron-btn", devToolsExpanded && "expanded"]}
              title={devToolsExpanded ? "Collapse developer settings" : "Expand developer settings"}
              aria-label="Toggle developer settings section"
              aria-expanded={devToolsExpanded}
              onclick={() => (devToolsExpanded = !devToolsExpanded)}
            >
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <path
                  d="M4 6L8 10L12 6"
                  stroke="currentColor"
                  stroke-width="1.8"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>
          </div>
          {@render pillSwitch(
            shell.settings.developer_tools_enabled,
            () => toggleSetting("developer_tools_enabled"),
            "Toggle Developer tools",
          )}
        </div>

        {#if devToolsExpanded}
          <div class={["dev-section", !shell.settings.developer_tools_enabled && "dimmed"]}>
            <div class="setting-row compact">
              <span class="setting-pill small">Fps Display</span>
              {@render pillSwitch(
                shell.settings.show_fps,
                () => toggleSetting("show_fps"),
                "Toggle FPS Display",
                !shell.settings.developer_tools_enabled,
              )}
            </div>

            <div class="dev-field">
              <label for="dash-search-engine">Search Engine</label>
              <select
                id="dash-search-engine"
                value={shell.settings.default_search_engine}
                onchange={(e) =>
                  updateSettingField("default_search_engine", e.currentTarget.value)}
              >
                <option value="duckduckgo">DuckDuckGo</option>
                <option value="google">Google</option>
              </select>
            </div>

            <div class="ai-box">
              <div class="ai-box-title">AI Agent</div>

              <div class="dev-field">
                <label for="dash-ai-provider">Provider</label>
                <select
                  id="dash-ai-provider"
                  value={shell.settings.ai_provider}
                  onchange={(e) => updateSettingField("ai_provider", e.currentTarget.value)}
                >
                  <option value="ollama">Local (Ollama)</option>
                  <option value="openai">OpenAI</option>
                  <option value="gemini">Gemini</option>
                  <option value="claude">Claude</option>
                </select>
              </div>

              <div class="dev-field">
                <label for="dash-ai-endpoint">Endpoint</label>
                <input
                  id="dash-ai-endpoint"
                  value={shell.settings.ai_endpoint}
                  onchange={(e) => updateSettingField("ai_endpoint", e.currentTarget.value)}
                />
              </div>

              <div class="dev-field">
                <label for="dash-ai-model">Model</label>
                <input
                  id="dash-ai-model"
                  value={shell.settings.ai_model}
                  onchange={(e) => updateSettingField("ai_model", e.currentTarget.value)}
                />
              </div>

              <div class="dev-field">
                <label for="dash-ai-key">
                  API Key ({shell.settings.ai_provider})
                  {#if aiStatus?.has_api_key}
                    <span class="key-hint">Saved: {aiStatus.api_key_hint}</span>
                  {:else if shell.settings.ai_provider === "ollama"}
                    <span class="key-hint">Optional</span>
                  {:else}
                    <span class="key-hint">Required</span>
                  {/if}
                </label>
                <div class="key-row">
                  <input
                    id="dash-ai-key"
                    type="password"
                    bind:value={apiKeyInput}
                    placeholder={aiStatus?.has_api_key ? "Replace key..." : "Paste API key..."}
                  />
                  <button
                    type="button"
                    class="dev-btn"
                    onclick={handleSaveApiKey}
                    disabled={!apiKeyInput.trim()}
                  >
                    Save
                  </button>
                  {#if aiStatus?.has_api_key}
                    <button type="button" class="dev-btn ghost-btn" onclick={handleClearApiKey}>
                      Clear
                    </button>
                  {/if}
                </div>
              </div>

              <div class="ai-actions">
                <button
                  type="button"
                  class="dev-btn test-btn"
                  disabled={aiTesting}
                  onclick={handleTestAi}
                >
                  {aiTesting ? "Testing..." : "Test AI Connection"}
                </button>
              </div>

              {#if aiNotice}
                <p class="ai-msg">{aiNotice}</p>
              {/if}
              {#if aiTestResult}
                <p class={["ai-msg", !aiTestResult.ok && "ai-err"]}>{aiTestResult.message}</p>
              {/if}

              {#if aiTestResult && aiTestResult.models.length > 0}
                <div class="model-pills">
                  {#each aiTestResult.models as modelName (modelName)}
                    <button
                      type="button"
                      class={[
                        "model-pill",
                        shell.settings.ai_model === modelName && "selected",
                      ]}
                      onclick={() => updateSettingField("ai_model", modelName)}
                    >
                      {modelName}
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          </div>
        {/if}
      </div>
    </aside>
  {/if}
</div>

<style>
  .dash-shell {
    position: relative;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: #8aa2c8;
  }

  .dash-backdrop {
    position: absolute;
    inset: 0;
    background-size: cover;
    background-position: center 45%;
    transform: scale(1.09);
    filter: blur(20px) saturate(1.08) brightness(0.98);
    z-index: 0;
  }

  .dash-frame-vignette {
    position: absolute;
    inset: 0;
    background: linear-gradient(
      180deg,
      rgba(128, 152, 200, 0.24) 0%,
      rgba(220, 232, 248, 0.14) 55%,
      rgba(116, 136, 178, 0.28) 100%
    );
    box-shadow: inset 0 0 32px rgba(15, 23, 42, 0.24);
    z-index: 1;
    pointer-events: none;
  }

  /* Corner buttons (Left Recent + Right Setting trigger) */
  .corner-btn {
    position: absolute;
    top: 10px;
    width: 42px;
    height: 42px;
    padding: 0;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.26);
    background: rgba(114, 118, 245, 0.72);
    backdrop-filter: blur(10px);
    color: #3f39a8;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    z-index: 35;
    box-shadow: 0 4px 12px rgba(30, 41, 59, 0.18);
    transition: background 140ms ease, transform 120ms ease, color 140ms ease;
  }

  .corner-btn svg {
    width: 24px;
    height: 24px;
  }

  .corner-btn:hover {
    background: rgba(124, 128, 250, 0.86);
    border-color: rgba(255, 255, 255, 0.45);
    color: #2f2a8f;
    transform: translateY(-1px);
  }

  .left-btn {
    left: 10px;
  }

  .right-btn {
    right: 10px;
  }

  .right-btn.open {
    background: #2b2b2e;
    border-color: rgba(255, 255, 255, 0.14);
    color: #6e72f5;
  }

  .right-btn.open:hover {
    background: #35353a;
    color: #8488ff;
  }

  /* Top Section: 5 daily tool icons */
  .tools-strip {
    position: absolute;
    top: 11px;
    right: clamp(60px, 8.6vw, 116px);
    display: flex;
    align-items: center;
    gap: 6px;
    z-index: 15;
  }

  .tool-chip {
    width: 22px;
    height: 22px;
    padding: 0;
    border-radius: 5px;
    border: 1px solid rgba(255, 255, 255, 0.18);
    background: #2c2c2f;
    color: #f4f4f5;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.28);
    transition: background 120ms ease, transform 120ms ease;
  }

  .tool-chip svg {
    width: 13px;
    height: 13px;
  }

  .tool-chip:hover {
    background: #3d3d42;
    border-color: rgba(255, 255, 255, 0.4);
    transform: translateY(-1px);
  }

  .tool-chip.placeholder {
    color: rgba(244, 244, 245, 0.72);
  }

  /* Middle Section: Sharp mountain hero card */
  .hero-card {
    position: absolute;
    top: 40px;
    bottom: 26px;
    left: clamp(58px, 8.6vw, 116px);
    right: clamp(58px, 8.6vw, 116px);
    border-radius: 12px;
    overflow: hidden;
    background-size: cover;
    background-position: center 44%;
    box-shadow:
      0 18px 44px rgba(15, 23, 42, 0.24),
      0 0 0 1px rgba(255, 255, 255, 0.28);
    z-index: 5;
  }

  .search-shell {
    position: absolute;
    top: 14px;
    left: 50%;
    transform: translateX(-50%);
    width: min(352px, calc(100% - 40px));
    padding: 4px;
    border-radius: 12px;
    background: rgba(255, 255, 255, 0.22);
    backdrop-filter: blur(8px);
    border: 1px solid rgba(255, 255, 255, 0.3);
    box-shadow: 0 6px 20px rgba(15, 23, 42, 0.14);
  }

  .search-inner {
    position: relative;
    height: 40px;
    border-radius: 8px;
    background: rgba(138, 152, 168, 0.62);
    display: flex;
    align-items: center;
  }

  .search-input {
    width: 100%;
    height: 100%;
    padding: 0 40px 0 40px;
    border: none;
    background: transparent;
    color: #ffffff;
    font-size: 20px;
    font-weight: 400;
    letter-spacing: 0.01em;
    text-align: center;
    text-shadow: 0 1px 2px rgba(15, 23, 42, 0.22);
  }

  .search-input.has-value {
    font-size: 15px;
    text-align: left;
    padding-left: 14px;
  }

  .search-input::placeholder {
    color: rgba(255, 255, 255, 0.94);
    opacity: 1;
  }

  .search-input:focus {
    outline: none;
  }

  .search-icon-btn {
    position: absolute;
    right: 6px;
    width: 30px;
    height: 30px;
    padding: 0;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: #111827;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .search-icon-btn svg {
    width: 20px;
    height: 20px;
  }

  .search-icon-btn:hover {
    background: rgba(255, 255, 255, 0.18);
    border-color: transparent;
  }

  .module-dock {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: clamp(46px, 6.4vw, 88px);
    padding-top: 28px;
    pointer-events: none;
  }

  .tile-btn {
    pointer-events: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 7px;
    padding: 4px;
    border: none;
    background: transparent;
    color: #18212f;
    transition: transform 140ms ease;
  }

  .tile-btn:hover {
    background: transparent;
    border-color: transparent;
    transform: translateY(-2px);
  }

  .tile-box {
    width: 78px;
    height: 78px;
    border-radius: 16px;
    background: rgba(138, 148, 162, 0.56);
    backdrop-filter: blur(10px);
    border: 1px solid rgba(255, 255, 255, 0.34);
    box-shadow: 0 8px 22px rgba(15, 23, 42, 0.18);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: #111827;
    transition: background 140ms ease, border-color 140ms ease;
  }

  .tile-btn:hover .tile-box {
    background: rgba(150, 160, 174, 0.7);
    border-color: rgba(255, 255, 255, 0.58);
  }

  .tile-box svg {
    width: 38px;
    height: 38px;
  }

  .tile-label {
    font-size: 13px;
    font-weight: 500;
    color: #1f2937;
    text-shadow: 0 1px 6px rgba(255, 255, 255, 0.82);
  }

  /* Settings Overlay Drawer */
  .drawer-backdrop {
    position: absolute;
    inset: 0;
    border: none;
    border-radius: 0;
    background: rgba(15, 23, 42, 0.12);
    z-index: 25;
    cursor: default;
  }

  .drawer-backdrop:hover {
    background: rgba(15, 23, 42, 0.12);
    border-color: transparent;
  }

  .settings-drawer {
    position: absolute;
    top: 58px;
    right: 10px;
    bottom: 10px;
    width: min(328px, calc(100vw - 20px));
    background: #262628;
    color: #f4f4f5;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 6px;
    padding: 14px 16px 18px;
    box-shadow: -8px 14px 36px rgba(0, 0, 0, 0.52);
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 11px;
    z-index: 30;
  }

  .drawer-title-pill {
    align-self: flex-start;
    padding: 5px 18px;
    border-radius: 7px;
    background: #363639;
    font-size: 17px;
    font-weight: 500;
    letter-spacing: 0.01em;
    color: #f4f4f5;
    margin-bottom: 2px;
  }

  .setting-block {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .setting-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .setting-row.compact {
    margin-bottom: 4px;
  }

  .pill-with-action {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .setting-pill {
    display: inline-flex;
    align-items: center;
    padding: 5px 12px;
    border-radius: 7px;
    background: #363639;
    color: #f4f4f5;
    font-size: 15px;
    font-weight: 450;
    line-height: 1.25;
  }

  .setting-pill.small {
    font-size: 14px;
    padding: 4px 11px;
  }

  .setting-desc {
    margin: 0;
    padding-left: 2px;
    font-size: 10.5px;
    line-height: 1.38;
    color: rgba(244, 244, 245, 0.72);
  }

  .row-icon-btn {
    border: none;
    background: transparent;
    color: rgba(244, 244, 245, 0.85);
    padding: 3px 5px;
    border-radius: 5px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .row-icon-btn:hover,
  .row-icon-btn.active {
    background: #3e3e42;
    border-color: transparent;
    color: #ffffff;
  }

  .dots-btn {
    font-size: 12px;
    letter-spacing: 1px;
    line-height: 1;
  }

  .chevron-btn svg {
    width: 15px;
    height: 15px;
    transition: transform 140ms ease;
    transform: rotate(-90deg);
  }

  .chevron-btn.expanded svg {
    transform: rotate(0deg);
  }

  /* Pill Switch matching Dashboard Setting.png */
  .pill-switch {
    position: relative;
    width: 42px;
    height: 22px;
    padding: 2px;
    border-radius: 999px;
    border: none;
    background: #9a9aa0;
    display: inline-flex;
    align-items: center;
    flex-shrink: 0;
    transition: background 150ms ease;
  }

  .pill-switch:hover {
    background: #a8a8ae;
    border-color: transparent;
  }

  .pill-switch.on {
    background: #4ec95b;
  }

  .pill-switch.on:hover {
    background: #5ad467;
  }

  .pill-switch.disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .switch-knob {
    width: 18px;
    height: 18px;
    border-radius: 50%;
    background: #ffffff;
    color: #71717a;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transform: translateX(0);
    transition: transform 150ms ease, color 150ms ease;
    box-shadow: 0 1px 3px rgba(0, 0, 0, 0.25);
  }

  .pill-switch.on .switch-knob {
    transform: translateX(20px);
    color: #2f9e3c;
  }

  .switch-knob svg {
    width: 11px;
    height: 11px;
  }

  /* Tools ••• Submenu */
  .sub-panel {
    margin-top: 5px;
    margin-left: 6px;
    padding: 8px 10px;
    border-radius: 7px;
    background: #1f1f21;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .sub-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 12px;
  }

  .sub-row.dimmed,
  .dev-section.dimmed {
    opacity: 0.55;
  }

  .sub-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: #e4e4e7;
  }

  .soon-badge {
    font-size: 9px;
    padding: 1px 5px;
    border-radius: 4px;
    background: #333338;
    color: #a1a1aa;
    font-family: var(--font-mono);
  }

  /* Developer tools subsection */
  .dev-section {
    margin-top: 6px;
    margin-left: 6px;
    padding: 10px;
    border-radius: 7px;
    background: #1f1f21;
    border: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .dev-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .dev-field label {
    font-size: 11px;
    color: #a1a1aa;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .key-hint {
    font-family: var(--font-mono);
    font-size: 10px;
    color: #71717a;
  }

  .dev-field input,
  .dev-field select {
    width: 100%;
    padding: 5px 8px;
    font-size: 12px;
    border-radius: 5px;
    border: 1px solid #3f3f46;
    background: #18181b;
    color: #f4f4f5;
  }

  .dev-field input:focus,
  .dev-field select:focus {
    border-color: #71717a;
  }

  .ai-box {
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    padding-top: 9px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .ai-box-title {
    font-size: 11px;
    font-weight: 600;
    font-family: var(--font-mono);
    color: #d4d4d8;
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .key-row {
    display: flex;
    gap: 5px;
  }

  .key-row input {
    flex: 1;
    min-width: 0;
  }

  .dev-btn {
    padding: 5px 9px;
    font-size: 11px;
    border-radius: 5px;
    border: 1px solid #3f3f46;
    background: #323236;
    color: #f4f4f5;
    white-space: nowrap;
  }

  .dev-btn:hover:not(:disabled) {
    background: #424247;
    border-color: #71717a;
  }

  .dev-btn:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .dev-btn.ghost-btn {
    background: transparent;
  }

  .ai-actions {
    display: flex;
  }

  .test-btn {
    width: 100%;
    background: #f4f4f5;
    border-color: #f4f4f5;
    color: #18181b;
    font-weight: 600;
  }

  .test-btn:hover:not(:disabled) {
    background: #e4e4e7;
    border-color: #e4e4e7;
    color: #09090b;
  }

  .ai-msg {
    margin: 0;
    font-size: 11px;
    font-family: var(--font-mono);
    color: #a1a1aa;
    word-break: break-word;
  }

  .ai-err {
    color: #fca5a5;
  }

  .model-pills {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
  }

  .model-pill {
    padding: 2px 7px;
    font-size: 10.5px;
    font-family: var(--font-mono);
    border-radius: 4px;
    border: 1px solid #3f3f46;
    background: #18181b;
    color: #d4d4d8;
  }

  .model-pill.selected {
    background: #f4f4f5;
    border-color: #f4f4f5;
    color: #18181b;
  }
</style>
