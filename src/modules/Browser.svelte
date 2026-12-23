<script lang="ts">
  import { onDestroy, onMount } from "svelte";
  import {
    aiBrowserSummarize,
    aiSendSummaryToWork,
    browserAction,
    browserClearCookies,
    browserClearHistory,
    browserCloseTab,
    browserGetState,
    browserHibernateTab,
    browserListHistory,
    browserNavigate,
    browserOpenTab,
    browserReaderOutline,
    browserReaderReadSection,
    browserReaderSendToWork,
    browserReopenClosedTab,
    browserRestorePopout,
    browserSetBounds,
    browserSwitchTab,
    onBrowserDownloadStarted,
    onBrowserShortcut,
    onBrowserStateChanged,
    type BrowserShortcut,
  } from "../lib/api";
  import { shell } from "../lib/stores/shell.svelte";
  import type {
    AiSummarizeOutput,
    BrowserBounds,
    BrowserStateSnapshot,
    BrowserTabInfo,
    DownloadNotice,
    HistoryEntry,
    PageSection,
    ReaderOutlineResponse,
  } from "../lib/types";

  let tabs = $state<BrowserTabInfo[]>([]);
  let activeTabId = $state<number | null>(null);
  let blockedCount = $state(0);
  let omniboxValue = $state("");
  let omniboxFocused = $state(false);
  let showHistory = $state(false);
  let showReader = $state(false);
  let readerLoading = $state(false);
  let readerOutline = $state<ReaderOutlineResponse | null>(null);
  let readerSection = $state<PageSection | null>(null);
  let readerNotice = $state<string | null>(null);
  let aiSummarizing = $state(false);
  let aiSummary = $state<AiSummarizeOutput | null>(null);
  let historyItems = $state<HistoryEntry[]>([]);
  let privacyNotice = $state<string | null>(null);
  let confirmClearHistory = $state(false);
  let confirmClearCookies = $state(false);
  let downloadToasts = $state<DownloadNotice[]>([]);
  let localError = $state<string | null>(null);

  let hostEl: HTMLDivElement | undefined;
  let omniboxEl: HTMLInputElement | undefined;
  let unlistenState: (() => void) | null = null;
  let unlistenDownload: (() => void) | null = null;
  let unlistenShortcut: (() => void) | null = null;
  let resizeObserver: ResizeObserver | null = null;
  let confirmTimer: ReturnType<typeof setTimeout> | null = null;
  let disposed = false;
  let readerScanSeq = 0;

  const activeTab = $derived(tabs.find((t) => t.id === activeTabId) ?? null);
  const canBookmarkActive = $derived(
    activeTab !== null && /^https?:\/\//i.test(activeTab.url),
  );

  function readBounds(): BrowserBounds {
    if (!hostEl) {
      return { x: 0, y: 114, width: 1000, height: 640 };
    }
    const r = hostEl.getBoundingClientRect();
    return {
      x: Math.round(r.left),
      y: Math.round(r.top),
      width: Math.max(1, Math.round(r.width)),
      height: Math.max(1, Math.round(r.height)),
    };
  }

  function applySnapshot(snapshot: BrowserStateSnapshot) {
    tabs = snapshot.tabs;
    activeTabId = snapshot.active_tab_id;
    blockedCount = snapshot.blocked_count;
    const current = snapshot.tabs.find((t) => t.id === snapshot.active_tab_id);
    if (!omniboxFocused) {
      omniboxValue = current && current.url !== "about:blank" ? current.url : "";
    }
  }

  async function runSafely(task: () => Promise<void>): Promise<void> {
    const hadError = localError !== null;
    try {
      localError = null;
      await task();
      if (hadError) {
        requestAnimationFrame(() => void syncBounds());
      }
    } catch (err) {
      localError = String(err);
      requestAnimationFrame(() => void syncBounds());
    }
  }

  async function syncBounds() {
    if (tabs.length === 0) return;
    await runSafely(async () => {
      await browserSetBounds(readBounds());
    });
  }

  function resetReaderState(changedNotice = false) {
    readerScanSeq += 1;
    readerLoading = false;
    readerOutline = null;
    readerSection = null;
    aiSummarizing = false;
    aiSummary = null;
    readerNotice =
      changedNotice && showReader ? "Page changed — click Scan to refresh." : null;
  }

  async function handleOpenNewTab(initialInput = "") {
    resetReaderState(true);
    await runSafely(async () => {
      const snap = await browserOpenTab(initialInput, readBounds());
      applySnapshot(snap);
    });
    if (!initialInput.trim()) {
      requestAnimationFrame(() => {
        omniboxEl?.focus();
        omniboxEl?.select();
      });
    }
  }

  async function handleOmniboxSubmit(e: SubmitEvent) {
    e.preventDefault();
    const input = omniboxValue.trim();
    if (!input) return;
    omniboxFocused = false;
    resetReaderState(true);
    if (activeTabId === null) {
      await handleOpenNewTab(input);
      return;
    }
    const id = activeTabId;
    await runSafely(async () => {
      const snap = await browserNavigate(id, input);
      applySnapshot(snap);
    });
  }

  async function handleSwitchTab(tabId: number) {
    if (tabId !== activeTabId) {
      resetReaderState(true);
    }
    await runSafely(async () => {
      const snap = await browserSwitchTab(tabId);
      applySnapshot(snap);
    });
  }

  async function handleCloseTab(e: MouseEvent, tabId: number) {
    e.stopPropagation();
    if (tabId === activeTabId) {
      resetReaderState(true);
    }
    await runSafely(async () => {
      const snap = await browserCloseTab(tabId);
      applySnapshot(snap);
    });
  }

  async function handleHibernateTab(e: MouseEvent, tabId: number) {
    e.stopPropagation();
    await runSafely(async () => {
      const snap = await browserHibernateTab(tabId);
      applySnapshot(snap);
    });
  }

  async function handleNavAction(action: "back" | "forward" | "reload" | "stop") {
    const tab = activeTab;
    if (!tab) return;
    if (tab.hibernated) {
      if (action === "reload" && tab.url !== "about:blank") {
        await handleSwitchTab(tab.id);
      }
      return;
    }
    const id = tab.id;
    await runSafely(async () => {
      await browserAction(id, action);
    });
  }

  async function handleBookmarkCurrent() {
    if (!activeTab || !/^https?:\/\//i.test(activeTab.url)) return;
    await shell.addBookmark(activeTab.url, activeTab.title, "Browser");
  }

  function resetPrivacyConfirm() {
    confirmClearHistory = false;
    confirmClearCookies = false;
    if (confirmTimer !== null) {
      clearTimeout(confirmTimer);
      confirmTimer = null;
    }
  }

  function armPrivacyConfirm(kind: "history" | "cookies") {
    resetPrivacyConfirm();
    if (kind === "history") {
      confirmClearHistory = true;
    } else {
      confirmClearCookies = true;
    }
    confirmTimer = setTimeout(() => {
      resetPrivacyConfirm();
    }, 4000);
  }

  async function toggleHistory() {
    showHistory = !showHistory;
    if (showHistory) {
      showReader = false;
    }
    resetPrivacyConfirm();
    privacyNotice = null;
    if (showHistory) {
      await runSafely(async () => {
        historyItems = await browserListHistory(50);
      });
    }
    requestAnimationFrame(() => void syncBounds());
  }

  async function scanActivePage() {
    const tab = activeTab;
    if (!tab || tab.hibernated) return;
    const id = tab.id;
    const seq = ++readerScanSeq;
    readerLoading = true;
    readerNotice = null;
    readerSection = null;
    aiSummary = null;
    await runSafely(async () => {
      const outline = await browserReaderOutline(id);
      if (disposed || seq !== readerScanSeq || activeTabId !== id) return;
      readerOutline = outline;
    });
    if (!disposed && seq === readerScanSeq) {
      readerLoading = false;
    }
  }

  async function toggleReader() {
    showReader = !showReader;
    if (showReader) {
      showHistory = false;
      requestAnimationFrame(() => void syncBounds());
      await scanActivePage();
    } else {
      readerSection = null;
      readerNotice = null;
      requestAnimationFrame(() => void syncBounds());
    }
  }

  async function openReaderSection(sectionId: number) {
    readerNotice = null;
    aiSummary = null;
    await runSafely(async () => {
      readerSection = await browserReaderReadSection(sectionId);
    });
  }

  async function summarizeWithAi(sectionId: number | null) {
    if (aiSummarizing) return;
    aiSummarizing = true;
    readerNotice = null;
    await runSafely(async () => {
      const res = await aiBrowserSummarize(sectionId);
      if (!disposed) {
        aiSummary = res;
      }
    });
    if (!disposed) {
      aiSummarizing = false;
    }
  }

  async function copyAiSummary() {
    if (!aiSummary) return;
    await runSafely(async () => {
      await navigator.clipboard.writeText(aiSummary!.summary);
      readerNotice = "Copied AI summary.";
    });
  }

  async function sendAiSummaryToWork() {
    if (!aiSummary) return;
    const { title, source_url, summary } = aiSummary;
    await runSafely(async () => {
      await aiSendSummaryToWork(title, source_url, summary);
      readerNotice = "AI summary queued for .work board!";
    });
  }

  async function copyReaderSection() {
    if (!readerSection) return;
    await runSafely(async () => {
      await navigator.clipboard.writeText(`${readerSection!.heading}\n\n${readerSection!.body}`);
      readerNotice = "Copied section text.";
    });
  }

  async function sendReaderSectionToWork() {
    if (!readerSection) return;
    const id = readerSection.id;
    await runSafely(async () => {
      const note = await browserReaderSendToWork(id);
      if (navigator.clipboard) {
        await navigator.clipboard.writeText(note.content).catch(() => {});
      }
      readerNotice = "Queued for .work board (also copied).";
    });
  }

  async function handleClearHistory() {
    if (!confirmClearHistory) {
      armPrivacyConfirm("history");
      return;
    }
    resetPrivacyConfirm();
    await runSafely(async () => {
      const removed = await browserClearHistory();
      historyItems = [];
      privacyNotice = `Cleared ${removed} history entries.`;
    });
  }

  async function handleClearCookies() {
    if (!confirmClearCookies) {
      armPrivacyConfirm("cookies");
      return;
    }
    resetPrivacyConfirm();
    await runSafely(async () => {
      await browserClearCookies();
      privacyNotice = "All WebView2 cookies cleared.";
    });
  }

  async function openHistoryUrl(url: string) {
    resetReaderState(true);
    if (activeTabId === null) {
      await handleOpenNewTab(url);
    } else {
      const id = activeTabId;
      await runSafely(async () => {
        const snap = await browserNavigate(id, url);
        applySnapshot(snap);
      });
    }
  }

  function toggleStudyFocus() {
    void shell.updateSettings({
      ...shell.settings,
      study_focus_enabled: !shell.settings.study_focus_enabled,
    });
  }

  function upsertDownloadToast(notice: DownloadNotice) {
    const idx = downloadToasts.findIndex((t) => t.id === notice.id);
    if (idx >= 0) {
      downloadToasts = downloadToasts.map((t, i) => (i === idx ? notice : t));
    } else {
      downloadToasts = [...downloadToasts, notice].slice(-4);
    }
  }

  function dismissDownloadToast(id: number) {
    downloadToasts = downloadToasts.filter((t) => t.id !== id);
    requestAnimationFrame(() => {
      if (!disposed) void syncBounds();
    });
  }

  async function openDownloadedPdfInNote(notice: DownloadNotice) {
    downloadToasts = downloadToasts.filter((t) => t.id !== notice.id);
    await shell.recordRecentFile(notice.file_path, notice.file_name, "note");
    await shell.openFileInNoteWork(notice.file_path);
  }

  async function handleReopenClosedTab() {
    resetReaderState(true);
    await runSafely(async () => {
      const snap = await browserReopenClosedTab(readBounds());
      applySnapshot(snap);
    });
  }

  function cycleTab(delta: number) {
    if (tabs.length <= 1 || activeTabId === null) return;
    const idx = tabs.findIndex((t) => t.id === activeTabId);
    if (idx === -1) return;
    const nextIdx = (idx + delta + tabs.length) % tabs.length;
    void handleSwitchTab(tabs[nextIdx].id);
  }

  function jumpToTabIndex(index: number) {
    if (tabs.length === 0) return;
    const clamped = index < 0 ? tabs.length - 1 : Math.min(index, tabs.length - 1);
    void handleSwitchTab(tabs[clamped].id);
  }

  function handleShortcut(action: BrowserShortcut) {
    if (action === "new_tab") {
      void handleOpenNewTab("");
    } else if (action === "close_tab") {
      if (activeTabId !== null) {
        const id = activeTabId;
        resetReaderState(true);
        void runSafely(async () => {
          const snap = await browserCloseTab(id);
          applySnapshot(snap);
        });
      }
    } else if (action === "reopen_tab") {
      void handleReopenClosedTab();
    } else if (action === "focus_omnibox") {
      omniboxEl?.focus();
      omniboxEl?.select();
      requestAnimationFrame(() => {
        if (!disposed) {
          omniboxEl?.focus();
          omniboxEl?.select();
        }
      });
    } else if (action === "reload") {
      void handleNavAction("reload");
    } else if (action === "back") {
      void handleNavAction("back");
    } else if (action === "forward") {
      void handleNavAction("forward");
    } else if (action === "next_tab") {
      cycleTab(1);
    } else if (action === "prev_tab") {
      cycleTab(-1);
    } else if (action === "tab_last") {
      jumpToTabIndex(-1);
    } else if (action === "toggle_calc") {
      void shell.toggleCalculator();
    } else if (action.startsWith("tab_")) {
      const num = Number(action.slice(4));
      if (Number.isInteger(num) && num >= 1) {
        jumpToTabIndex(num - 1);
      }
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.metaKey) return;
    // Ignore auto-repeat for tab/nav actions to prevent accidental tab storms; allow Ctrl+Tab cycling.
    if (e.repeat && e.code !== "Tab") return;

    if (!e.ctrlKey && !e.altKey && !e.shiftKey && e.code === "F5") {
      e.preventDefault();
      handleShortcut("reload");
      return;
    }
    if (e.altKey && !e.ctrlKey && !e.shiftKey) {
      if (e.code === "ArrowLeft") {
        e.preventDefault();
        handleShortcut("back");
      } else if (e.code === "ArrowRight") {
        e.preventDefault();
        handleShortcut("forward");
      }
      return;
    }
    if (!e.ctrlKey || e.altKey) return;

    // Match physical key `e.code` so shortcuts work on Thai and other non-Latin keyboard layouts.
    if (e.code === "KeyT" && !e.shiftKey) {
      e.preventDefault();
      handleShortcut("new_tab");
    } else if (e.code === "KeyT" && e.shiftKey) {
      e.preventDefault();
      handleShortcut("reopen_tab");
    } else if (e.code === "KeyW" && !e.shiftKey) {
      e.preventDefault();
      handleShortcut("close_tab");
    } else if (e.code === "KeyL" && !e.shiftKey) {
      e.preventDefault();
      handleShortcut("focus_omnibox");
    } else if (e.code === "KeyR" && !e.shiftKey) {
      e.preventDefault();
      handleShortcut("reload");
    } else if (e.code === "Tab") {
      e.preventDefault();
      handleShortcut(e.shiftKey ? "prev_tab" : "next_tab");
    } else if (!e.shiftKey && e.code >= "Digit1" && e.code <= "Digit8") {
      e.preventDefault();
      handleShortcut(`tab_${e.code.slice(5)}` as BrowserShortcut);
    } else if (!e.shiftKey && e.code === "Digit9") {
      e.preventDefault();
      handleShortcut("tab_last");
    }
  }

  function handleWindowResize() {
    void syncBounds();
  }

  onMount(async () => {
    disposed = false;
    window.addEventListener("resize", handleWindowResize);
    window.addEventListener("keydown", handleWindowKeydown);
    await runSafely(async () => {
      const offState = await onBrowserStateChanged((snap) => {
        if (!disposed) applySnapshot(snap);
      });
      if (disposed) {
        offState();
        return;
      }
      unlistenState = offState;

      const offDownload = await onBrowserDownloadStarted((notice) => {
        if (disposed) return;
        upsertDownloadToast(notice);
        requestAnimationFrame(() => {
          if (!disposed) void syncBounds();
        });
      });
      if (disposed) {
        offDownload();
        return;
      }
      unlistenDownload = offDownload;

      const offShortcut = await onBrowserShortcut((action) => {
        if (!disposed) handleShortcut(action);
      });
      if (disposed) {
        offShortcut();
        return;
      }
      unlistenShortcut = offShortcut;

      const existing = shell.isPopout
        ? await browserRestorePopout(readBounds())
        : await browserGetState();
      if (disposed) return;
      applySnapshot(existing);
      if (existing.tabs.length > 0) {
        requestAnimationFrame(() => {
          if (!disposed) void syncBounds();
        });
      }

      if (shell.pendingBrowserUrl) {
        const url = shell.pendingBrowserUrl;
        shell.pendingBrowserUrl = null;
        const snap = await browserOpenTab(url, readBounds());
        if (disposed) return;
        applySnapshot(snap);
      }
    });

    if (!disposed && hostEl) {
      resizeObserver = new ResizeObserver(() => {
        if (!disposed) void syncBounds();
      });
      resizeObserver.observe(hostEl);
    }
  });

  onDestroy(() => {
    disposed = true;
    resetPrivacyConfirm();
    window.removeEventListener("resize", handleWindowResize);
    window.removeEventListener("keydown", handleWindowKeydown);
    resizeObserver?.disconnect();
    resizeObserver = null;
    unlistenState?.();
    unlistenState = null;
    unlistenDownload?.();
    unlistenDownload = null;
    unlistenShortcut?.();
    unlistenShortcut = null;
  });
</script>

<div class="browser-root">
  <div class="tab-bar">
    <div class="tabs">
      {#each tabs as tab (tab.id)}
        <div
          class={["tab", tab.id === activeTabId && "active", tab.hibernated && "hibernated"]}
          role="button"
          tabindex="0"
          onclick={() => handleSwitchTab(tab.id)}
          onkeydown={(e) => e.key === "Enter" && handleSwitchTab(tab.id)}
        >
          <span class="tab-title">
            {#if tab.is_playing_audio}[♪] {/if}{#if tab.hibernated && tab.url !== "about:blank"}[Z] {/if}{tab.is_loading ? "... " : ""}{tab.title || tab.url}
          </span>
          {#if tab.id !== activeTabId && !tab.hibernated}
            <button
              class="mini-btn"
              title="Hibernate tab to free RAM"
              onclick={(e) => handleHibernateTab(e, tab.id)}
            >
              z
            </button>
          {/if}
          <button
            class="mini-btn"
            title="Close tab"
            onclick={(e) => handleCloseTab(e, tab.id)}
          >
            x
          </button>
        </div>
      {/each}
    </div>
    <button class="new-tab-btn" title="New tab" onclick={() => handleOpenNewTab()}>+</button>
  </div>

  <div class="nav-bar">
    <button
      title="Back"
      disabled={!activeTab || activeTab.hibernated}
      onclick={() => handleNavAction("back")}
    >
      &lt;
    </button>
    <button
      title="Forward"
      disabled={!activeTab || activeTab.hibernated}
      onclick={() => handleNavAction("forward")}
    >
      &gt;
    </button>
    {#if activeTab?.is_loading}
      <button title="Stop" onclick={() => handleNavAction("stop")}>X</button>
    {:else}
      <button
        title="Reload"
        disabled={!activeTab || activeTab.hibernated}
        onclick={() => handleNavAction("reload")}
      >
        R
      </button>
    {/if}

    <form class="omnibox-form" onsubmit={handleOmniboxSubmit}>
      <input
        class="omnibox"
        bind:this={omniboxEl}
        bind:value={omniboxValue}
        placeholder="Enter URL or search query... (Ctrl+L)"
        onfocus={() => (omniboxFocused = true)}
        onblur={() => (omniboxFocused = false)}
      />
    </form>

    <button title="Bookmark page" disabled={!canBookmarkActive} onclick={handleBookmarkCurrent}>*</button>
    <button
      title="Web Reader (outline_page / read_sec)"
      disabled={!activeTab || activeTab.hibernated}
      onclick={toggleReader}
    >
      {showReader ? "Read [x]" : "Read"}
    </button>
    <button title="Toggle history" onclick={toggleHistory}>
      {showHistory ? "Hist [x]" : "Hist"}
    </button>
    <span class="blocked-pill" title="Requests blocked (Adblock + Phishing + Study Focus)">
      Blk: {blockedCount}
    </span>

    {#if shell.settings.study_focus_enabled}
      <button
        class="focus-badge"
        title="Study Focus Mode is active (click to disable)"
        onclick={toggleStudyFocus}
      >
        Focus ON
      </button>
    {/if}
  </div>

  {#if localError}
    <div class="err-line">
      <span>{localError}</span>
      <button class="ghost" onclick={() => (localError = null)}>x</button>
    </div>
  {/if}

  <div class="browser-body">
    <div class="webview-host" bind:this={hostEl}>
      {#if tabs.length === 0}
        <div class="empty-state">
          <p>No active tab (0 WebView2 instances in RAM).</p>
          <p class="muted">Type a URL or search query above, or press Ctrl+T / click +.</p>
          <button class="primary" onclick={() => handleOpenNewTab("")}>New Blank Tab</button>
        </div>
      {:else if activeTab?.url === "about:blank"}
        <div class="empty-state">
          <p><strong>New Tab</strong> (local blank — 0 WebView2 instances in RAM)</p>
          <p class="muted">Type a URL or search query above and press Enter.</p>
          {#if shell.bookmarks.length > 0}
            <div class="quick-bookmarks">
              {#each shell.bookmarks.slice(0, 8) as bm (bm.id)}
                <button onclick={() => openHistoryUrl(bm.url)}>{bm.title}</button>
              {/each}
            </div>
          {/if}
        </div>
      {:else if activeTab?.hibernated}
        <div class="empty-state">
          <p>Tab hibernated (URL kept, 0 WebView2 rendering in RAM).</p>
          <p class="muted">{activeTab.url}</p>
          <button class="primary" onclick={() => handleSwitchTab(activeTab.id)}>
            Resume Tab
          </button>
        </div>
      {/if}
    </div>

    {#if showReader}
      <aside class="reader-panel">
        <div class="history-header">
          <strong>Web Reader</strong>
          <div class="reader-head-actions">
            <button onclick={scanActivePage} disabled={readerLoading || !activeTab}>
              {readerLoading ? "..." : "Scan"}
            </button>
            <button class="ghost" onclick={toggleReader}>x</button>
          </div>
        </div>

        {#if readerNotice}
          <p class="muted">{readerNotice}</p>
        {/if}

        {#if readerLoading}
          <p class="muted">Extracting live DOM...</p>
        {:else if readerSection}
          <div class="reader-controls">
            <button onclick={() => { readerSection = null; aiSummary = null; }}>&lt;- Outline</button>
            <button onclick={copyReaderSection}>Copy</button>
            <button
              disabled={aiSummarizing}
              onclick={() => summarizeWithAi(readerSection!.id)}
              title="Summarize this section with AI"
            >
              {aiSummarizing ? "AI..." : "Summarize AI"}
            </button>
            <button class="primary" onclick={sendReaderSectionToWork}>Send to Work</button>
          </div>
          {#if aiSummary}
            <div class="ai-summary-card">
              <div class="ai-summary-head">
                <strong>AI Summary ({aiSummary.provider} · {aiSummary.model})</strong>
                <div class="ai-summary-actions">
                  <button onclick={copyAiSummary}>Copy</button>
                  <button class="primary" onclick={sendAiSummaryToWork}>To Work</button>
                  <button class="ghost" onclick={() => (aiSummary = null)}>x</button>
                </div>
              </div>
              <div class="ai-summary-body">{aiSummary.summary}</div>
            </div>
          {/if}
          <h3 class="sec-heading">{readerSection.heading}</h3>
          <div class="sec-body">{readerSection.body || "(No body text in this section)"}</div>
        {:else if readerOutline}
          <div class="reader-meta">
            <strong>{readerOutline.title}</strong>
            <div class="reader-meta-row">
              <small>{readerOutline.sections.length} sections</small>
              {#if readerOutline.sections.length > 0}
                <button
                  class="primary"
                  disabled={aiSummarizing}
                  onclick={() => summarizeWithAi(null)}
                >
                  {aiSummarizing ? "Summarizing..." : "Summarize Page with AI"}
                </button>
              {/if}
            </div>
          </div>
          {#if aiSummary}
            <div class="ai-summary-card">
              <div class="ai-summary-head">
                <strong>AI Summary ({aiSummary.provider} · {aiSummary.model})</strong>
                <div class="ai-summary-actions">
                  <button onclick={copyAiSummary}>Copy</button>
                  <button class="primary" onclick={sendAiSummaryToWork}>To Work</button>
                  <button class="ghost" onclick={() => (aiSummary = null)}>x</button>
                </div>
              </div>
              <div class="ai-summary-body">{aiSummary.summary}</div>
            </div>
          {/if}
          {#if readerOutline.sections.length === 0}
            <p class="muted">No readable sections found on this page.</p>
          {:else}
            <ul class="outline-list">
              {#each readerOutline.sections as sec (sec.id)}
                <li>
                  <button
                    class="outline-item ghost"
                    style={`padding-left: ${6 + Math.min(sec.level, 4) * 10}px`}
                    onclick={() => openReaderSection(sec.id)}
                  >
                    <span>{sec.heading}</span>
                    <small>{sec.char_count} chars — {sec.preview}</small>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        {:else}
          <p class="muted">Click Scan to outline the active page.</p>
        {/if}
      </aside>
    {/if}

    {#if showHistory}
      <aside class="history-panel">
        <div class="history-header">
          <strong>History &amp; Data</strong>
          <button class="ghost" onclick={toggleHistory}>x</button>
        </div>
        <div class="privacy-actions">
          <button
            class={[confirmClearHistory && "primary"]}
            onclick={handleClearHistory}
          >
            {confirmClearHistory ? "Sure?" : "Clear History"}
          </button>
          <button
            class={[confirmClearCookies && "primary"]}
            onclick={handleClearCookies}
          >
            {confirmClearCookies ? "Sure?" : "Clear Cookies"}
          </button>
        </div>
        {#if privacyNotice}
          <p class="muted">{privacyNotice}</p>
        {/if}
        {#if historyItems.length === 0}
          <p class="muted">No history yet.</p>
        {:else}
          <ul>
            {#each historyItems as item (item.id)}
              <li>
                <button class="hist-item ghost" onclick={() => openHistoryUrl(item.url)}>
                  <span>{item.title}</span>
                  <small>{item.url}</small>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </aside>
    {/if}
  </div>

  {#if downloadToasts.length > 0}
    <div class="download-stack">
      {#each downloadToasts as toast (toast.id)}
        <div class="download-toast">
          <span class="download-name" title={toast.file_path}>
            {#if toast.state === "completed"}
              Downloaded: {toast.file_name}
            {:else if toast.state === "interrupted"}
              Download failed: {toast.file_name}
            {:else}
              Downloading: {toast.file_name}...
            {/if}
          </span>
          <div class="download-actions">
            {#if toast.is_pdf && toast.state === "completed"}
              <button class="primary" onclick={() => openDownloadedPdfInNote(toast)}>
                Open in Note
              </button>
            {/if}
            <button onclick={() => dismissDownloadToast(toast.id)}>x</button>
          </div>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .browser-root {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
  }

  .tab-bar {
    height: 34px;
    padding: 0 8px;
    border-bottom: 1px solid var(--border);
    background: var(--bg);
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .tabs {
    display: flex;
    align-items: center;
    gap: 4px;
    overflow-x: auto;
    flex: 1;
    min-width: 0;
  }

  .tab {
    display: flex;
    align-items: center;
    gap: 6px;
    max-width: 220px;
    height: 26px;
    padding: 0 6px 0 8px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-elevated);
    color: var(--text-muted);
    cursor: pointer;
    flex-shrink: 0;
  }

  .tab.active {
    background: var(--text);
    color: var(--bg);
    border-color: var(--text);
  }

  .tab.hibernated {
    border-style: dashed;
  }

  .tab-title {
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mini-btn {
    padding: 0 4px;
    height: 18px;
    line-height: 1;
    font-size: 11px;
    font-family: var(--font-mono);
    background: transparent;
    border-color: transparent;
    color: inherit;
  }

  .mini-btn:hover {
    border-color: currentColor;
    background: transparent;
  }

  .new-tab-btn {
    padding: 2px 8px;
    height: 26px;
    font-family: var(--font-mono);
  }

  .nav-bar {
    height: 40px;
    padding: 0 8px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-elevated);
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .nav-bar button {
    padding: 4px 8px;
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .nav-bar button:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .omnibox-form {
    flex: 1;
    display: flex;
    min-width: 0;
  }

  .omnibox {
    width: 100%;
    padding: 4px 8px;
    font-size: 13px;
  }

  .focus-badge {
    background: var(--text);
    color: var(--bg);
    border-color: var(--text);
    font-weight: 700;
  }

  .blocked-pill {
    font-size: 11px;
    font-family: var(--font-mono);
    color: var(--text-muted);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 3px 6px;
    white-space: nowrap;
  }

  .download-stack {
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
  }

  .download-toast {
    height: 36px;
    padding: 0 10px;
    border-top: 1px solid var(--border-strong);
    background: var(--bg-elevated);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-shrink: 0;
  }

  .download-name {
    font-size: 12px;
    font-family: var(--font-mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .download-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .download-actions button {
    padding: 3px 8px;
    font-size: 12px;
  }

  .err-line {
    padding: 4px 10px;
    background: var(--text);
    color: var(--bg);
    font-size: 12px;
    display: flex;
    justify-content: space-between;
    align-items: center;
  }

  .browser-body {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .webview-host {
    flex: 1;
    min-width: 0;
    height: 100%;
    position: relative;
    background: var(--bg);
  }

  .empty-state {
    padding: 32px 24px;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
  }

  .empty-state p {
    margin: 0;
  }

  .quick-bookmarks {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 8px;
  }

  .quick-bookmarks button {
    font-size: 12px;
    padding: 4px 8px;
  }

  .muted {
    color: var(--text-muted);
    font-size: 13px;
  }

  .history-panel,
  .reader-panel {
    width: 300px;
    border-left: 1px solid var(--border);
    background: var(--bg-elevated);
    display: flex;
    flex-direction: column;
    padding: 10px;
    overflow-y: auto;
    flex-shrink: 0;
  }

  .reader-panel {
    width: 340px;
  }

  .reader-head-actions,
  .reader-controls {
    display: flex;
    gap: 6px;
    align-items: center;
  }

  .reader-controls {
    margin-bottom: 10px;
  }

  .reader-controls button,
  .reader-head-actions button {
    font-size: 12px;
    padding: 3px 8px;
  }

  .reader-meta {
    display: flex;
    flex-direction: column;
    margin-bottom: 8px;
    padding-bottom: 6px;
    border-bottom: 1px solid var(--border);
  }

  .reader-meta small {
    color: var(--text-muted);
    font-size: 11px;
  }

  .outline-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .outline-item {
    width: 100%;
    text-align: left;
    display: flex;
    flex-direction: column;
    padding: 5px 6px;
  }

  .outline-item span,
  .outline-item small {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .outline-item small {
    color: var(--text-muted);
    font-size: 11px;
  }

  .sec-heading {
    margin: 0 0 8px 0;
    font-size: 15px;
  }

  .sec-body {
    white-space: pre-wrap;
    font-size: 13px;
    line-height: 1.55;
    user-select: text;
  }

  .history-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 8px;
  }

  .privacy-actions {
    display: flex;
    gap: 6px;
    margin-bottom: 8px;
  }

  .privacy-actions button {
    flex: 1;
    font-size: 12px;
    padding: 4px 6px;
  }

  .history-panel ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .hist-item {
    width: 100%;
    text-align: left;
    display: flex;
    flex-direction: column;
    padding: 5px 6px;
  }

  .hist-item span,
  .hist-item small {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hist-item small {
    color: var(--text-muted);
    font-size: 11px;
  }

  .reader-meta-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 4px;
  }

  .reader-meta-row button {
    font-size: 11px;
    padding: 3px 7px;
  }

  .ai-summary-card {
    margin: 8px 0 10px;
    padding: 8px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    background: var(--bg);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .ai-summary-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-size: 11px;
    font-family: var(--font-mono);
  }

  .ai-summary-actions {
    display: flex;
    gap: 4px;
  }

  .ai-summary-actions button {
    font-size: 10px;
    padding: 2px 6px;
  }

  .ai-summary-body {
    white-space: pre-wrap;
    font-size: 12px;
    line-height: 1.5;
    user-select: text;
  }
</style>
