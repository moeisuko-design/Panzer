use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};

use crate::protocol::{P2pError, P2pResult, random_u64};

/// Per SPEC: cap single chat packet at 2 KB and message text at 500 chars.
pub const MAX_CHAT_PACKET_BYTES: usize = 2048;
pub const MAX_CHAT_TEXT_CHARS: usize = 500;
/// Per SPEC: ephemeral RAM-only ring buffer capped at 200 recent messages.
pub const MAX_CHAT_BUFFER_LEN: usize = 200;
/// Per SPEC: local rate limiter drops >5 messages per 3-second sliding window per peer.
pub const RATE_LIMIT_MAX_MSGS: usize = 5;
pub const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModerationAction {
    Mute,
    Unmute,
    Kick,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: u64,
    pub sender_id: String,
    pub sender_name: String,
    pub text: String,
    pub timestamp_ms: i64,
    pub is_system: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChatPacket {
    Text {
        id: u64,
        sender_name: String,
        text: String,
        timestamp_ms: i64,
        nonce: u64,
    },
    /// Signed by Host's Ed25519 key; ignored if `from != host_endpoint_id`.
    Moderation {
        action: ModerationAction,
        target_peer_id: String,
        nonce: u64,
    },
}

/// Ed25519-signed wire envelope broadcast over `iroh-gossip` so peers cannot spoof sender IDs
/// or forge Host moderation actions.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedChatEnvelope {
    pub from: PublicKey,
    pub payload: Vec<u8>,
    pub signature: Vec<u8>,
}

impl SignedChatEnvelope {
    pub fn sign_and_encode(secret_key: &SecretKey, packet: &ChatPacket) -> P2pResult<Bytes> {
        let payload = postcard::to_stdvec(packet).map_err(|e| P2pError::Codec(e.to_string()))?;
        let sig = secret_key.sign(&payload);
        let env = Self {
            from: secret_key.public(),
            payload,
            signature: sig.to_bytes().to_vec(),
        };
        let encoded = postcard::to_stdvec(&env).map_err(|e| P2pError::Codec(e.to_string()))?;
        if encoded.len() > MAX_CHAT_PACKET_BYTES {
            return Err(P2pError::Codec(format!(
                "chat packet size {} exceeds {MAX_CHAT_PACKET_BYTES} byte limit",
                encoded.len()
            )));
        }
        Ok(Bytes::from(encoded))
    }

    pub fn verify_and_decode(raw: &[u8]) -> P2pResult<(PublicKey, ChatPacket)> {
        if raw.len() > MAX_CHAT_PACKET_BYTES {
            return Err(P2pError::Codec("chat packet exceeds 2 KB limit".to_string()));
        }
        let env: Self = postcard::from_bytes(raw).map_err(|e| P2pError::Codec(e.to_string()))?;
        let sig_bytes: [u8; Signature::LENGTH] = env
            .signature
            .as_slice()
            .try_into()
            .map_err(|_| P2pError::AuthFailed("invalid Ed25519 signature length".to_string()))?;
        let sig = Signature::from_bytes(&sig_bytes);
        env.from
            .verify(&env.payload, &sig)
            .map_err(|e| P2pError::AuthFailed(format!("invalid chat signature: {e}")))?;
        let packet: ChatPacket =
            postcard::from_bytes(&env.payload).map_err(|e| P2pError::Codec(e.to_string()))?;
        Ok((env.from, packet))
    }
}

pub fn sanitize_chat_text(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(MAX_CHAT_TEXT_CHARS)
        .collect()
}

pub fn make_text_packet(sender_name: String, raw_text: &str) -> P2pResult<ChatPacket> {
    let text = sanitize_chat_text(raw_text);
    if text.is_empty() {
        return Err(P2pError::Codec("chat message cannot be empty".to_string()));
    }
    Ok(ChatPacket::Text {
        id: random_u64(),
        sender_name,
        text,
        timestamp_ms: unix_now_ms(),
        nonce: random_u64(),
    })
}

/// Sliding-window anti-spam rate limiter per peer (5 messages / 3 seconds).
#[derive(Debug, Default)]
pub struct ChatRateLimiter {
    windows: HashMap<String, VecDeque<Instant>>,
}

impl ChatRateLimiter {
    pub fn allow(&mut self, peer_id: &str, now: Instant) -> bool {
        let queue = self.windows.entry(peer_id.to_string()).or_default();
        while let Some(&front) = queue.front() {
            if now.duration_since(front) > RATE_LIMIT_WINDOW {
                queue.pop_front();
            } else {
                break;
            }
        }
        if queue.len() >= RATE_LIMIT_MAX_MSGS {
            return false;
        }
        queue.push_back(now);
        true
    }

    pub fn remove_peer(&mut self, peer_id: &str) {
        self.windows.remove(peer_id);
    }

    pub fn clear(&mut self) {
        self.windows.clear();
    }
}

/// Ephemeral RAM-only ring buffer (`VecDeque`) for Room Chat messages.
#[derive(Debug, Default)]
pub struct ChatRingBuffer {
    messages: VecDeque<ChatMessage>,
}

impl ChatRingBuffer {
    pub fn push(&mut self, msg: ChatMessage) {
        while self.messages.len() >= MAX_CHAT_BUFFER_LEN {
            self.messages.pop_front();
        }
        self.messages.push_back(msg);
    }

    pub fn snapshot(&self) -> Vec<ChatMessage> {
        self.messages.iter().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn clear(&mut self) {
        self.messages.clear();
    }
}

pub fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
