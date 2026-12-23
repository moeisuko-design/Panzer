//! Shared P2P transport (`iroh 1.7`), Room Tickets with HMAC-SHA256 PSK auth,
//! Host-Authoritative Star Topology for Note Friend (`loro` CRDT sync + Permission Tiers),
//! and signed `iroh-gossip` Room Chat with anti-spam rate limiting and Host Mute / Kick.

pub mod chat;
pub mod protocol;
pub mod session;

pub use chat::{
    ChatMessage, ChatPacket, ChatRateLimiter, ChatRingBuffer, MAX_CHAT_BUFFER_LEN,
    MAX_CHAT_PACKET_BYTES, MAX_CHAT_TEXT_CHARS, ModerationAction, SignedChatEnvelope,
    sanitize_chat_text,
};
pub use protocol::{
    NOTE_FRIEND_ALPN, P2pError, P2pResult, PeerInfo, PermissionTier, RoomDocKind, RoomTicket,
    SyncFrame, TICKET_PREFIX, compute_auth_tag, derive_passcode_key, sanitize_display_name,
    verify_auth_tag,
};
pub use session::{
    HostRoomConfig, InitialSyncState, JoinRoomConfig, NetworkProfile, NoteFriendSession, RoomEvent,
    SnapshotProvider,
};

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use iroh::SecretKey;

    use super::*;

    #[test]
    fn room_ticket_roundtrips_and_hmac_psk_verifies_strictly() {
        let secret = SecretKey::generate();
        let addr = iroh::EndpointAddr::new(secret.public());
        let salt = [7u8; 16];
        let ticket = RoomTicket {
            doc_kind: RoomDocKind::Work,
            room_title: "Physics Lab".to_string(),
            host_addr: addr,
            gossip_topic: [42u8; 32],
            requires_passcode: true,
            salt,
        };

        let encoded = ticket.encode().expect("encode ticket");
        assert!(encoded.starts_with(TICKET_PREFIX));
        let decoded = RoomTicket::decode(&encoded).expect("decode ticket");
        assert_eq!(decoded, ticket);

        let key = derive_passcode_key("study-2026", &salt);
        let wrong_key = derive_passcode_key("wrong-pass", &salt);
        let nonce = [99u8; 32];
        let peer_bytes = *secret.public().as_bytes();
        let tag = compute_auth_tag(&key, &nonce, &peer_bytes);

        assert!(verify_auth_tag(&key, &nonce, &peer_bytes, &tag));
        assert!(!verify_auth_tag(&wrong_key, &nonce, &peer_bytes, &tag));
        assert!(!verify_auth_tag(&key, &[1u8; 32], &peer_bytes, &tag));
    }

    #[test]
    fn signed_chat_envelope_rate_limiter_and_ring_buffer_enforce_limits() {
        let key = SecretKey::generate();
        let pkt = chat::make_text_packet("Alice".into(), "Hello Note Friend!").expect("packet");
        let bytes = SignedChatEnvelope::sign_and_encode(&key, &pkt).expect("sign");
        let (from, decoded) = SignedChatEnvelope::verify_and_decode(&bytes).expect("verify");
        assert_eq!(from, key.public());
        assert!(matches!(decoded, ChatPacket::Text { text, .. } if text == "Hello Note Friend!"));

        // Tampering with signed payload must fail verification
        let mut tampered = bytes.to_vec();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        assert!(SignedChatEnvelope::verify_and_decode(&tampered).is_err());

        // Rate limiter allows 5 messages / 3s and drops the 6th
        let mut rl = ChatRateLimiter::default();
        let t0 = Instant::now();
        for _ in 0..5 {
            assert!(rl.allow("peerA", t0));
        }
        assert!(!rl.allow("peerA", t0 + Duration::from_millis(500)));
        assert!(rl.allow("peerA", t0 + Duration::from_secs(4)));

        // Ring buffer caps at MAX_CHAT_BUFFER_LEN (200)
        let mut ring = ChatRingBuffer::default();
        for i in 0..250u64 {
            ring.push(ChatMessage {
                id: i,
                sender_id: "a".into(),
                sender_name: "Alice".into(),
                text: format!("msg {i}"),
                timestamp_ms: i as i64,
                is_system: false,
            });
        }
        assert_eq!(ring.len(), MAX_CHAT_BUFFER_LEN);
        assert_eq!(ring.snapshot().first().unwrap().id, 50);
    }

    #[tokio::test]
    async fn iroh_loopback_host_join_auth_permissions_crdt_gossip_mute_and_kick() {
        let provider: SnapshotProvider = Arc::new(|| InitialSyncState {
            room_title: "Calculus Study".to_string(),
            crdt_snapshot: b"initial-loro-snapshot".to_vec(),
            embedded_pdf: Some(b"%PDF-1.4\n%%EOF".to_vec()),
            work_assets: vec![],
        });

        let (host, mut host_rx) = NoteFriendSession::host(HostRoomConfig {
            doc_kind: RoomDocKind::Note,
            room_title: "Calculus Study".to_string(),
            display_name: "HostAlice".to_string(),
            passcode: Some("secret42".to_string()),
            default_join_role: PermissionTier::Contribute,
            network: NetworkProfile::LoopbackOnly,
            snapshot_provider: provider,
        })
        .await
        .expect("start host room");

        // 1) Wrong passcode MUST be rejected cleanly!
        let bad_join = NoteFriendSession::join(JoinRoomConfig {
            ticket: host.ticket.clone(),
            display_name: "Intruder".to_string(),
            passcode: Some("wrong".to_string()),
            network: NetworkProfile::LoopbackOnly,
        })
        .await;
        match bad_join {
            Err(P2pError::JoinRejected(_)) => {}
            Err(other) => panic!("expected JoinRejected, got Err({other:?})"),
            Ok(_) => panic!("expected JoinRejected, got Ok"),
        }

        // 2) Legitimate Joiner connects with correct passcode & receives initial CRDT snapshot + PDF
        let (joiner, mut joiner_rx) = NoteFriendSession::join(JoinRoomConfig {
            ticket: host.ticket.clone(),
            display_name: "Bob".to_string(),
            passcode: Some("secret42".to_string()),
            network: NetworkProfile::LoopbackOnly,
        })
        .await
        .expect("bob join");

        let joined_ev = tokio::time::timeout(Duration::from_secs(5), joiner_rx.recv())
            .await
            .expect("join event timeout")
            .expect("join event");
        match joined_ev {
            RoomEvent::Joined {
                assigned_role,
                initial_crdt_snapshot,
                embedded_pdf,
                ..
            } => {
                assert_eq!(assigned_role, PermissionTier::Contribute);
                assert_eq!(initial_crdt_snapshot, b"initial-loro-snapshot");
                assert!(embedded_pdf.is_some());
            }
            other => panic!("expected Joined, got {other:?}"),
        }

        // 3) Joiner sends CRDT update -> Host receives it
        joiner
            .send_crdt_update(b"bob-stroke-delta".to_vec())
            .expect("bob send update");
        let mut host_got_delta = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), host_rx.recv()).await
                && let RoomEvent::RemoteCrdtUpdate { bytes, .. } = ev
                && bytes == b"bob-stroke-delta"
            {
                host_got_delta = true;
                break;
            }
        }
        assert!(host_got_delta, "host should receive Bob's CRDT delta");

        // 4) Host demotes Bob to ViewOnly -> Bob cannot send edits
        host.set_peer_role(&joiner.my_peer_id, PermissionTier::ViewOnly)
            .expect("set view only");
        let role_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < role_deadline && joiner.my_role() != PermissionTier::ViewOnly {
            let _ = tokio::time::timeout(Duration::from_millis(200), joiner_rx.recv()).await;
        }
        assert_eq!(joiner.my_role(), PermissionTier::ViewOnly);
        assert!(matches!(
            joiner.send_crdt_update(b"blocked".to_vec()),
            Err(P2pError::PermissionDenied(_))
        ));

        // 5) Signed iroh-gossip Room Chat: Host sends -> Bob receives!
        tokio::time::sleep(Duration::from_millis(150)).await;
        host.send_chat("Welcome to Calculus!").await.expect("host chat");
        let mut bob_got_chat = false;
        let chat_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < chat_deadline {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(400), joiner_rx.recv()).await
                && let RoomEvent::ChatReceived(msg) = ev
                && msg.text == "Welcome to Calculus!"
            {
                bob_got_chat = true;
                break;
            }
        }
        assert!(bob_got_chat, "Bob should receive Host's signed gossip chat");

        // 6) Host mutes Bob -> Bob cannot send chat
        host.set_peer_muted(&joiner.my_peer_id, true)
            .await
            .expect("mute bob");
        let mute_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < mute_deadline && !joiner.am_muted() {
            let _ = tokio::time::timeout(Duration::from_millis(200), joiner_rx.recv()).await;
        }
        assert!(joiner.am_muted());
        assert!(matches!(
            joiner.send_chat("spam").await,
            Err(P2pError::PermissionDenied(_))
        ));

        // 7) Host kicks Bob -> Bob receives Disconnected and cannot rejoin!
        host.kick_peer(&joiner.my_peer_id, "Removed for testing")
            .await
            .expect("kick bob");
        let mut bob_kicked = false;
        let kick_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < kick_deadline {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(400), joiner_rx.recv()).await
                && let RoomEvent::Disconnected { reason } = ev
                && reason.contains("Removed for testing")
            {
                bob_kicked = true;
                break;
            }
        }
        assert!(bob_kicked, "Bob should receive Kicked disconnect event");

        joiner.shutdown().await;
        host.shutdown().await;
    }
}
