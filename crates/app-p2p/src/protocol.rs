use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use iroh::endpoint::{RecvStream, SendStream};
use iroh::{EndpointAddr, SecretKey};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use thiserror::Error;

pub const NOTE_FRIEND_ALPN: &[u8] = b"/meitnerium/note-friend/1";
pub const TICKET_PREFIX: &str = "mtroom1:";
/// Stream-type preamble byte on dedicated QUIC unidirectional streams for binary media assets.
pub const ASSET_UNI_STREAM_TAG: u8 = 0x02;
/// Maximum control/snapshot frame size (32 MB — supports embedded PDFs and `.work` media).
pub const MAX_SYNC_FRAME_BYTES: usize = 32 * 1024 * 1024;
/// Maximum incremental CRDT update size per packet (4 MB).
pub const MAX_UPDATE_FRAME_BYTES: usize = 4 * 1024 * 1024;
/// Maximum single embedded media asset size (20 MB).
pub const MAX_ASSET_BLOB_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_DISPLAY_NAME_CHARS: usize = 40;
/// PBKDF2-HMAC-SHA256 iteration count for room passcode key stretching.
pub const PASSCODE_PBKDF2_ITERATIONS: u32 = 60_000;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Error)]
pub enum P2pError {
    #[error("invalid room ticket: {0}")]
    InvalidTicket(String),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("join rejected by host: {0}")]
    JoinRejected(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("wire codec error: {0}")]
    Codec(String),
    #[error("network transport error: {0}")]
    Transport(String),
    #[error("room session is closed")]
    Closed,
}

pub type P2pResult<T> = Result<T, P2pError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomDocKind {
    Note,
    Work,
}

impl RoomDocKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Work => "work",
        }
    }
}

/// Host-Authoritative permission tiers for Note Friend rooms (`Read-Only` ↔ `Co-Editor` + `Host`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionTier {
    /// Read-only live view + chat; cannot push document mutations.
    ViewOnly,
    /// Full collaborative editing (cannot mute/kick/change roles or room lock).
    #[serde(alias = "contribute")]
    CoEditor,
    /// Room owner with full authority (permission management, Lock/Approval, Mute, Kick, close room).
    Host,
}

impl PermissionTier {
    pub fn can_edit(self) -> bool {
        !matches!(self, Self::ViewOnly)
    }

    pub fn is_host(self) -> bool {
        matches!(self, Self::Host)
    }

    /// Clamps a joiner role so a joiner can never be assigned `Host`.
    pub fn clamp_joiner(self) -> Self {
        match self {
            Self::Host => Self::CoEditor,
            other => other,
        }
    }
}

/// Controls whether authenticated peers enter the room immediately or wait for Host approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinApprovalMode {
    /// Any peer with the valid ticket (and passcode, if set) joins immediately.
    #[default]
    Open,
    /// Peers wait in a knock queue until the Host explicitly clicks Approve or Deny.
    RequireApproval,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingJoinRequest {
    pub peer_id: String,
    pub display_name: String,
    pub requested_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerInfo {
    pub peer_id: String,
    pub display_name: String,
    pub role: PermissionTier,
    pub muted: bool,
}

/// Binary asset payload sent over dedicated QUIC unidirectional streams (`open_uni`)
/// so large media uploads never cause Head-of-Line blocking on live CRDT strokes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetTransfer {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Portable Room Ticket encoded as `mtroom1:<base64url(postcard)>`.
/// Never embeds the plaintext passcode — only `requires_passcode` and a random 16-byte `salt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoomTicket {
    pub doc_kind: RoomDocKind,
    pub room_title: String,
    pub host_addr: EndpointAddr,
    pub gossip_topic: [u8; 32],
    pub requires_passcode: bool,
    pub salt: [u8; 16],
}

impl RoomTicket {
    pub fn encode(&self) -> P2pResult<String> {
        let bytes = postcard::to_stdvec(self).map_err(|e| P2pError::Codec(e.to_string()))?;
        Ok(format!("{TICKET_PREFIX}{}", URL_SAFE_NO_PAD.encode(bytes)))
    }

    pub fn decode(raw: &str) -> P2pResult<Self> {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix(TICKET_PREFIX)
            .ok_or_else(|| P2pError::InvalidTicket("missing 'mtroom1:' prefix".to_string()))?;
        let bytes = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|e| P2pError::InvalidTicket(format!("base64 decode failed: {e}")))?;
        postcard::from_bytes(&bytes)
            .map_err(|e| P2pError::InvalidTicket(format!("ticket payload corrupt: {e}")))
    }
}

/// Derives a 32-byte PSK key from a user passcode and room salt using PBKDF2-HMAC-SHA256
/// (`PASSCODE_PBKDF2_ITERATIONS` rounds) to resist brute-force guessing if a ticket leaks.
pub fn derive_passcode_key(passcode: &str, salt: &[u8; 16]) -> [u8; 32] {
    let base_mac =
        <HmacSha256 as KeyInit>::new_from_slice(passcode.as_bytes()).expect("HMAC accepts any key");

    let mut mac = base_mac.clone();
    mac.update(b"meitnerium-psk-v2:");
    mac.update(salt);
    mac.update(&1u32.to_be_bytes());
    let mut u = [0u8; 32];
    u.copy_from_slice(&mac.finalize().into_bytes());

    let mut acc = u;
    for _ in 1..PASSCODE_PBKDF2_ITERATIONS {
        let mut iter_mac = base_mac.clone();
        iter_mac.update(&u);
        u.copy_from_slice(&iter_mac.finalize().into_bytes());
        for (a, b) in acc.iter_mut().zip(u.iter()) {
            *a ^= *b;
        }
    }
    acc
}

/// Computes `HMAC-SHA256(key, nonce || peer_id_bytes)` for challenge-response authentication.
pub fn compute_auth_tag(key: &[u8; 32], nonce: &[u8; 32], peer_id_bytes: &[u8; 32]) -> [u8; 32] {
    let mut mac = <HmacSha256 as KeyInit>::new_from_slice(key).expect("32-byte HMAC key");
    mac.update(nonce);
    mac.update(peer_id_bytes);
    let result = mac.finalize().into_bytes();
    let mut tag = [0u8; 32];
    tag.copy_from_slice(&result);
    tag
}

/// Verifies `auth_tag` in constant time using `hmac`'s `verify_slice`.
pub fn verify_auth_tag(
    key: &[u8; 32],
    nonce: &[u8; 32],
    peer_id_bytes: &[u8; 32],
    auth_tag: &[u8; 32],
) -> bool {
    let mut mac = <HmacSha256 as KeyInit>::new_from_slice(key).expect("32-byte HMAC key");
    mac.update(nonce);
    mac.update(peer_id_bytes);
    mac.verify_slice(auth_tag).is_ok()
}

pub fn sanitize_display_name(raw: &str, fallback_peer_id: &str) -> String {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DISPLAY_NAME_CHARS)
        .collect();
    if clean.is_empty() {
        let short: String = fallback_peer_id.chars().take(8).collect();
        format!("Peer-{short}")
    } else {
        clean
    }
}

pub fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains("..")
}

pub fn random_bytes_32() -> [u8; 32] {
    SecretKey::generate().to_bytes()
}

pub fn random_bytes_16() -> [u8; 16] {
    let b = random_bytes_32();
    let mut out = [0u8; 16];
    out.copy_from_slice(&b[..16]);
    out
}

pub fn random_u64() -> u64 {
    let b = random_bytes_32();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Frames exchanged on the Host-Authoritative Star Topology QUIC bi-directional control/sync stream.
/// Large media assets are sent separately on dedicated QUIC unidirectional streams (`AssetTransfer`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SyncFrame {
    /// Step 1 (Host -> Joiner): fresh challenge nonce for optional PSK HMAC auth.
    Challenge {
        nonce: [u8; 32],
        requires_passcode: bool,
        doc_kind: RoomDocKind,
        room_title: String,
    },
    /// Step 2 (Joiner -> Host): display name + optional HMAC-SHA256 proof.
    JoinRequest {
        display_name: String,
        auth_tag: Option<[u8; 32]>,
    },
    /// Step 2.5 (Host -> Joiner): authentication passed; waiting for Host approval.
    JoinPending,
    /// Step 3a (Host -> Joiner): accepted with full initial Loro snapshot & embedded binary assets.
    JoinAccepted {
        assigned_role: PermissionTier,
        doc_kind: RoomDocKind,
        room_title: String,
        initial_crdt_snapshot: Vec<u8>,
        embedded_pdf: Option<Vec<u8>>,
        work_assets: Vec<(String, Vec<u8>)>,
        peers: Vec<PeerInfo>,
    },
    /// Step 3b (Host -> Joiner): rejected (bad passcode, locked room, declined, or kicked/banned).
    JoinRejected {
        reason: String,
    },
    /// Incremental `loro` CRDT update bytes (Joiner -> Host, Host -> Joiners).
    CrdtUpdate {
        bytes: Vec<u8>,
    },
    /// Encoded `loro` `VersionVector` exchanged periodically to guarantee zero missed deltas.
    VersionVector {
        vv: Vec<u8>,
    },
    /// Full authoritative `loro` CRDT snapshot pushed by Host.
    AuthoritativeSnapshot {
        bytes: Vec<u8>,
        notice: Option<String>,
    },
    /// Authoritative peer list + roles + mute states broadcast by Host.
    PeerRoster {
        peers: Vec<PeerInfo>,
    },
    /// Host changed this peer's permission tier.
    RoleUpdated {
        role: PermissionTier,
    },
    /// Host muted or unmuted this peer in Room Chat.
    ModerationNotice {
        muted: bool,
    },
    /// Host kicked this peer from the room.
    Kicked {
        reason: String,
    },
}

/// Writes a 4-byte big-endian length-prefixed `postcard` frame onto a QUIC `SendStream`.
pub async fn write_frame<T: Serialize>(
    send: &mut SendStream,
    frame: &T,
    max_bytes: usize,
) -> P2pResult<()> {
    let payload = postcard::to_stdvec(frame).map_err(|e| P2pError::Codec(e.to_string()))?;
    if payload.len() > max_bytes {
        return Err(P2pError::Codec(format!(
            "frame size {} exceeds limit {}",
            payload.len(),
            max_bytes
        )));
    }
    let len_bytes = (payload.len() as u32).to_be_bytes();
    send.write_all(&len_bytes)
        .await
        .map_err(|e| P2pError::Transport(e.to_string()))?;
    send.write_all(&payload)
        .await
        .map_err(|e| P2pError::Transport(e.to_string()))?;
    Ok(())
}

/// Reads a 4-byte big-endian length-prefixed `postcard` frame from a QUIC `RecvStream`.
/// Returns `Ok(None)` on clean EOF.
pub async fn read_frame<T: DeserializeOwned>(
    recv: &mut RecvStream,
    max_bytes: usize,
) -> P2pResult<Option<T>> {
    let mut len_buf = [0u8; 4];
    match recv.read_exact(&mut len_buf).await {
        Ok(()) => {}
        Err(iroh::endpoint::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(P2pError::Transport(e.to_string())),
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > max_bytes {
        return Err(P2pError::Codec(format!(
            "invalid incoming frame length {len} (limit {max_bytes})"
        )));
    }
    let mut payload = vec![0u8; len];
    recv.read_exact(&mut payload)
        .await
        .map_err(|e| P2pError::Transport(e.to_string()))?;
    let decoded = postcard::from_bytes(&payload).map_err(|e| P2pError::Codec(e.to_string()))?;
    Ok(Some(decoded))
}
