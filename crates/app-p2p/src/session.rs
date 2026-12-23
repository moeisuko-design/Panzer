use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_lite::StreamExt;
use iroh::address_lookup::memory::MemoryLookup;
use iroh::endpoint::{Connection, presets};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::{Endpoint, EndpointId, RelayMode, SecretKey};
use iroh_gossip::{
    ALPN as GOSSIP_ALPN, Event as GossipEvent, Gossip, GossipReceiver, GossipSender, TopicId,
};
use tokio::sync::{mpsc, oneshot};

use crate::chat::{
    ChatMessage, ChatPacket, ChatRateLimiter, ChatRingBuffer, ModerationAction, SignedChatEnvelope,
    make_text_packet, sanitize_chat_text, unix_now_ms,
};
use crate::protocol::{
    ASSET_UNI_STREAM_TAG, AssetTransfer, JoinApprovalMode, MAX_ASSET_BLOB_BYTES,
    MAX_SYNC_FRAME_BYTES, MAX_UPDATE_FRAME_BYTES, NOTE_FRIEND_ALPN, P2pError, P2pResult, PeerInfo,
    PendingJoinRequest, PermissionTier, RoomDocKind, RoomTicket, SyncFrame, compute_auth_tag,
    derive_passcode_key, is_safe_asset_name, random_bytes_16, random_bytes_32, random_u64,
    read_frame, sanitize_display_name, verify_auth_tag, write_frame,
};

const HOST_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const HOST_APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);
const JOINER_CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const JOINER_APPROVAL_WAIT_TIMEOUT: Duration = Duration::from_secs(65);
const BAD_PASSCODE_DELAY: Duration = Duration::from_millis(500);

/// Selects real-world internet connectivity (`Default` with N0 relays & hole-punching)
/// or fast offline loopback (`LoopbackOnly`) for automated tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkProfile {
    #[default]
    Default,
    LoopbackOnly,
}

#[derive(Debug, Clone)]
pub struct InitialSyncState {
    pub room_title: String,
    pub crdt_snapshot: Vec<u8>,
    pub embedded_pdf: Option<Vec<u8>>,
    pub work_assets: Vec<(String, Vec<u8>)>,
}

pub type SnapshotProvider = Arc<dyn Fn() -> InitialSyncState + Send + Sync>;

#[derive(Clone)]
pub struct HostRoomConfig {
    pub doc_kind: RoomDocKind,
    pub room_title: String,
    pub display_name: String,
    pub passcode: Option<String>,
    pub default_join_role: PermissionTier,
    pub approval_mode: JoinApprovalMode,
    pub device_secret_key: Option<[u8; 32]>,
    pub network: NetworkProfile,
    pub snapshot_provider: SnapshotProvider,
}

#[derive(Debug, Clone)]
pub struct JoinRoomConfig {
    pub ticket: String,
    pub display_name: String,
    pub passcode: Option<String>,
    pub device_secret_key: Option<[u8; 32]>,
    pub network: NetworkProfile,
}

#[derive(Debug, Clone)]
pub enum RoomEvent {
    /// Emitted when a Joiner finishes handshake and receives the Host's initial document state.
    Joined {
        doc_kind: RoomDocKind,
        room_title: String,
        assigned_role: PermissionTier,
        initial_crdt_snapshot: Vec<u8>,
        embedded_pdf: Option<Vec<u8>>,
        work_assets: Vec<(String, Vec<u8>)>,
        peers: Vec<PeerInfo>,
    },
    /// Remote incremental `loro` CRDT update authorized by the room's permission tier.
    RemoteCrdtUpdate {
        from_peer_id: String,
        from_role: PermissionTier,
        bytes: Vec<u8>,
    },
    /// Peer advertised its `loro` `VersionVector` for anti-entropy delta reconciliation.
    PeerVersionVector {
        from_peer_id: String,
        vv: Vec<u8>,
    },
    /// Authoritative full `loro` CRDT snapshot sent by Host.
    AuthoritativeSnapshot {
        bytes: Vec<u8>,
        notice: Option<String>,
    },
    /// Remote `.work` embedded binary asset received over a dedicated QUIC uni-stream.
    RemoteAssetBlob {
        name: String,
        bytes: Vec<u8>,
    },
    /// Updated peer list / role / mute state.
    PeersChanged {
        peers: Vec<PeerInfo>,
        my_role: PermissionTier,
        am_muted: bool,
    },
    /// Host-only: pending join approval queue updated.
    PendingJoinsChanged {
        pending: Vec<PendingJoinRequest>,
    },
    /// Verified `iroh-gossip` Room Chat message (or local system notice).
    ChatReceived(ChatMessage),
    /// This Joiner was kicked by the Host or the Host closed the room.
    Disconnected {
        reason: String,
    },
}

struct ConnectedPeer {
    info: PeerInfo,
    tx: mpsc::UnboundedSender<SyncFrame>,
    conn: Connection,
}

struct PendingJoinEntry {
    info: PendingJoinRequest,
    responder: oneshot::Sender<bool>,
}

struct HostSharedState {
    doc_kind: RoomDocKind,
    room_title: String,
    host_peer_id: String,
    host_display_name: String,
    passcode_key: Option<[u8; 32]>,
    default_join_role: PermissionTier,
    approval_mode: JoinApprovalMode,
    room_locked: bool,
    snapshot_provider: SnapshotProvider,
    peers: HashMap<String, ConnectedPeer>,
    pending_joins: HashMap<String, PendingJoinEntry>,
    muted_peers: HashSet<String>,
    kicked_peers: HashSet<String>,
    event_tx: mpsc::UnboundedSender<RoomEvent>,
}

impl HostSharedState {
    fn roster(&self) -> Vec<PeerInfo> {
        let mut list = Vec::with_capacity(self.peers.len() + 1);
        list.push(PeerInfo {
            peer_id: self.host_peer_id.clone(),
            display_name: self.host_display_name.clone(),
            role: PermissionTier::Host,
            muted: false,
        });
        let mut others: Vec<PeerInfo> = self.peers.values().map(|p| p.info.clone()).collect();
        others.sort_by(|a, b| a.peer_id.cmp(&b.peer_id));
        list.extend(others);
        list
    }

    fn pending_list(&self) -> Vec<PendingJoinRequest> {
        let mut list: Vec<PendingJoinRequest> = self
            .pending_joins
            .values()
            .map(|p| p.info.clone())
            .collect();
        list.sort_by(|a, b| {
            a.requested_at_ms
                .cmp(&b.requested_at_ms)
                .then_with(|| a.peer_id.cmp(&b.peer_id))
        });
        list
    }

    fn notify_pending_changed(&self) {
        let _ = self.event_tx.send(RoomEvent::PendingJoinsChanged {
            pending: self.pending_list(),
        });
    }

    fn broadcast_roster(&self) {
        let peers = self.roster();
        let frame = SyncFrame::PeerRoster {
            peers: peers.clone(),
        };
        for peer in self.peers.values() {
            let _ = peer.tx.send(frame.clone());
        }
        let _ = self.event_tx.send(RoomEvent::PeersChanged {
            peers,
            my_role: PermissionTier::Host,
            am_muted: false,
        });
    }

    fn broadcast_frame_except(&self, skip_peer_id: Option<&str>, frame: SyncFrame) {
        for (pid, peer) in &self.peers {
            if skip_peer_id.is_some_and(|s| s == pid) {
                continue;
            }
            let _ = peer.tx.send(frame.clone());
        }
    }

    fn peer_connections_except(&self, skip_peer_id: Option<&str>) -> Vec<Connection> {
        self.peers
            .iter()
            .filter(|(pid, _)| !skip_peer_id.is_some_and(|s| s == pid.as_str()))
            .map(|(_, peer)| peer.conn.clone())
            .collect()
    }
}

#[derive(Clone)]
struct HostSyncHandler {
    shared: Arc<Mutex<HostSharedState>>,
}

impl std::fmt::Debug for HostSyncHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostSyncHandler").finish()
    }
}

impl ProtocolHandler for HostSyncHandler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let shared = self.shared.clone();
        if let Err(err) = handle_host_peer_connection(shared, connection).await {
            let _ = err;
        }
        Ok(())
    }
}

async fn reject_and_close(
    send: &mut iroh::endpoint::SendStream,
    conn: &Connection,
    reason: &str,
    code: u32,
    close_tag: &[u8],
) {
    let _ = write_frame(
        send,
        &SyncFrame::JoinRejected {
            reason: reason.to_string(),
        },
        MAX_SYNC_FRAME_BYTES,
    )
    .await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_millis(400), conn.closed()).await;
    conn.close(code.into(), close_tag);
}

fn spawn_send_asset_uni(conn: Connection, name: String, bytes: Vec<u8>) {
    tokio::spawn(async move {
        let Ok(mut uni) = conn.open_uni().await else {
            return;
        };
        if uni.write_all(&[ASSET_UNI_STREAM_TAG]).await.is_err() {
            return;
        }
        let payload = AssetTransfer { name, bytes };
        if write_frame(&mut uni, &payload, MAX_SYNC_FRAME_BYTES)
            .await
            .is_ok()
        {
            let _ = uni.finish();
        }
    });
}

async fn handle_host_peer_connection(
    shared: Arc<Mutex<HostSharedState>>,
    conn: Connection,
) -> P2pResult<()> {
    let remote_endpoint = conn.remote_id();
    let remote_id_bytes = *remote_endpoint.as_bytes();
    let peer_id = remote_endpoint.to_string();

    // Bounded 10s handshake window prevents half-open connection resource exhaustion.
    let handshake = tokio::time::timeout(HOST_HANDSHAKE_TIMEOUT, async {
        let (mut send, mut recv) = conn
            .accept_bi()
            .await
            .map_err(|e| P2pError::Transport(e.to_string()))?;

        let mut proto_ver = [0u8; 1];
        recv.read_exact(&mut proto_ver)
            .await
            .map_err(|e| P2pError::Transport(e.to_string()))?;
        if proto_ver[0] != 1 {
            reject_and_close(
                &mut send,
                &conn,
                "Unsupported Note Friend protocol version.",
                1,
                b"bad-version",
            )
            .await;
            return Ok(None);
        }

        let (is_kicked, room_locked, requires_passcode, doc_kind, room_title) = {
            let st = shared.lock().map_err(|_| P2pError::Closed)?;
            (
                st.kicked_peers.contains(&peer_id),
                st.room_locked,
                st.passcode_key.is_some(),
                st.doc_kind,
                st.room_title.clone(),
            )
        };

        if is_kicked {
            reject_and_close(
                &mut send,
                &conn,
                "You were removed from this room by the host.",
                1,
                b"kicked",
            )
            .await;
            return Ok(None);
        }

        if room_locked {
            reject_and_close(
                &mut send,
                &conn,
                "This room is currently locked by the host.",
                3,
                b"locked",
            )
            .await;
            return Ok(None);
        }

        let nonce = random_bytes_32();
        write_frame(
            &mut send,
            &SyncFrame::Challenge {
                nonce,
                requires_passcode,
                doc_kind,
                room_title: room_title.clone(),
            },
            MAX_SYNC_FRAME_BYTES,
        )
        .await?;

        let Some(SyncFrame::JoinRequest {
            display_name,
            auth_tag,
        }) = read_frame::<SyncFrame>(&mut recv, 64 * 1024).await?
        else {
            return Err(P2pError::AuthFailed("expected JoinRequest".to_string()));
        };

        let auth_ok = {
            let st = shared.lock().map_err(|_| P2pError::Closed)?;
            match st.passcode_key {
                None => true,
                Some(key) => auth_tag
                    .as_ref()
                    .is_some_and(|tag| verify_auth_tag(&key, &nonce, &remote_id_bytes, tag)),
            }
        };

        if !auth_ok {
            tokio::time::sleep(BAD_PASSCODE_DELAY).await;
            reject_and_close(&mut send, &conn, "Invalid room passcode.", 2, b"bad-passcode").await;
            return Ok(None);
        }

        Ok(Some((send, recv, display_name)))
    })
    .await;

    let (mut send, mut recv, display_name) = match handshake {
        Ok(Ok(Some(v))) => v,
        Ok(Ok(None)) => return Ok(()),
        Ok(Err(e)) => {
            conn.close(4u32.into(), b"handshake-err");
            return Err(e);
        }
        Err(_) => {
            conn.close(4u32.into(), b"handshake-timeout");
            return Err(P2pError::Transport("host handshake timed out".to_string()));
        }
    };

    let clean_name = sanitize_display_name(&display_name, &peer_id);

    // Optional Host Approval Gate (Knock Queue)
    let needs_approval = {
        let st = shared.lock().map_err(|_| P2pError::Closed)?;
        st.approval_mode == JoinApprovalMode::RequireApproval
    };

    if needs_approval {
        write_frame(&mut send, &SyncFrame::JoinPending, 64 * 1024).await?;

        let (approve_tx, approve_rx) = oneshot::channel::<bool>();
        let locked_now = {
            let mut st = shared.lock().map_err(|_| P2pError::Closed)?;
            if st.room_locked {
                true
            } else {
                if let Some(old) = st.pending_joins.insert(
                    peer_id.clone(),
                    PendingJoinEntry {
                        info: PendingJoinRequest {
                            peer_id: peer_id.clone(),
                            display_name: clean_name.clone(),
                            requested_at_ms: unix_now_ms(),
                        },
                        responder: approve_tx,
                    },
                ) {
                    let _ = old.responder.send(false);
                }
                st.notify_pending_changed();
                false
            }
        };
        if locked_now {
            reject_and_close(
                &mut send,
                &conn,
                "This room is currently locked by the host.",
                3,
                b"locked",
            )
            .await;
            return Ok(());
        }

        let approved = match tokio::time::timeout(HOST_APPROVAL_TIMEOUT, approve_rx).await {
            Ok(Ok(true)) => true,
            _ => {
                if let Ok(mut st) = shared.lock()
                    && st.pending_joins.remove(&peer_id).is_some()
                {
                    st.notify_pending_changed();
                }
                false
            }
        };

        if !approved {
            reject_and_close(
                &mut send,
                &conn,
                "Join request was declined by the host (or timed out).",
                5,
                b"declined",
            )
            .await;
            return Ok(());
        }

        // Re-check kick/lock right after approval in case host locked/kicked concurrently.
        let still_allowed = {
            let st = shared.lock().map_err(|_| P2pError::Closed)?;
            !st.kicked_peers.contains(&peer_id) && !st.room_locked
        };
        if !still_allowed {
            reject_and_close(
                &mut send,
                &conn,
                "Room is no longer accepting joins.",
                3,
                b"locked",
            )
            .await;
            return Ok(());
        }
    }

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<SyncFrame>();

    let (assigned_role, init_state, peers_roster) = {
        let provider = {
            let st = shared.lock().map_err(|_| P2pError::Closed)?;
            st.snapshot_provider.clone()
        };
        let init_state = provider();

        let mut st = shared.lock().map_err(|_| P2pError::Closed)?;
        let role = st.default_join_role.clamp_joiner();
        let muted = st.muted_peers.contains(&peer_id);
        // Disconnect any stale connection from the same persistent device ID cleanly.
        if let Some(prev) = st.peers.insert(
            peer_id.clone(),
            ConnectedPeer {
                info: PeerInfo {
                    peer_id: peer_id.clone(),
                    display_name: clean_name.clone(),
                    role,
                    muted,
                },
                tx: out_tx.clone(),
                conn: conn.clone(),
            },
        ) {
            prev.conn.close(0u32.into(), b"reconnected");
        }
        (role, init_state, st.roster())
    };

    let doc_kind = {
        let st = shared.lock().map_err(|_| P2pError::Closed)?;
        st.doc_kind
    };

    write_frame(
        &mut send,
        &SyncFrame::JoinAccepted {
            assigned_role,
            doc_kind,
            room_title: init_state.room_title,
            initial_crdt_snapshot: init_state.crdt_snapshot,
            embedded_pdf: init_state.embedded_pdf,
            work_assets: init_state.work_assets,
            peers: peers_roster,
        },
        MAX_SYNC_FRAME_BYTES,
    )
    .await?;

    if let Ok(st) = shared.lock() {
        st.broadcast_roster();
    }

    // Dedicated writer task for bi-directional CRDT/control stream (never drops CRDT frames).
    let writer_handle = tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            if write_frame(&mut send, &frame, MAX_SYNC_FRAME_BYTES)
                .await
                .is_err()
            {
                break;
            }
        }
        let _ = send.finish();
    });

    // Dedicated unidirectional stream receiver for large media assets (zero HOL blocking!).
    let uni_shared = shared.clone();
    let uni_conn = conn.clone();
    let uni_peer_id = peer_id.clone();
    let uni_handle = tokio::spawn(async move {
        while let Ok(mut uni_recv) = uni_conn.accept_uni().await {
            let mut tag = [0u8; 1];
            if uni_recv.read_exact(&mut tag).await.is_err() || tag[0] != ASSET_UNI_STREAM_TAG {
                continue;
            }
            let Ok(Some(AssetTransfer { name, bytes })) =
                read_frame::<AssetTransfer>(&mut uni_recv, MAX_SYNC_FRAME_BYTES).await
            else {
                continue;
            };
            if !is_safe_asset_name(&name) || bytes.len() > MAX_ASSET_BLOB_BYTES {
                continue;
            }
            let (authorized, relay_conns, ev_tx) = {
                let Ok(st) = uni_shared.lock() else {
                    break;
                };
                let can_edit = st
                    .peers
                    .get(&uni_peer_id)
                    .is_some_and(|p| p.info.role.can_edit());
                if !can_edit {
                    continue;
                }
                (
                    true,
                    st.peer_connections_except(Some(&uni_peer_id)),
                    st.event_tx.clone(),
                )
            };
            if authorized {
                for other_conn in relay_conns {
                    spawn_send_asset_uni(other_conn, name.clone(), bytes.clone());
                }
                let _ = ev_tx.send(RoomEvent::RemoteAssetBlob { name, bytes });
            }
        }
    });

    // Reader loop: enforce Host-Authoritative permissions on every incoming control/CRDT frame.
    while let Ok(Some(frame)) = read_frame::<SyncFrame>(&mut recv, MAX_SYNC_FRAME_BYTES).await {
        match frame {
            SyncFrame::CrdtUpdate { bytes } => {
                if bytes.is_empty() || bytes.len() > MAX_UPDATE_FRAME_BYTES {
                    continue;
                }
                let authorized_role = {
                    let st = shared.lock().ok();
                    st.and_then(|s| s.peers.get(&peer_id).map(|p| p.info.role))
                };
                match authorized_role {
                    Some(role) if role.can_edit() => {
                        if let Ok(st) = shared.lock() {
                            let _ = st.event_tx.send(RoomEvent::RemoteCrdtUpdate {
                                from_peer_id: peer_id.clone(),
                                from_role: role,
                                bytes,
                            });
                        }
                    }
                    _ => {
                        // ViewOnly peer attempted mutation -> drop silently (Host-Authoritative!)
                    }
                }
            }
            SyncFrame::VersionVector { vv } => {
                if vv.len() <= 256 * 1024
                    && let Ok(st) = shared.lock()
                {
                    let _ = st.event_tx.send(RoomEvent::PeerVersionVector {
                        from_peer_id: peer_id.clone(),
                        vv,
                    });
                }
            }
            _ => {}
        }
    }

    writer_handle.abort();
    uni_handle.abort();
    if let Ok(mut st) = shared.lock()
        && st.peers.get(&peer_id).is_some_and(|p| p.conn.stable_id() == conn.stable_id())
        && st.peers.remove(&peer_id).is_some()
    {
        st.broadcast_roster();
    }
    Ok(())
}

struct SharedChatState {
    host_endpoint_id: EndpointId,
    muted_peers: HashSet<String>,
    rate_limiter: ChatRateLimiter,
    buffer: ChatRingBuffer,
    local_muted: bool,
}

enum SessionRoleRuntime {
    Host {
        shared: Arc<Mutex<HostSharedState>>,
    },
    Joiner {
        my_role: Arc<Mutex<PermissionTier>>,
        am_muted: Arc<Mutex<bool>>,
        peers: Arc<Mutex<Vec<PeerInfo>>>,
        out_tx: mpsc::UnboundedSender<SyncFrame>,
        host_conn: Connection,
        reader_task: tokio::task::JoinHandle<()>,
        writer_task: tokio::task::JoinHandle<()>,
        uni_task: tokio::task::JoinHandle<()>,
    },
}

/// Active Note Friend P2P room (Host or Joiner) combining:
/// - `iroh 1.7` QUIC Star Topology for `loro` CRDT sync + VersionVector anti-entropy + Permission enforcement
/// - Dedicated QUIC unidirectional streams for binary media assets (zero HOL blocking)
/// - `iroh-gossip` Pub/Sub for signed Room Chat with rate limiting + Host Mute / Kick
pub struct NoteFriendSession {
    pub doc_kind: RoomDocKind,
    pub room_title: String,
    pub ticket: String,
    pub my_peer_id: String,
    pub display_name: String,
    secret_key: SecretKey,
    router: Router,
    gossip_sender: GossipSender,
    gossip_task: tokio::task::JoinHandle<()>,
    chat_state: Arc<Mutex<SharedChatState>>,
    event_tx: mpsc::UnboundedSender<RoomEvent>,
    runtime: SessionRoleRuntime,
}

impl NoteFriendSession {
    /// Starts hosting a Note Friend room and returns `(session, event_rx)`.
    pub async fn host(
        cfg: HostRoomConfig,
    ) -> P2pResult<(Self, mpsc::UnboundedReceiver<RoomEvent>)> {
        let memory_lookup = MemoryLookup::new();
        let endpoint =
            build_endpoint(cfg.network, memory_lookup.clone(), cfg.device_secret_key).await?;
        if cfg.network == NetworkProfile::Default {
            let _ = tokio::time::timeout(Duration::from_secs(4), endpoint.online()).await;
        }

        let secret_key = endpoint.secret_key().clone();
        let host_endpoint_id = endpoint.id();
        let my_peer_id = host_endpoint_id.to_string();
        let display_name = sanitize_display_name(&cfg.display_name, &my_peer_id);

        let salt = random_bytes_16();
        let clean_pass = cfg
            .passcode
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let passcode_key = clean_pass.map(|p| derive_passcode_key(p, &salt));

        let topic_bytes = random_bytes_32();
        let topic_id = TopicId::from_bytes(topic_bytes);

        let ticket_struct = RoomTicket {
            doc_kind: cfg.doc_kind,
            room_title: cfg.room_title.clone(),
            host_addr: endpoint.addr(),
            gossip_topic: topic_bytes,
            requires_passcode: passcode_key.is_some(),
            salt,
        };
        let ticket = ticket_struct.encode()?;

        let (event_tx, event_rx) = mpsc::unbounded_channel();

        let shared = Arc::new(Mutex::new(HostSharedState {
            doc_kind: cfg.doc_kind,
            room_title: cfg.room_title.clone(),
            host_peer_id: my_peer_id.clone(),
            host_display_name: display_name.clone(),
            passcode_key,
            default_join_role: cfg.default_join_role.clamp_joiner(),
            approval_mode: cfg.approval_mode,
            room_locked: false,
            snapshot_provider: cfg.snapshot_provider,
            peers: HashMap::new(),
            pending_joins: HashMap::new(),
            muted_peers: HashSet::new(),
            kicked_peers: HashSet::new(),
            event_tx: event_tx.clone(),
        }));

        let gossip = Gossip::builder().spawn(endpoint.clone());
        let router = Router::builder(endpoint.clone())
            .accept(
                NOTE_FRIEND_ALPN,
                HostSyncHandler {
                    shared: shared.clone(),
                },
            )
            .accept(GOSSIP_ALPN, gossip.clone())
            .spawn();

        let topic = gossip
            .subscribe(topic_id, vec![])
            .await
            .map_err(|e| P2pError::Transport(format!("gossip subscribe failed: {e}")))?;
        let (gossip_sender, gossip_receiver) = topic.split();

        let chat_state = Arc::new(Mutex::new(SharedChatState {
            host_endpoint_id,
            muted_peers: HashSet::new(),
            rate_limiter: ChatRateLimiter::default(),
            buffer: ChatRingBuffer::default(),
            local_muted: false,
        }));

        let gossip_task = tokio::spawn(run_gossip_receive_loop(
            gossip_receiver,
            chat_state.clone(),
            event_tx.clone(),
            None,
        ));

        Ok((
            Self {
                doc_kind: cfg.doc_kind,
                room_title: cfg.room_title,
                ticket,
                my_peer_id,
                display_name,
                secret_key,
                router,
                gossip_sender,
                gossip_task,
                chat_state,
                event_tx,
                runtime: SessionRoleRuntime::Host { shared },
            },
            event_rx,
        ))
    }

    /// Joins an existing Note Friend room using a `mtroom1:...` ticket and optional passcode.
    pub async fn join(
        cfg: JoinRoomConfig,
    ) -> P2pResult<(Self, mpsc::UnboundedReceiver<RoomEvent>)> {
        let parsed = RoomTicket::decode(&cfg.ticket)?;
        let host_endpoint_id = parsed.host_addr.id;

        let memory_lookup = MemoryLookup::new();
        memory_lookup.add_endpoint_info(parsed.host_addr.clone());

        let endpoint = build_endpoint(cfg.network, memory_lookup, cfg.device_secret_key).await?;
        if cfg.network == NetworkProfile::Default {
            let _ = tokio::time::timeout(Duration::from_secs(4), endpoint.online()).await;
        }

        let secret_key = endpoint.secret_key().clone();
        let my_endpoint_id = endpoint.id();
        let my_peer_id = my_endpoint_id.to_string();
        let display_name = sanitize_display_name(&cfg.display_name, &my_peer_id);

        let gossip = Gossip::builder().spawn(endpoint.clone());
        let router = Router::builder(endpoint.clone())
            .accept(GOSSIP_ALPN, gossip.clone())
            .spawn();

        let conn = match tokio::time::timeout(
            JOINER_CONNECT_TIMEOUT,
            endpoint.connect(parsed.host_addr.clone(), NOTE_FRIEND_ALPN),
        )
        .await
        {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => {
                let _ = router.shutdown().await;
                return Err(P2pError::Transport(format!(
                    "failed connecting to host: {e}"
                )));
            }
            Err(_) => {
                let _ = router.shutdown().await;
                return Err(P2pError::Transport(
                    "timed out connecting to host".to_string(),
                ));
            }
        };

        let (mut send, mut recv) = match conn.open_bi().await {
            Ok(pair) => pair,
            Err(e) => {
                let _ = router.shutdown().await;
                return Err(P2pError::Transport(format!(
                    "failed opening sync stream: {e}"
                )));
            }
        };

        // QUIC bidirectional streams are lazy on the wire: the initiator must write at least
        // 1 byte so the Host's `accept_bi()` returns immediately.
        if let Err(e) = send.write_all(&[1u8]).await {
            let _ = router.shutdown().await;
            return Err(P2pError::Transport(format!("stream preamble failed: {e}")));
        }

        let first_frame = match tokio::time::timeout(
            JOINER_CONNECT_TIMEOUT,
            read_frame::<SyncFrame>(&mut recv, 64 * 1024),
        )
        .await
        {
            Ok(Ok(frame)) => frame,
            Ok(Err(e)) => {
                let _ = router.shutdown().await;
                return Err(e);
            }
            Err(_) => {
                let _ = router.shutdown().await;
                return Err(P2pError::Transport(
                    "timed out waiting for host challenge".to_string(),
                ));
            }
        };

        let (nonce, requires_passcode) = match first_frame {
            Some(SyncFrame::Challenge {
                nonce,
                requires_passcode,
                ..
            }) => (nonce, requires_passcode),
            Some(SyncFrame::JoinRejected { reason }) => {
                let _ = router.shutdown().await;
                return Err(P2pError::JoinRejected(reason));
            }
            _ => {
                let _ = router.shutdown().await;
                return Err(P2pError::AuthFailed(
                    "host did not send challenge".to_string(),
                ));
            }
        };

        let auth_tag = if requires_passcode {
            let Some(pass) = cfg
                .passcode
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
            else {
                let _ = router.shutdown().await;
                return Err(P2pError::AuthFailed(
                    "This room requires a passcode.".to_string(),
                ));
            };
            let key = derive_passcode_key(pass, &parsed.salt);
            Some(compute_auth_tag(&key, &nonce, my_endpoint_id.as_bytes()))
        } else {
            None
        };

        if let Err(e) = write_frame(
            &mut send,
            &SyncFrame::JoinRequest {
                display_name: display_name.clone(),
                auth_tag,
            },
            64 * 1024,
        )
        .await
        {
            let _ = router.shutdown().await;
            return Err(e);
        }

        // Wait for Host response (supports optional `JoinPending` while Host approves!)
        let mut wait_timeout = JOINER_CONNECT_TIMEOUT;
        let accepted = loop {
            let reply = match tokio::time::timeout(
                wait_timeout,
                read_frame::<SyncFrame>(&mut recv, MAX_SYNC_FRAME_BYTES),
            )
            .await
            {
                Ok(Ok(frame)) => frame,
                Ok(Err(e)) => {
                    let _ = router.shutdown().await;
                    return Err(e);
                }
                Err(_) => {
                    let _ = router.shutdown().await;
                    return Err(P2pError::Transport(
                        "timed out waiting for host approval/response".to_string(),
                    ));
                }
            };

            match reply {
                Some(SyncFrame::JoinPending) => {
                    wait_timeout = JOINER_APPROVAL_WAIT_TIMEOUT;
                    continue;
                }
                Some(SyncFrame::JoinAccepted {
                    assigned_role,
                    doc_kind,
                    room_title,
                    initial_crdt_snapshot,
                    embedded_pdf,
                    work_assets,
                    peers,
                }) => {
                    break (
                        assigned_role,
                        doc_kind,
                        room_title,
                        initial_crdt_snapshot,
                        embedded_pdf,
                        work_assets,
                        peers,
                    );
                }
                Some(SyncFrame::JoinRejected { reason }) => {
                    let _ = router.shutdown().await;
                    return Err(P2pError::JoinRejected(reason));
                }
                _ => {
                    let _ = router.shutdown().await;
                    return Err(P2pError::AuthFailed(
                        "unexpected handshake response from host".to_string(),
                    ));
                }
            }
        };

        let (
            assigned_role,
            doc_kind,
            room_title,
            initial_crdt_snapshot,
            embedded_pdf,
            work_assets,
            peers_init,
        ) = accepted;

        let topic = gossip
            .subscribe_and_join(
                TopicId::from_bytes(parsed.gossip_topic),
                vec![host_endpoint_id],
            )
            .await
            .map_err(|e| P2pError::Transport(format!("gossip join failed: {e}")))?;
        let (gossip_sender, gossip_receiver) = topic.split();

        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let initial_muted = peers_init
            .iter()
            .find(|p| p.peer_id == my_peer_id)
            .is_some_and(|p| p.muted);
        let initial_muted_set: HashSet<String> = peers_init
            .iter()
            .filter(|p| p.muted)
            .map(|p| p.peer_id.clone())
            .collect();

        let chat_state = Arc::new(Mutex::new(SharedChatState {
            host_endpoint_id,
            muted_peers: initial_muted_set,
            rate_limiter: ChatRateLimiter::default(),
            buffer: ChatRingBuffer::default(),
            local_muted: false,
        }));

        let my_role = Arc::new(Mutex::new(assigned_role));
        let am_muted = Arc::new(Mutex::new(initial_muted));
        let peers_arc = Arc::new(Mutex::new(peers_init.clone()));

        let _ = event_tx.send(RoomEvent::Joined {
            doc_kind,
            room_title: room_title.clone(),
            assigned_role,
            initial_crdt_snapshot,
            embedded_pdf,
            work_assets,
            peers: peers_init,
        });

        let gossip_task = tokio::spawn(run_gossip_receive_loop(
            gossip_receiver,
            chat_state.clone(),
            event_tx.clone(),
            Some((my_peer_id.clone(), am_muted.clone())),
        ));

        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<SyncFrame>();
        let writer_task = tokio::spawn(async move {
            while let Some(frame) = out_rx.recv().await {
                if write_frame(&mut send, &frame, MAX_SYNC_FRAME_BYTES)
                    .await
                    .is_err()
                {
                    break;
                }
            }
            let _ = send.finish();
        });

        // Dedicated QUIC uni-stream receiver for binary media assets sent by Host/peers.
        let uni_conn = conn.clone();
        let uni_ev = event_tx.clone();
        let uni_task = tokio::spawn(async move {
            while let Ok(mut uni_recv) = uni_conn.accept_uni().await {
                let mut tag = [0u8; 1];
                if uni_recv.read_exact(&mut tag).await.is_err() || tag[0] != ASSET_UNI_STREAM_TAG {
                    continue;
                }
                if let Ok(Some(AssetTransfer { name, bytes })) =
                    read_frame::<AssetTransfer>(&mut uni_recv, MAX_SYNC_FRAME_BYTES).await
                    && is_safe_asset_name(&name)
                    && bytes.len() <= MAX_ASSET_BLOB_BYTES
                {
                    let _ = uni_ev.send(RoomEvent::RemoteAssetBlob { name, bytes });
                }
            }
        });

        let reader_role = my_role.clone();
        let reader_muted = am_muted.clone();
        let reader_peers = peers_arc.clone();
        let reader_chat = chat_state.clone();
        let reader_ev = event_tx.clone();
        let reader_my_id = my_peer_id.clone();
        let host_id_str = host_endpoint_id.to_string();
        let reader_task = tokio::spawn(async move {
            let mut kicked_reason: Option<String> = None;
            while let Ok(Some(frame)) = read_frame::<SyncFrame>(&mut recv, MAX_SYNC_FRAME_BYTES).await
            {
                match frame {
                    SyncFrame::CrdtUpdate { bytes } => {
                        let _ = reader_ev.send(RoomEvent::RemoteCrdtUpdate {
                            from_peer_id: host_id_str.clone(),
                            from_role: PermissionTier::Host,
                            bytes,
                        });
                    }
                    SyncFrame::VersionVector { vv } => {
                        let _ = reader_ev.send(RoomEvent::PeerVersionVector {
                            from_peer_id: host_id_str.clone(),
                            vv,
                        });
                    }
                    SyncFrame::AuthoritativeSnapshot { bytes, notice } => {
                        let _ = reader_ev.send(RoomEvent::AuthoritativeSnapshot { bytes, notice });
                    }
                    SyncFrame::PeerRoster { peers } => {
                        let mut role_now = PermissionTier::ViewOnly;
                        let mut muted_now = false;
                        if let Some(me) = peers.iter().find(|p| p.peer_id == reader_my_id) {
                            role_now = me.role;
                            muted_now = me.muted;
                        }
                        if let Ok(mut r) = reader_role.lock() {
                            *r = role_now;
                        }
                        if let Ok(mut m) = reader_muted.lock() {
                            *m = muted_now;
                        }
                        if let Ok(mut cs) = reader_chat.lock() {
                            cs.muted_peers = peers
                                .iter()
                                .filter(|p| p.muted)
                                .map(|p| p.peer_id.clone())
                                .collect();
                        }
                        if let Ok(mut p) = reader_peers.lock() {
                            *p = peers.clone();
                        }
                        let _ = reader_ev.send(RoomEvent::PeersChanged {
                            peers,
                            my_role: role_now,
                            am_muted: muted_now,
                        });
                    }
                    SyncFrame::RoleUpdated { role } => {
                        if let Ok(mut r) = reader_role.lock() {
                            *r = role;
                        }
                        let peers = reader_peers
                            .lock()
                            .map(|p| p.clone())
                            .unwrap_or_default();
                        let muted = reader_muted.lock().map(|m| *m).unwrap_or(false);
                        let _ = reader_ev.send(RoomEvent::PeersChanged {
                            peers,
                            my_role: role,
                            am_muted: muted,
                        });
                    }
                    SyncFrame::ModerationNotice { muted } => {
                        if let Ok(mut m) = reader_muted.lock() {
                            *m = muted;
                        }
                        let peers = reader_peers
                            .lock()
                            .map(|p| p.clone())
                            .unwrap_or_default();
                        let role = reader_role
                            .lock()
                            .map(|r| *r)
                            .unwrap_or(PermissionTier::ViewOnly);
                        let _ = reader_ev.send(RoomEvent::PeersChanged {
                            peers,
                            my_role: role,
                            am_muted: muted,
                        });
                    }
                    SyncFrame::Kicked { reason } => {
                        kicked_reason = Some(reason);
                        break;
                    }
                    _ => {}
                }
            }
            let reason =
                kicked_reason.unwrap_or_else(|| "Disconnected from host.".to_string());
            let _ = reader_ev.send(RoomEvent::Disconnected { reason });
        });

        Ok((
            Self {
                doc_kind,
                room_title,
                ticket: cfg.ticket,
                my_peer_id,
                display_name,
                secret_key,
                router,
                gossip_sender,
                gossip_task,
                chat_state,
                event_tx,
                runtime: SessionRoleRuntime::Joiner {
                    my_role,
                    am_muted,
                    peers: peers_arc,
                    out_tx,
                    host_conn: conn,
                    reader_task,
                    writer_task,
                    uni_task,
                },
            },
            event_rx,
        ))
    }

    pub fn my_role(&self) -> PermissionTier {
        match &self.runtime {
            SessionRoleRuntime::Host { .. } => PermissionTier::Host,
            SessionRoleRuntime::Joiner { my_role, .. } => my_role
                .lock()
                .map(|r| *r)
                .unwrap_or(PermissionTier::ViewOnly),
        }
    }

    pub fn am_muted(&self) -> bool {
        match &self.runtime {
            SessionRoleRuntime::Host { .. } => false,
            SessionRoleRuntime::Joiner { am_muted, .. } => {
                am_muted.lock().map(|m| *m).unwrap_or(false)
            }
        }
    }

    pub fn room_locked(&self) -> bool {
        match &self.runtime {
            SessionRoleRuntime::Host { shared } => {
                shared.lock().map(|s| s.room_locked).unwrap_or(false)
            }
            SessionRoleRuntime::Joiner { .. } => false,
        }
    }

    pub fn approval_mode(&self) -> JoinApprovalMode {
        match &self.runtime {
            SessionRoleRuntime::Host { shared } => shared
                .lock()
                .map(|s| s.approval_mode)
                .unwrap_or(JoinApprovalMode::Open),
            SessionRoleRuntime::Joiner { .. } => JoinApprovalMode::Open,
        }
    }

    pub fn pending_joins(&self) -> Vec<PendingJoinRequest> {
        match &self.runtime {
            SessionRoleRuntime::Host { shared } => {
                shared.lock().map(|s| s.pending_list()).unwrap_or_default()
            }
            SessionRoleRuntime::Joiner { .. } => Vec::new(),
        }
    }

    pub fn peers(&self) -> Vec<PeerInfo> {
        match &self.runtime {
            SessionRoleRuntime::Host { shared } => {
                shared.lock().map(|s| s.roster()).unwrap_or_default()
            }
            SessionRoleRuntime::Joiner { peers, .. } => {
                peers.lock().map(|p| p.clone()).unwrap_or_default()
            }
        }
    }

    pub fn chat_history(&self) -> Vec<ChatMessage> {
        self.chat_state
            .lock()
            .map(|c| c.buffer.snapshot())
            .unwrap_or_default()
    }

    pub fn local_muted(&self) -> bool {
        self.chat_state
            .lock()
            .map(|c| c.local_muted)
            .unwrap_or(false)
    }

    pub fn set_local_muted(&self, muted: bool) {
        if let Ok(mut c) = self.chat_state.lock() {
            c.local_muted = muted;
        }
    }

    /// Host-only: locks or unlocks the room to block new joiners while keeping active peers connected.
    pub fn set_room_locked(&self, locked: bool) -> P2pResult<()> {
        let SessionRoleRuntime::Host { shared } = &self.runtime else {
            return Err(P2pError::PermissionDenied(
                "Only the room host can lock or unlock the room.".to_string(),
            ));
        };
        let mut st = shared.lock().map_err(|_| P2pError::Closed)?;
        st.room_locked = locked;
        if locked && !st.pending_joins.is_empty() {
            for (_, entry) in st.pending_joins.drain() {
                let _ = entry.responder.send(false);
            }
            st.notify_pending_changed();
        }
        Ok(())
    }

    /// Host-only: switches between open entry and host-approval knock queue live.
    pub fn set_approval_mode(&self, mode: JoinApprovalMode) -> P2pResult<()> {
        let SessionRoleRuntime::Host { shared } = &self.runtime else {
            return Err(P2pError::PermissionDenied(
                "Only the room host can change approval mode.".to_string(),
            ));
        };
        let mut st = shared.lock().map_err(|_| P2pError::Closed)?;
        st.approval_mode = mode;
        Ok(())
    }

    /// Host-only: approves or declines a waiting peer in the knock queue.
    pub fn respond_join_request(&self, peer_id: &str, approve: bool) -> P2pResult<()> {
        let SessionRoleRuntime::Host { shared } = &self.runtime else {
            return Err(P2pError::PermissionDenied(
                "Only the room host can approve join requests.".to_string(),
            ));
        };
        let mut st = shared.lock().map_err(|_| P2pError::Closed)?;
        let Some(entry) = st.pending_joins.remove(peer_id) else {
            return Err(P2pError::Transport(
                "join request is no longer pending".to_string(),
            ));
        };
        let _ = entry.responder.send(approve);
        st.notify_pending_changed();
        Ok(())
    }

    /// Sends an incremental `loro` CRDT update to peers (Host fans out to all; Joiner sends to Host).
    pub fn send_crdt_update(&self, bytes: Vec<u8>) -> P2pResult<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        if !self.my_role().can_edit() {
            return Err(P2pError::PermissionDenied(
                "View Only peers cannot edit the shared document.".to_string(),
            ));
        }
        match &self.runtime {
            SessionRoleRuntime::Host { shared } => {
                let st = shared.lock().map_err(|_| P2pError::Closed)?;
                st.broadcast_frame_except(None, SyncFrame::CrdtUpdate { bytes });
                Ok(())
            }
            SessionRoleRuntime::Joiner { out_tx, .. } => out_tx
                .send(SyncFrame::CrdtUpdate { bytes })
                .map_err(|_| P2pError::Closed),
        }
    }

    /// Advertises our current `loro` `VersionVector` to reconcile any missing deltas.
    pub fn send_version_vector(&self, vv: Vec<u8>) -> P2pResult<()> {
        if vv.is_empty() {
            return Ok(());
        }
        match &self.runtime {
            SessionRoleRuntime::Host { shared } => {
                let st = shared.lock().map_err(|_| P2pError::Closed)?;
                st.broadcast_frame_except(None, SyncFrame::VersionVector { vv });
                Ok(())
            }
            SessionRoleRuntime::Joiner { out_tx, .. } => out_tx
                .send(SyncFrame::VersionVector { vv })
                .map_err(|_| P2pError::Closed),
        }
    }

    /// Host-only: sends a targeted CRDT delta to one specific peer (used for VersionVector catch-up).
    pub fn host_send_crdt_update_to(&self, target_peer_id: &str, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if let SessionRoleRuntime::Host { shared } = &self.runtime
            && let Ok(st) = shared.lock()
            && let Some(peer) = st.peers.get(target_peer_id)
        {
            let _ = peer.tx.send(SyncFrame::CrdtUpdate { bytes });
        }
    }

    /// Host-only: rebroadcasts an accepted peer's CRDT update to all OTHER connected peers.
    pub fn host_relay_crdt_update(&self, from_peer_id: &str, bytes: Vec<u8>) {
        if let SessionRoleRuntime::Host { shared } = &self.runtime
            && let Ok(st) = shared.lock()
        {
            st.broadcast_frame_except(Some(from_peer_id), SyncFrame::CrdtUpdate { bytes });
        }
    }

    /// Host-only: sends an authoritative full snapshot back to a specific peer.
    pub fn host_send_authoritative_snapshot(
        &self,
        target_peer_id: &str,
        bytes: Vec<u8>,
        notice: Option<String>,
    ) {
        if let SessionRoleRuntime::Host { shared } = &self.runtime
            && let Ok(st) = shared.lock()
            && let Some(peer) = st.peers.get(target_peer_id)
        {
            let _ = peer
                .tx
                .send(SyncFrame::AuthoritativeSnapshot { bytes, notice });
        }
    }

    /// Sends a newly embedded `.work` binary asset over a dedicated QUIC unidirectional stream
    /// so large uploads never block real-time CRDT strokes.
    pub fn send_asset_blob(&self, name: String, bytes: Vec<u8>) -> P2pResult<()> {
        if !self.my_role().can_edit() {
            return Err(P2pError::PermissionDenied(
                "View Only peers cannot upload assets.".to_string(),
            ));
        }
        if !is_safe_asset_name(&name) || bytes.len() > MAX_ASSET_BLOB_BYTES {
            return Err(P2pError::Codec("invalid asset name or size".to_string()));
        }
        match &self.runtime {
            SessionRoleRuntime::Host { shared } => {
                let conns = {
                    let st = shared.lock().map_err(|_| P2pError::Closed)?;
                    st.peer_connections_except(None)
                };
                for conn in conns {
                    spawn_send_asset_uni(conn, name.clone(), bytes.clone());
                }
                Ok(())
            }
            SessionRoleRuntime::Joiner { host_conn, .. } => {
                spawn_send_asset_uni(host_conn.clone(), name, bytes);
                Ok(())
            }
        }
    }

    /// Sends a signed Room Chat message via `iroh-gossip` (enforces mute & 500-char / 2 KB cap).
    pub async fn send_chat(&self, raw_text: &str) -> P2pResult<ChatMessage> {
        if self.am_muted() {
            return Err(P2pError::PermissionDenied(
                "You are muted in Room Chat by the host.".to_string(),
            ));
        }
        let packet = make_text_packet(self.display_name.clone(), raw_text)?;
        let (id, text, timestamp_ms) = match &packet {
            ChatPacket::Text {
                id,
                text,
                timestamp_ms,
                ..
            } => (*id, text.clone(), *timestamp_ms),
            _ => unreachable!(),
        };
        let encoded = SignedChatEnvelope::sign_and_encode(&self.secret_key, &packet)?;
        self.gossip_sender
            .broadcast(encoded)
            .await
            .map_err(|e| P2pError::Transport(format!("gossip broadcast failed: {e}")))?;

        let msg = ChatMessage {
            id,
            sender_id: self.my_peer_id.clone(),
            sender_name: self.display_name.clone(),
            text,
            timestamp_ms,
            is_system: false,
        };
        if let Ok(mut cs) = self.chat_state.lock() {
            cs.buffer.push(msg.clone());
        }
        let _ = self.event_tx.send(RoomEvent::ChatReceived(msg.clone()));
        Ok(msg)
    }

    /// Host-only: updates a connected peer's `PermissionTier` live.
    pub fn set_peer_role(&self, peer_id: &str, role: PermissionTier) -> P2pResult<()> {
        let SessionRoleRuntime::Host { shared } = &self.runtime else {
            return Err(P2pError::PermissionDenied(
                "Only the room host can change peer permissions.".to_string(),
            ));
        };
        let clamped = role.clamp_joiner();
        let mut st = shared.lock().map_err(|_| P2pError::Closed)?;
        let Some(peer) = st.peers.get_mut(peer_id) else {
            return Err(P2pError::Transport("peer not found in room".to_string()));
        };
        peer.info.role = clamped;
        let _ = peer.tx.send(SyncFrame::RoleUpdated { role: clamped });
        st.broadcast_roster();
        Ok(())
    }

    /// Host-only: Mutes or unmutes a peer in Room Chat (signed gossip + control stream).
    pub async fn set_peer_muted(&self, peer_id: &str, muted: bool) -> P2pResult<()> {
        let SessionRoleRuntime::Host { shared } = &self.runtime else {
            return Err(P2pError::PermissionDenied(
                "Only the room host can mute peers.".to_string(),
            ));
        };
        {
            let mut st = shared.lock().map_err(|_| P2pError::Closed)?;
            if muted {
                st.muted_peers.insert(peer_id.to_string());
            } else {
                st.muted_peers.remove(peer_id);
            }
            if let Some(peer) = st.peers.get_mut(peer_id) {
                peer.info.muted = muted;
                let _ = peer.tx.send(SyncFrame::ModerationNotice { muted });
            }
            st.broadcast_roster();
        }
        if let Ok(mut cs) = self.chat_state.lock() {
            if muted {
                cs.muted_peers.insert(peer_id.to_string());
            } else {
                cs.muted_peers.remove(peer_id);
            }
        }
        let packet = ChatPacket::Moderation {
            action: if muted {
                ModerationAction::Mute
            } else {
                ModerationAction::Unmute
            },
            target_peer_id: peer_id.to_string(),
            nonce: random_u64(),
        };
        if let Ok(encoded) = SignedChatEnvelope::sign_and_encode(&self.secret_key, &packet) {
            let _ = self.gossip_sender.broadcast(encoded).await;
        }
        Ok(())
    }

    /// Host-only: Kicks & bans a peer from the room immediately.
    pub async fn kick_peer(&self, peer_id: &str, reason: &str) -> P2pResult<()> {
        let SessionRoleRuntime::Host { shared } = &self.runtime else {
            return Err(P2pError::PermissionDenied(
                "Only the room host can kick peers.".to_string(),
            ));
        };
        let kicked_peer = {
            let mut st = shared.lock().map_err(|_| P2pError::Closed)?;
            st.kicked_peers.insert(peer_id.to_string());
            st.muted_peers.insert(peer_id.to_string());
            let removed = st.peers.remove(peer_id);
            st.broadcast_roster();
            removed
        };
        if let Ok(mut cs) = self.chat_state.lock() {
            cs.muted_peers.insert(peer_id.to_string());
            cs.rate_limiter.remove_peer(peer_id);
        }
        if let Some(peer) = kicked_peer {
            let _ = peer.tx.send(SyncFrame::Kicked {
                reason: reason.to_string(),
            });
            tokio::time::sleep(Duration::from_millis(50)).await;
            peer.conn.close(1u32.into(), b"kicked");
        }
        let packet = ChatPacket::Moderation {
            action: ModerationAction::Kick,
            target_peer_id: peer_id.to_string(),
            nonce: random_u64(),
        };
        if let Ok(encoded) = SignedChatEnvelope::sign_and_encode(&self.secret_key, &packet) {
            let _ = self.gossip_sender.broadcast(encoded).await;
        }
        Ok(())
    }

    /// Cleanly tears down all QUIC connections, gossip topics, router tasks, and chat RAM.
    pub async fn shutdown(&self) {
        self.gossip_task.abort();
        match &self.runtime {
            SessionRoleRuntime::Host { shared } => {
                if let Ok(mut st) = shared.lock() {
                    for (_, entry) in st.pending_joins.drain() {
                        let _ = entry.responder.send(false);
                    }
                    for (_, peer) in st.peers.drain() {
                        peer.conn.close(0u32.into(), b"host-closed");
                    }
                }
            }
            SessionRoleRuntime::Joiner {
                host_conn,
                reader_task,
                writer_task,
                uni_task,
                ..
            } => {
                reader_task.abort();
                writer_task.abort();
                uni_task.abort();
                host_conn.close(0u32.into(), b"peer-left");
            }
        }
        if let Ok(mut cs) = self.chat_state.lock() {
            cs.buffer.clear();
            cs.rate_limiter.clear();
        }
        let _ = self.router.shutdown().await;
    }
}

async fn build_endpoint(
    network: NetworkProfile,
    memory_lookup: MemoryLookup,
    device_secret_key: Option<[u8; 32]>,
) -> P2pResult<Endpoint> {
    let mut builder = match network {
        NetworkProfile::Default => Endpoint::builder(presets::N0).address_lookup(memory_lookup),
        NetworkProfile::LoopbackOnly => Endpoint::builder(presets::Minimal)
            .address_lookup(memory_lookup)
            .relay_mode(RelayMode::Disabled),
    };
    if let Some(key_bytes) = device_secret_key {
        builder = builder.secret_key(SecretKey::from_bytes(&key_bytes));
    }
    builder
        .bind()
        .await
        .map_err(|e| P2pError::Transport(format!("failed binding iroh endpoint: {e}")))
}

async fn run_gossip_receive_loop(
    mut receiver: GossipReceiver,
    chat_state: Arc<Mutex<SharedChatState>>,
    event_tx: mpsc::UnboundedSender<RoomEvent>,
    local_mute_slot: Option<(String, Arc<Mutex<bool>>)>,
) {
    while let Some(item) = receiver.next().await {
        let Ok(GossipEvent::Received(msg)) = item else {
            continue;
        };
        let Ok((from_key, packet)) = SignedChatEnvelope::verify_and_decode(&msg.content) else {
            continue;
        };
        let from_id = from_key.to_string();

        match packet {
            ChatPacket::Moderation {
                action,
                target_peer_id,
                ..
            } => {
                // Only honor moderation signed by the room's authoritative Host Ed25519 key!
                let is_host = chat_state
                    .lock()
                    .map(|c| c.host_endpoint_id == from_key)
                    .unwrap_or(false);
                if !is_host {
                    continue;
                }
                if let Ok(mut c) = chat_state.lock() {
                    match action {
                        ModerationAction::Mute | ModerationAction::Kick => {
                            c.muted_peers.insert(target_peer_id.clone());
                        }
                        ModerationAction::Unmute => {
                            c.muted_peers.remove(&target_peer_id);
                        }
                    }
                }
                if let Some((ref my_id, ref slot)) = local_mute_slot
                    && *my_id == target_peer_id
                    && let Ok(mut m) = slot.lock()
                {
                    *m = !matches!(action, ModerationAction::Unmute);
                }
            }
            ChatPacket::Text {
                id,
                sender_name,
                text,
                timestamp_ms,
                ..
            } => {
                let clean_text = sanitize_chat_text(&text);
                if clean_text.is_empty() {
                    continue;
                }
                let allowed = {
                    let Ok(mut c) = chat_state.lock() else {
                        continue;
                    };
                    if c.local_muted || c.muted_peers.contains(&from_id) {
                        false
                    } else {
                        c.rate_limiter.allow(&from_id, Instant::now())
                    }
                };
                if !allowed {
                    continue;
                }
                let chat_msg = ChatMessage {
                    id,
                    sender_id: from_id.clone(),
                    sender_name: sanitize_display_name(&sender_name, &from_id),
                    text: clean_text,
                    timestamp_ms,
                    is_system: false,
                };
                if let Ok(mut c) = chat_state.lock() {
                    c.buffer.push(chat_msg.clone());
                }
                let _ = event_tx.send(RoomEvent::ChatReceived(chat_msg));
            }
        }
    }
}
