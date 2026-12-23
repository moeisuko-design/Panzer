<script lang="ts">
  import {
    p2pHostRoom,
    p2pJoinRoom,
    p2pKickPeer,
    p2pLeaveRoom,
    p2pRespondJoinRequest,
    p2pSendChat,
    p2pSetApprovalMode,
    p2pSetLocalMute,
    p2pSetPeerMuted,
    p2pSetPeerRole,
    p2pSetRoomLocked,
  } from "../lib/api";
  import type {
    JoinApprovalMode,
    P2pRoomSnapshot,
    PermissionTier,
    RoomDocKind,
  } from "../lib/types";

  const NAME_STORAGE_KEY = "meitnerium_p2p_display_name";

  function loadInitialName(): string {
    try {
      const saved = localStorage.getItem(NAME_STORAGE_KEY);
      if (saved && saved.trim()) return saved.trim().slice(0, 40);
    } catch {
      // ignore storage errors
    }
    return "Student";
  }

  function saveDisplayName(name: string) {
    try {
      const trimmed = name.trim().slice(0, 40);
      if (trimmed) localStorage.setItem(NAME_STORAGE_KEY, trimmed);
    } catch {
      // ignore storage errors
    }
  }

  function roleLabel(role: PermissionTier | null): string {
    switch (role) {
      case "host":
        return "Host";
      case "co_editor":
        return "Co-Editor";
      case "view_only":
        return "Read-Only";
      default:
        return "Guest";
    }
  }

  function roleHint(role: PermissionTier): string {
    return role === "view_only"
      ? "Read-only live view + Room Chat"
      : "Full collaborative editing (cannot lock/mute/kick)";
  }

  function formatTime(ms: number): string {
    if (!ms) return "";
    const d = new Date(ms);
    const hh = String(d.getHours()).padStart(2, "0");
    const mm = String(d.getMinutes()).padStart(2, "0");
    return `${hh}:${mm}`;
  }

  let {
    docKind,
    room,
    hasUnsavedChanges = false,
    onClose,
    onNotice,
  }: {
    docKind: RoomDocKind;
    room: P2pRoomSnapshot;
    hasUnsavedChanges?: boolean;
    onClose: () => void;
    onNotice?: (msg: string) => void;
  } = $props();

  let setupTab = $state<"host" | "join">("host");
  let displayName = $state(loadInitialName());
  let defaultRole = $state<PermissionTier>("co_editor");
  let approvalMode = $state<JoinApprovalMode>("open");
  let hostPasscode = $state("");
  let ticketInput = $state("");
  let joinPasscode = $state("");
  let chatDraft = $state("");
  let busyLabel = $state<string | null>(null);
  let errorMsg = $state<string | null>(null);
  let copiedTicket = $state(false);
  let confirmKickPeerId = $state<string | null>(null);
  let chatFeedEl = $state<HTMLDivElement | undefined>(undefined);

  const isHost = $derived(room.active && room.my_role === "host");

  $effect(() => {
    const count = room.chat_messages.length;
    if (count > 0 && chatFeedEl) {
      chatFeedEl.scrollTop = chatFeedEl.scrollHeight;
    }
  });

  async function runBusy(label: string, fn: () => Promise<void>) {
    if (busyLabel) return;
    errorMsg = null;
    busyLabel = label;
    try {
      await fn();
    } catch (err) {
      errorMsg = String(err);
    } finally {
      busyLabel = null;
    }
  }

  async function handleHost() {
    const name = displayName.trim() || "Host";
    saveDisplayName(name);
    await runBusy("Starting iroh P2P room...", async () => {
      await p2pHostRoom(docKind, name, hostPasscode.trim() || null, defaultRole, approvalMode);
      hostPasscode = "";
      onNotice?.("Note Friend room live");
    });
  }

  async function handleJoin() {
    const ticket = ticketInput.trim();
    if (!ticket) {
      errorMsg = "Paste a Room Ticket (mtroom1:...) first.";
      return;
    }
    if (
      hasUnsavedChanges &&
      !window.confirm(
        "You have unsaved changes in your local Workspace. Joining a room will replace the shared document and discard unsaved local edits. Continue?",
      )
    ) {
      return;
    }
    const name = displayName.trim() || "Guest";
    saveDisplayName(name);
    await runBusy("Connecting / waiting for host...", async () => {
      await p2pJoinRoom(ticket, name, joinPasscode.trim() || null);
      ticketInput = "";
      joinPasscode = "";
      onNotice?.("Joined Note Friend room");
    });
  }

  async function handleLeave() {
    confirmKickPeerId = null;
    await runBusy("Closing room...", async () => {
      await p2pLeaveRoom();
      onNotice?.("Left Note Friend room");
    });
  }

  async function handleCopyTicket() {
    if (!room.ticket) return;
    try {
      await navigator.clipboard.writeText(room.ticket);
      copiedTicket = true;
      setTimeout(() => {
        copiedTicket = false;
      }, 1800);
    } catch {
      errorMsg = "Clipboard unavailable — select and copy the ticket manually.";
    }
  }

  async function handleToggleLock() {
    errorMsg = null;
    try {
      await p2pSetRoomLocked(!room.room_locked);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleApprovalModeChange(mode: JoinApprovalMode) {
    errorMsg = null;
    try {
      await p2pSetApprovalMode(mode);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleRespondJoin(peerId: string, approve: boolean) {
    errorMsg = null;
    try {
      await p2pRespondJoinRequest(peerId, approve);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleRoleChange(peerId: string, role: PermissionTier) {
    errorMsg = null;
    try {
      await p2pSetPeerRole(peerId, role);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleToggleMute(peerId: string, currentlyMuted: boolean) {
    errorMsg = null;
    try {
      await p2pSetPeerMuted(peerId, !currentlyMuted);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleKick(peerId: string) {
    if (confirmKickPeerId !== peerId) {
      confirmKickPeerId = peerId;
      return;
    }
    confirmKickPeerId = null;
    errorMsg = null;
    try {
      await p2pKickPeer(peerId, "Removed by host.");
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleToggleLocalMute() {
    errorMsg = null;
    try {
      await p2pSetLocalMute(!room.local_muted);
    } catch (err) {
      errorMsg = String(err);
    }
  }

  async function handleSendChat(e: SubmitEvent) {
    e.preventDefault();
    const text = chatDraft.trim();
    if (!text || room.am_muted) return;
    chatDraft = "";
    errorMsg = null;
    try {
      await p2pSendChat(text);
    } catch (err) {
      errorMsg = String(err);
    }
  }
</script>

<aside class="nf-drawer" aria-label="Note Friend P2P Collaboration">
  <div class="nf-head">
    <div class="nf-title-row">
      <strong>Note Friend</strong>
      {#if room.active}
        <span class="nf-badge">{roleLabel(room.my_role)}</span>
      {:else}
        <span class="nf-sub">P2P · iroh</span>
      {/if}
    </div>
    <button class="ghost" onclick={onClose} title="Close drawer">x</button>
  </div>

  {#if errorMsg}
    <div class="nf-alert err">
      <span>{errorMsg}</span>
      <button class="ghost" onclick={() => (errorMsg = null)}>x</button>
    </div>
  {/if}

  {#if room.last_notice}
    <div class="nf-alert info">
      <span>{room.last_notice}</span>
    </div>
  {/if}

  {#if !room.active}
    <div class="nf-setup">
      <label class="nf-field">
        <span>Display Name</span>
        <input
          type="text"
          maxlength="40"
          placeholder="Your name"
          bind:value={displayName}
          disabled={busyLabel !== null}
        />
      </label>

      <div class="nf-tabs">
        <button
          class={[setupTab === "host" && "primary"]}
          onclick={() => (setupTab = "host")}
          disabled={busyLabel !== null}
        >
          Host .{docKind}
        </button>
        <button
          class={[setupTab === "join" && "primary"]}
          onclick={() => (setupTab = "join")}
          disabled={busyLabel !== null}
        >
          Join Room
        </button>
      </div>

      {#if setupTab === "host"}
        <div class="nf-panel">
          <div class="nf-meta">
            Share the active <code>.{docKind}</code> document directly via P2P Star Topology (Host-Authoritative CRDT).
          </div>

          <label class="nf-field">
            <span>Default Joiner Tier</span>
            <select bind:value={defaultRole} disabled={busyLabel !== null}>
              <option value="view_only">Read-Only (View Only)</option>
              <option value="co_editor">Co-Editor</option>
            </select>
            <small>{roleHint(defaultRole)}</small>
          </label>

          <label class="nf-field">
            <span>Room Entry Policy</span>
            <select bind:value={approvalMode} disabled={busyLabel !== null}>
              <option value="open">Open (Anyone with Ticket)</option>
              <option value="require_approval">Require Host Approval</option>
            </select>
            <small>
              {approvalMode === "require_approval"
                ? "Peers wait until you click Approve."
                : "Peers enter immediately after ticket/passcode verification."}
            </small>
          </label>

          <label class="nf-field">
            <span>Room Passcode (Optional PBKDF2 + HMAC)</span>
            <input
              type="password"
              placeholder="Leave blank for ticket-only access"
              bind:value={hostPasscode}
              disabled={busyLabel !== null}
            />
          </label>

          <button class="primary nf-cta" onclick={handleHost} disabled={busyLabel !== null}>
            {busyLabel ?? `Start Hosting .${docKind}`}
          </button>
        </div>
      {:else}
        <div class="nf-panel">
          <label class="nf-field">
            <span>Room Ticket</span>
            <textarea
              rows="3"
              placeholder="Paste mtroom1:..."
              bind:value={ticketInput}
              disabled={busyLabel !== null}
            ></textarea>
          </label>

          <label class="nf-field">
            <span>Passcode (if required)</span>
            <input
              type="password"
              placeholder="Room passcode"
              bind:value={joinPasscode}
              disabled={busyLabel !== null}
            />
          </label>

          <button class="primary nf-cta" onclick={handleJoin} disabled={busyLabel !== null}>
            {busyLabel ?? "Join Room"}
          </button>
        </div>
      {/if}
    </div>
  {:else}
    <div class="nf-active">
      <div class="nf-room-card">
        <div class="nf-room-top">
          <div class="nf-room-name" title={room.room_title}>
            <span class="nf-doc-pill">.{room.doc_kind ?? docKind}</span>
            <span>{room.room_title || "Untitled Room"}</span>
          </div>
          <button
            class="nf-leave-btn"
            onclick={handleLeave}
            disabled={busyLabel !== null}
            title={isHost ? "Close room and disconnect all peers" : "Disconnect from room"}
          >
            {isHost ? "Close" : "Leave"}
          </button>
        </div>

        {#if room.doc_kind && room.doc_kind !== docKind}
          <div class="nf-mismatch">
            Active room syncs <code>.{room.doc_kind}</code> — switch tab to edit/view live.
          </div>
        {/if}

        <div class="nf-ticket-row">
          <input class="nf-ticket-box" type="text" readonly value={room.ticket} aria-label="Room ticket" />
          <button class="primary" onclick={handleCopyTicket}>
            {copiedTicket ? "Copied" : "Copy"}
          </button>
        </div>

        {#if isHost}
          <div class="nf-host-bar">
            <button
              class={[room.room_locked && "primary"]}
              onclick={handleToggleLock}
              title={room.room_locked ? "Unlock room to accept new joiners" : "Lock room to block all new joiners"}
            >
              {room.room_locked ? "Locked" : "Lock Room"}
            </button>
            <select
              aria-label="Entry policy"
              value={room.approval_mode}
              onchange={(e) =>
                handleApprovalModeChange(
                  (e.currentTarget as HTMLSelectElement).value as JoinApprovalMode,
                )}
            >
              <option value="open">Entry: Open</option>
              <option value="require_approval">Entry: Approval</option>
            </select>
          </div>
        {/if}
      </div>

      {#if isHost && room.pending_joins.length > 0}
        <div class="nf-section nf-pending-sec">
          <div class="nf-section-head">
            <span>Waiting Approval ({room.pending_joins.length})</span>
          </div>
          <div class="nf-peers">
            {#each room.pending_joins as req (req.peer_id)}
              <div class="nf-pending-row">
                <span class="nf-peer-name">{req.display_name}</span>
                <div class="nf-pending-btns">
                  <button class="primary" onclick={() => handleRespondJoin(req.peer_id, true)}>
                    Approve
                  </button>
                  <button onclick={() => handleRespondJoin(req.peer_id, false)}>Deny</button>
                </div>
              </div>
            {/each}
          </div>
        </div>
      {/if}

      <div class="nf-section">
        <div class="nf-section-head">
          <span>Peers ({room.peers.length})</span>
          {#if room.my_role === "view_only"}
            <span class="nf-muted-tag">Read-Only</span>
          {:else if room.my_role === "co_editor"}
            <span class="nf-muted-tag">Co-Editor</span>
          {/if}
        </div>
        <div class="nf-peers">
          {#each room.peers as peer (peer.peer_id)}
            <div class="nf-peer-row">
              <div class="nf-peer-info">
                <span class="nf-peer-name">
                  {peer.display_name}{#if peer.peer_id === room.my_peer_id} <em class="nf-you">(you)</em>{/if}
                </span>
                {#if !isHost || peer.role === "host"}
                  <span class="nf-role-chip">{roleLabel(peer.role)}</span>
                {/if}
                {#if peer.muted}
                  <span class="nf-mute-chip">muted</span>
                {/if}
              </div>

              {#if isHost && peer.role !== "host"}
                <div class="nf-peer-controls">
                  <select
                    aria-label={`Role for ${peer.display_name}`}
                    value={peer.role}
                    onchange={(e) =>
                      handleRoleChange(
                        peer.peer_id,
                        (e.currentTarget as HTMLSelectElement).value as PermissionTier,
                      )}
                  >
                    <option value="view_only">Read-Only</option>
                    <option value="co_editor">Co-Editor</option>
                  </select>
                  <button
                    class={[peer.muted && "primary"]}
                    onclick={() => handleToggleMute(peer.peer_id, peer.muted)}
                    title={peer.muted ? "Unmute in Room Chat" : "Mute in Room Chat"}
                  >
                    {peer.muted ? "Unmute" : "Mute"}
                  </button>
                  <button
                    class={[confirmKickPeerId === peer.peer_id && "primary"]}
                    onclick={() => handleKick(peer.peer_id)}
                    onblur={() => {
                      if (confirmKickPeerId === peer.peer_id) confirmKickPeerId = null;
                    }}
                    title="Kick & ban device from room"
                  >
                    {confirmKickPeerId === peer.peer_id ? "Sure?" : "Kick"}
                  </button>
                </div>
              {/if}
            </div>
          {/each}
        </div>
      </div>

      <div class="nf-chat">
        <div class="nf-section-head">
          <span>Room Chat (gossip)</span>
          <button
            class={["ghost nf-mini-btn", room.local_muted && "active"]}
            onclick={handleToggleLocalMute}
            title="Hide incoming chat locally"
          >
            {room.local_muted ? "Chat Hidden" : "Mute Local"}
          </button>
        </div>

        <div class="nf-chat-feed" bind:this={chatFeedEl}>
          {#if room.chat_messages.length === 0}
            <div class="nf-chat-empty">
              Ephemeral P2P chat (RAM-only, max 200 messages, signed over iroh-gossip).
            </div>
          {:else}
            {#each room.chat_messages as msg (msg.id)}
              <div class={["nf-msg", msg.is_system && "sys", msg.sender_id === room.my_peer_id && "mine"]}>
                {#if !msg.is_system}
                  <div class="nf-msg-head">
                    <strong>{msg.sender_name}</strong>
                    <span>{formatTime(msg.timestamp_ms)}</span>
                  </div>
                {/if}
                <div class="nf-msg-text">{msg.text}</div>
              </div>
            {/each}
          {/if}
        </div>

        <form class="nf-chat-form" onsubmit={handleSendChat}>
          <input
            type="text"
            maxlength="500"
            placeholder={room.am_muted ? "Muted by host" : "Message room (Enter to send)..."}
            bind:value={chatDraft}
            disabled={room.am_muted}
          />
          <button class="primary" type="submit" disabled={room.am_muted || !chatDraft.trim()}>
            Send
          </button>
        </form>
      </div>
    </div>
  {/if}
</aside>

<style>
  .nf-drawer {
    width: 310px;
    flex-shrink: 0;
    border-left: 1px solid var(--border);
    background: var(--bg-elevated);
    display: flex;
    flex-direction: column;
    min-height: 0;
    color: var(--text);
    font-size: 12px;
  }

  .nf-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 10px;
    border-bottom: 1px solid var(--border);
    font-family: var(--font-mono);
  }

  .nf-title-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .nf-sub {
    font-size: 10px;
    color: var(--text-muted);
  }

  .nf-badge {
    font-size: 10px;
    padding: 1px 5px;
    border: 1px solid var(--text);
    background: var(--text);
    color: var(--bg);
    font-family: var(--font-mono);
  }

  .nf-alert {
    padding: 6px 10px;
    font-size: 11px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    border-bottom: 1px solid var(--border);
  }

  .nf-alert.err {
    background: var(--text);
    color: var(--bg);
  }

  .nf-alert.info {
    background: var(--bg);
    color: var(--text-muted);
    font-family: var(--font-mono);
  }

  .nf-setup {
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow-y: auto;
  }

  .nf-tabs {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 4px;
  }

  .nf-tabs button {
    font-family: var(--font-mono);
    font-size: 11px;
    padding: 5px 6px;
  }

  .nf-panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .nf-meta {
    font-size: 11px;
    color: var(--text-muted);
    line-height: 1.45;
  }

  .nf-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .nf-field span {
    font-size: 11px;
    color: var(--text-muted);
    font-family: var(--font-mono);
  }

  .nf-field small {
    font-size: 10px;
    color: var(--text-muted);
    line-height: 1.35;
  }

  .nf-field input,
  .nf-field select,
  .nf-field textarea {
    width: 100%;
    box-sizing: border-box;
    padding: 6px 8px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    font-family: var(--font-mono);
    font-size: 11px;
    resize: vertical;
  }

  .nf-cta {
    width: 100%;
    padding: 7px 10px;
    font-family: var(--font-mono);
    font-size: 12px;
  }

  .nf-active {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .nf-room-card {
    padding: 8px 10px;
    border-bottom: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .nf-room-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .nf-room-name {
    display: flex;
    align-items: center;
    gap: 5px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .nf-doc-pill {
    font-family: var(--font-mono);
    font-size: 10px;
    padding: 1px 4px;
    border: 1px solid var(--border);
    color: var(--text-muted);
  }

  .nf-leave-btn {
    padding: 2px 7px;
    font-size: 11px;
    font-family: var(--font-mono);
  }

  .nf-mismatch {
    font-size: 11px;
    color: var(--text-muted);
    border: 1px dashed var(--border);
    padding: 4px 6px;
  }

  .nf-ticket-row {
    display: flex;
    gap: 4px;
  }

  .nf-ticket-box {
    flex: 1;
    min-width: 0;
    padding: 4px 6px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: 10px;
  }

  .nf-ticket-row button {
    padding: 3px 8px;
    font-size: 11px;
    font-family: var(--font-mono);
  }

  .nf-host-bar {
    display: flex;
    gap: 4px;
    align-items: center;
  }

  .nf-host-bar button,
  .nf-host-bar select {
    padding: 3px 6px;
    font-size: 10px;
    font-family: var(--font-mono);
  }

  .nf-host-bar select {
    flex: 1;
    min-width: 0;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
  }

  .nf-section {
    border-bottom: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    max-height: 180px;
  }

  .nf-pending-sec {
    max-height: 120px;
  }

  .nf-pending-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 3px 2px;
  }

  .nf-pending-btns {
    display: flex;
    gap: 4px;
  }

  .nf-pending-btns button {
    padding: 2px 6px;
    font-size: 10px;
    font-family: var(--font-mono);
  }

  .nf-section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 10px;
    font-size: 11px;
    font-family: var(--font-mono);
    color: var(--text-muted);
    border-bottom: 1px solid var(--border);
    background: var(--bg);
  }

  .nf-muted-tag {
    font-size: 10px;
    border: 1px solid var(--border);
    padding: 0 4px;
  }

  .nf-peers {
    overflow-y: auto;
    padding: 4px 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .nf-peer-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 4px 2px;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
  }

  .nf-peer-row:last-child {
    border-bottom: none;
  }

  .nf-peer-info {
    display: flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .nf-peer-name {
    font-weight: 500;
  }

  .nf-you {
    font-style: normal;
    color: var(--text-muted);
    font-size: 10px;
  }

  .nf-role-chip,
  .nf-mute-chip {
    font-size: 10px;
    font-family: var(--font-mono);
    padding: 0 4px;
    border: 1px solid var(--border);
    color: var(--text-muted);
  }

  .nf-peer-controls {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .nf-peer-controls select {
    flex: 1;
    min-width: 0;
    padding: 2px 4px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    font-family: var(--font-mono);
    font-size: 10px;
  }

  .nf-peer-controls button {
    padding: 2px 6px;
    font-size: 10px;
    font-family: var(--font-mono);
  }

  .nf-chat {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .nf-mini-btn {
    padding: 1px 5px;
    font-size: 10px;
    font-family: var(--font-mono);
  }

  .nf-mini-btn.active {
    border: 1px solid var(--text);
    color: var(--text);
  }

  .nf-chat-feed {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .nf-chat-empty {
    font-size: 11px;
    color: var(--text-muted);
    line-height: 1.45;
  }

  .nf-msg {
    padding: 5px 7px;
    border: 1px solid var(--border);
    background: var(--bg);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .nf-msg.mine {
    border-color: var(--text-muted);
  }

  .nf-msg.sys {
    border-style: dashed;
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: 11px;
  }

  .nf-msg-head {
    display: flex;
    justify-content: space-between;
    font-size: 10px;
    font-family: var(--font-mono);
    color: var(--text-muted);
  }

  .nf-msg-head strong {
    color: var(--text);
  }

  .nf-msg-text {
    font-size: 12px;
    line-height: 1.38;
    word-break: break-word;
    white-space: pre-wrap;
  }

  .nf-chat-form {
    padding: 8px;
    border-top: 1px solid var(--border);
    display: flex;
    gap: 4px;
  }

  .nf-chat-form input {
    flex: 1;
    min-width: 0;
    padding: 5px 7px;
    border: 1px solid var(--border);
    background: var(--bg);
    color: var(--text);
    font-size: 12px;
  }

  .nf-chat-form button {
    padding: 5px 9px;
    font-size: 11px;
    font-family: var(--font-mono);
  }
</style>
