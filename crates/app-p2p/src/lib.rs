//! Shared P2P transport (`iroh 1.7`), Room Tickets with PBKDF2 + HMAC-SHA256 PSK auth,
//! Host-Authoritative Star Topology for Note Friend (`loro` CRDT sync + Read-Only / Co-Editor + Lock & Host Approval),
//! dedicated QUIC unidirectional asset streams, and signed `iroh-gossip` Room Chat with Host Mute / Kick.

pub mod chat;
pub mod protocol;
pub mod session;

pub use chat::{
    ChatMessage, ChatPacket, ChatRateLimiter, ChatRingBuffer, MAX_CHAT_BUFFER_LEN,
    MAX_CHAT_PACKET_BYTES, MAX_CHAT_TEXT_CHARS, ModerationAction, SignedChatEnvelope,
    sanitize_chat_text,
};
pub use protocol::{
    ASSET_UNI_STREAM_TAG, AssetTransfer, JoinApprovalMode, MAX_ASSET_BLOB_BYTES, NOTE_FRIEND_ALPN,
    P2pError, P2pResult, PeerInfo, PendingJoinRequest, PermissionTier, RoomDocKind, RoomTicket,
    SyncFrame, TICKET_PREFIX, compute_auth_tag, derive_passcode_key, is_safe_asset_name,
    random_bytes_32, sanitize_display_name, verify_auth_tag,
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
    fn room_ticket_roundtrips_and_pbkdf2_hmac_psk_verifies_strictly() {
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
        let key_again = derive_passcode_key("study-2026", &salt);
        assert_eq!(key, key_again);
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

        let mut tampered = bytes.to_vec();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        assert!(SignedChatEnvelope::verify_and_decode(&tampered).is_err());

        let mut rl = ChatRateLimiter::default();
        let t0 = Instant::now();
        for _ in 0..5 {
            assert!(rl.allow("peerA", t0));
        }
        assert!(!rl.allow("peerA", t0 + Duration::from_millis(500)));
        assert!(rl.allow("peerA", t0 + Duration::from_secs(4)));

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
    async fn iroh_loopback_auth_approval_lock_uni_asset_device_key_ban_and_gossip() {
        let host_key = random_bytes_32();
        let bob_key = random_bytes_32();
        let carol_key = random_bytes_32();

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
            default_join_role: PermissionTier::CoEditor,
            approval_mode: JoinApprovalMode::RequireApproval,
            device_secret_key: Some(host_key),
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
            device_secret_key: Some(carol_key),
            network: NetworkProfile::LoopbackOnly,
        })
        .await;
        match bad_join {
            Err(P2pError::JoinRejected(_)) => {}
            Err(other) => panic!("expected JoinRejected, got Err({other:?})"),
            Ok(_) => panic!("expected JoinRejected, got Ok"),
        }

        // 2) Host Approval Gate: Carol knocks -> Host declines -> JoinRejected!
        let ticket_for_carol = host.ticket.clone();
        let carol_task = tokio::spawn(async move {
            NoteFriendSession::join(JoinRoomConfig {
                ticket: ticket_for_carol,
                display_name: "Carol".to_string(),
                passcode: Some("secret42".to_string()),
                device_secret_key: Some(carol_key),
                network: NetworkProfile::LoopbackOnly,
            })
            .await
        });

        let carol_peer_id = loop {
            let ev = tokio::time::timeout(Duration::from_secs(5), host_rx.recv())
                .await
                .expect("wait pending carol")
                .expect("event");
            if let RoomEvent::PendingJoinsChanged { pending } = ev
                && let Some(req) = pending.first()
            {
                break req.peer_id.clone();
            }
        };
        host.respond_join_request(&carol_peer_id, false)
            .expect("decline carol");
        let carol_res = carol_task.await.expect("carol task");
        assert!(matches!(carol_res, Err(P2pError::JoinRejected(_))));

        // 3) Host Approval Gate: Bob knocks -> Host approves -> Bob enters!
        let ticket_for_bob = host.ticket.clone();
        let bob_task = tokio::spawn(async move {
            NoteFriendSession::join(JoinRoomConfig {
                ticket: ticket_for_bob,
                display_name: "Bob".to_string(),
                passcode: Some("secret42".to_string()),
                device_secret_key: Some(bob_key),
                network: NetworkProfile::LoopbackOnly,
            })
            .await
        });

        let bob_pending_id = loop {
            let ev = tokio::time::timeout(Duration::from_secs(5), host_rx.recv())
                .await
                .expect("wait pending bob")
                .expect("event");
            if let RoomEvent::PendingJoinsChanged { pending } = ev
                && let Some(req) = pending.first()
            {
                break req.peer_id.clone();
            }
        };
        host.respond_join_request(&bob_pending_id, true)
            .expect("approve bob");
        let (joiner, mut joiner_rx) = bob_task.await.expect("bob task").expect("bob join");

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
                assert_eq!(assigned_role, PermissionTier::CoEditor);
                assert_eq!(initial_crdt_snapshot, b"initial-loro-snapshot");
                assert!(embedded_pdf.is_some());
            }
            other => panic!("expected Joined, got {other:?}"),
        }

        // 4) Lock Room blocks new joiners immediately (even with valid passcode!)
        host.set_room_locked(true).expect("lock room");
        let locked_join = NoteFriendSession::join(JoinRoomConfig {
            ticket: host.ticket.clone(),
            display_name: "LateCarol".to_string(),
            passcode: Some("secret42".to_string()),
            device_secret_key: Some(carol_key),
            network: NetworkProfile::LoopbackOnly,
        })
        .await;
        assert!(matches!(locked_join, Err(P2pError::JoinRejected(_))));
        host.set_room_locked(false).expect("unlock room");

        // 5) Dedicated QUIC Uni-stream AssetBlob + Bi-stream CRDT update both arrive cleanly!
        joiner
            .send_asset_blob("photo_test.png".into(), vec![0x89, 0x50, 0x4E, 0x47, 1, 2, 3])
            .expect("send asset uni");
        joiner
            .send_crdt_update(b"bob-stroke-delta".to_vec())
            .expect("bob send update");
        let mut host_got_delta = false;
        let mut host_got_asset = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !(host_got_delta && host_got_asset) {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(400), host_rx.recv()).await
            {
                match ev {
                    RoomEvent::RemoteCrdtUpdate { bytes, .. } if bytes == b"bob-stroke-delta" => {
                        host_got_delta = true;
                    }
                    RoomEvent::RemoteAssetBlob { name, bytes }
                        if name == "photo_test.png" && bytes.len() == 7 =>
                    {
                        host_got_asset = true;
                    }
                    _ => {}
                }
            }
        }
        assert!(host_got_delta, "host should receive Bob's CRDT delta");
        assert!(host_got_asset, "host should receive Bob's uni-stream asset");

        // 6) Host demotes Bob to ViewOnly -> Bob cannot send edits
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

        // 7) Signed iroh-gossip Room Chat: Host sends -> Bob receives!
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

        // 8) Host mutes Bob -> Bob cannot send chat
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

        // 9) Host kicks Bob -> Bob receives Disconnected AND cannot rejoin with the same persistent device key!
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

        let bob_rejoin = NoteFriendSession::join(JoinRoomConfig {
            ticket: host.ticket.clone(),
            display_name: "BobReturning".to_string(),
            passcode: Some("secret42".to_string()),
            device_secret_key: Some(bob_key),
            network: NetworkProfile::LoopbackOnly,
        })
        .await;
        assert!(
            matches!(bob_rejoin, Err(P2pError::JoinRejected(_))),
            "kicked peer with persistent device key must stay banned on rejoin"
        );

        host.shutdown().await;
    }
}
