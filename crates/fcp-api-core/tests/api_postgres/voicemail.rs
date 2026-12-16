//! Voicemail — mailboxes, messages, greetings — and prompts, route by
//! route (docs/DEEP_TESTING.md D3b). Speech comes from a stand-in TTS
//! service on loopback, spoken to as the node speaks to `fcp-tts-server`.

use super::*;
use fcp_core::storage::VoicemailStore;

/// A TTS service that answers every text with a short WAV, and one
/// containing "unspeakable" with a 500. What it was asked to say is kept.
async fn stand_in_tts() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    use axum::routing::post;
    let said: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let heard = Arc::clone(&said);
    let router = Router::new().route(
        "/v1/synthesize",
        post(move |axum::Json(body): axum::Json<Value>| {
            let heard = Arc::clone(&heard);
            async move {
                let text = body["text"].as_str().unwrap_or_default().to_string();
                heard.lock().unwrap().push(text.clone());
                if text.contains("unspeakable") {
                    return (StatusCode::INTERNAL_SERVER_ERROR, Vec::new());
                }
                (StatusCode::OK, wav_bytes(800))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://127.0.0.1:{port}"), said)
}

impl App {
    /// The app speaking through the stand-in TTS at `url`.
    async fn with_tts(mut self, url: &str) -> Self {
        let tts = fcp_media::tts::TtsService::new(fcp_media::tts::TtsConfig {
            provider: fcp_media::tts::TtsProviderConfig::Remote {
                url: url.to_string(),
                auth_token: "tts-token".to_string(),
                provider: None,
                tenant_id: None,
            },
            cache_dir: self._dir.path().join("tts-cache"),
            cache_max_size_mb: 10,
            default_language: "en-US".to_string(),
            default_voice: None,
        })
        .await
        .expect("TTS service");
        // The same server's recognition (docs/TENANT_RECOGNITION.md R2b).
        let stt = fcp_media::stt::SttService::new(fcp_media::stt::SttConfig {
            provider: fcp_media::stt::SttProviderConfig::Remote {
                url: url.to_string(),
                auth_token: "tts-token".to_string(),
                provider: None,
            },
            language: "en-US".to_string(),
        })
        .await
        .expect("STT service");
        self.state = self
            .state
            .clone()
            .with_tts_service(Arc::new(tts))
            .with_stt_service(Arc::new(stt));
        self.router = create_router(self.state.clone(), &test_api_config());
        self
    }

    /// A mailbox for `username` (made here) on a number of its own: the
    /// user's id and the mailbox's.
    async fn user_with_mailbox(&self, username: &str, e164: &str) -> (String, String) {
        let user = self.create_user_with_role(username, "end_user").await;
        let number = self
            .admin(
                Method::POST,
                "/api/v1/phone-numbers",
                Some(json!({ "e164": e164, "tenant_id": self.tenant_a })),
            )
            .await;
        assert_eq!(number.status, StatusCode::CREATED, "{}", number.text);
        let binding = self
            .admin(
                Method::POST,
                "/api/v1/line-bindings",
                Some(
                    json!({ "phone_number_id": number.json["id"], "owner_user_id": user,
                             "binding_type": "user", "tenant_id": self.tenant_a }),
                ),
            )
            .await;
        assert_eq!(binding.status, StatusCode::CREATED, "{}", binding.text);
        let mailbox = self
            .admin(
                Method::POST,
                "/api/v1/voicemail/mailboxes",
                Some(json!({ "tenant_id": self.tenant_a, "user_id": user,
                             "line_binding_id": binding.json["id"], "pin": "4829" })),
            )
            .await;
        assert_eq!(mailbox.status, StatusCode::CREATED, "{}", mailbox.text);
        (user, mailbox.json["id"].as_str().unwrap().to_string())
    }

    /// A message left in `mailbox`, its audio on disk.
    async fn leave_message(&self, mailbox: &str, caller: &str) -> fcp_core::VoicemailMessage {
        let path = self._dir.path().join(format!("{}.wav", Uuid::new_v4()));
        std::fs::write(&path, wav_bytes(1600)).unwrap();
        let message = fcp_core::VoicemailMessage::new(mailbox.to_string(), caller.into(), 2, path);
        self.storage.put_message(message.clone()).await.unwrap();
        message
    }
}

/// The counts the last `voicemail.mwi_updated` for `mailbox` carried.
async fn announced(events: &mut fcp_events::EventStream, mailbox: &str) -> (u32, u32) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, events.next()).await {
            Ok(Some(PlatformEvent::Voicemail(fcp_events::VoicemailEvent::MwiUpdated {
                mailbox_id,
                new_messages,
                old_messages,
                ..
            }))) if mailbox_id == mailbox => return (new_messages, old_messages),
            Ok(Some(_)) => continue,
            _ => panic!("no voicemail.mwi_updated for {mailbox}"),
        }
    }
}

/// An administrator lists the tenant's mailboxes, turns one on, reads its
/// messages and marks them; each mark tells message waiting the counts.
/// Another tenant's are not found.
#[tokio::test]
async fn an_administrator_reads_and_marks_a_mailboxs_messages() {
    let app = require_app!();
    let (_, mailbox) = app.user_with_mailbox("vera", "+15550010001").await;
    let (_, other) = app.user_with_mailbox("walt", "+15550010002").await;
    let first = app.leave_message(&mailbox, "+15550020001").await;
    let second = app.leave_message(&mailbox, "+15550020002").await;
    app.leave_message(&other, "+15550020003").await;

    let listed = app
        .admin(Method::GET, "/api/v1/voicemail/mailboxes", None)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(listed.json.as_array().unwrap().len(), 2, "{}", listed.text);
    let in_b = app
        .admin_in(
            app.tenant_b,
            Method::GET,
            "/api/v1/voicemail/mailboxes",
            None,
        )
        .await;
    assert_eq!(in_b.json, json!([]), "{}", in_b.text);

    let off = app
        .admin(
            Method::POST,
            &format!("/api/v1/voicemail/mailboxes/{mailbox}/disable"),
            None,
        )
        .await;
    assert_eq!(off.json["enabled"], false, "{}", off.text);
    let on = app
        .admin(
            Method::POST,
            &format!("/api/v1/voicemail/mailboxes/{mailbox}/enable"),
            None,
        )
        .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text);
    assert_eq!(on.json["enabled"], true, "{}", on.text);

    let messages = app
        .admin(
            Method::GET,
            &format!("/api/v1/voicemail/mailboxes/{mailbox}/messages"),
            None,
        )
        .await;
    assert_eq!(messages.status, StatusCode::OK, "{}", messages.text);
    let ids: Vec<&str> = messages
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2, "{}", messages.text);
    assert!(ids.contains(&first.id.as_str()) && ids.contains(&second.id.as_str()));

    let path = format!("/api/v1/voicemail/messages/{}", first.id);
    let got = app.admin(Method::GET, &path, None).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.text);
    assert_eq!(got.json["caller"], "+15550020001");
    assert_eq!(got.json["status"], "new");

    let mut events = fcp_events::EventSubscriber::subscribe(
        app.event_bus.as_ref(),
        fcp_events::EventFilter::new(),
    )
    .await
    .unwrap();
    let heard = app
        .admin(Method::PUT, &path, Some(json!({ "status": "heard" })))
        .await;
    assert_eq!(heard.status, StatusCode::OK, "{}", heard.text);
    assert_eq!(heard.json["status"], "heard");
    assert_eq!(announced(&mut events, &mailbox).await, (1, 1));
    let saved = app
        .admin(
            Method::PUT,
            &format!("/api/v1/voicemail/messages/{}", second.id),
            Some(json!({ "status": "saved" })),
        )
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert_eq!(announced(&mut events, &mailbox).await, (0, 2));
    let bad = app
        .admin(Method::PUT, &path, Some(json!({ "status": "lost" })))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    let deleted = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.text);
    assert_eq!(announced(&mut events, &mailbox).await, (0, 1));

    // Tenant B reaches none of it.
    for (method, path, body) in [
        (
            Method::GET,
            format!("/api/v1/voicemail/mailboxes/{mailbox}/messages"),
            None,
        ),
        (
            Method::POST,
            format!("/api/v1/voicemail/mailboxes/{mailbox}/enable"),
            None,
        ),
        (
            Method::GET,
            format!("/api/v1/voicemail/messages/{}", second.id),
            None,
        ),
        (
            Method::PUT,
            format!("/api/v1/voicemail/messages/{}", second.id),
            Some(json!({ "status": "new" })),
        ),
    ] {
        let res = app
            .admin_in(app.tenant_b, method.clone(), &path, body)
            .await;
        assert_eq!(
            res.status,
            StatusCode::NOT_FOUND,
            "{method} {path}: {}",
            res.text
        );
    }
    app.finish().await;
}

/// A mailbox's PIN is checked against the tenant's policy and kept hashed, whoever sets
/// it; a caller at the phone still gets in with it.
#[tokio::test]
async fn a_mailbox_pin_is_checked_and_kept_hashed() {
    let app = require_app!();
    let (_, mailbox) = app.user_with_mailbox("pia", "+15550010011").await;
    let stored = app.storage.get_mailbox(&mailbox).await.unwrap().unwrap();
    assert!(stored.pin.starts_with("$2"), "hashed when made");
    assert!(stored.verify_pin("4829"));

    let jwt = session(&app, "pia").await;
    for pin in ["12", "12ab", "123456789", ""] {
        let res = app
            .send_as(
                &jwt,
                Method::PUT,
                "/api/v1/me/voicemail",
                Some(json!({ "pin": pin })),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{pin:?}: {}", res.text);
        let res = app
            .admin(
                Method::PUT,
                &format!("/api/v1/voicemail/mailboxes/{mailbox}"),
                Some(json!({ "pin": pin })),
            )
            .await;
        assert_eq!(
            res.status,
            StatusCode::BAD_REQUEST,
            "admin {pin:?}: {}",
            res.text
        );
    }
    let set = app
        .send_as(
            &jwt,
            Method::PUT,
            "/api/v1/me/voicemail",
            Some(json!({ "pin": "86420", "email_notification": true,
                         "email_address": "pia@example.com", "attach_audio": true })),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.text);
    assert_eq!(set.json["email_notification"], true);
    assert_eq!(set.json["email_address"], "pia@example.com");
    assert!(set.json.get("pin").is_none(), "{}", set.text);
    let stored = app.storage.get_mailbox(&mailbox).await.unwrap().unwrap();
    assert!(stored.pin.starts_with("$2"));
    assert!(stored.verify_pin("86420"));
    assert!(!stored.verify_pin("4829"));
    // A mailbox written before PINs were hashed still opens with its own.
    let mut legacy = stored.clone();
    legacy.pin = "2468".to_string();
    app.storage.put_mailbox(legacy.clone()).await.unwrap();
    assert!(legacy.verify_pin("2468") && !legacy.verify_pin("2469"));
    app.finish().await;
}

/// docs/VOICEMAIL_PIN_AND_EMAIL.md V1: the tenant's PIN policy (else the
/// platform's), PINs refused with the rule they break, a mailbox locked by
/// wrong PINs across calls, listed as locked, opened to no PIN, and unlocked
/// by an administrator or by the owner's new PIN.
#[tokio::test]
async fn a_mailbox_locks_after_wrong_pins_and_is_unlocked() {
    use fcp_core::storage::VoicemailStore;
    let app = require_app!();
    let (_, mailbox) = app.user_with_mailbox("vera", "+15550010012").await;
    let stored = app.storage.get_mailbox(&mailbox).await.unwrap().unwrap();

    // The platform's default, then the tenant's own, then back.
    let got = app
        .admin(Method::GET, "/api/v1/voicemail/pin-policy", None)
        .await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.text);
    assert_eq!(got.json["inherited"], true);
    assert_eq!(got.json["policy"]["max_failed_attempts"], 6);
    let platform = app
        .admin(
            Method::PUT,
            "/api/v1/system/voicemail/pin-policy",
            Some(
                json!({ "max_failed_attempts": 4, "lockout_secs": 0, "min_length": 4,
                         "max_length": 10, "reject_trivial": true,
                         "reject_extension": true, "attempts_per_call": 3 }),
            ),
        )
        .await;
    assert_eq!(platform.status, StatusCode::OK, "{}", platform.text);
    let read = app
        .admin(Method::GET, "/api/v1/system/voicemail/pin-policy", None)
        .await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert_eq!(read.json["max_failed_attempts"], 4, "{}", read.text);
    let got = app
        .admin(Method::GET, "/api/v1/voicemail/pin-policy", None)
        .await;
    assert_eq!(got.json["policy"]["max_failed_attempts"], 4, "{}", got.text);
    let own = app
        .admin(
            Method::PUT,
            "/api/v1/voicemail/pin-policy",
            Some(json!({ "max_failed_attempts": 3, "lockout_secs": 600, "min_length": 6 })),
        )
        .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.text);
    assert_eq!(own.json["inherited"], false);
    let bad = app
        .admin(
            Method::PUT,
            "/api/v1/voicemail/pin-policy",
            Some(json!({ "max_failed_attempts": 1 })),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);

    // PINs under the tenant's policy: six digits, nothing trivial, not the
    // extension; the form asks first.
    let path = format!("/api/v1/voicemail/mailboxes/{mailbox}");
    for (pin, why) in [
        ("4829", "at least 6"),
        ("123456", "easy to guess"),
        ("111111", "easy to guess"),
    ] {
        let res = app
            .admin(Method::PUT, &path, Some(json!({ "pin": pin })))
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{pin}: {}", res.text);
        assert!(res.text.contains(why), "{pin}: {}", res.text);
        let check = app
            .admin(
                Method::POST,
                "/api/v1/voicemail/pin-check",
                Some(json!({ "pin": pin, "mailbox_id": mailbox })),
            )
            .await;
        assert_eq!(check.json["ok"], false, "{}", check.text);
        assert!(
            check.json["reason"].as_str().unwrap().contains(why),
            "{}",
            check.text
        );
    }
    let check = app
        .admin(
            Method::POST,
            "/api/v1/voicemail/pin-check",
            Some(json!({ "pin": stored.extension.clone(), "mailbox_id": mailbox })),
        )
        .await;
    assert_eq!(check.json["ok"], false, "{}", check.text);
    let ok = app
        .admin(Method::PUT, &path, Some(json!({ "pin": "482915" })))
        .await;
    assert_eq!(ok.status, StatusCode::OK, "{}", ok.text);

    // Three wrong PINs across calls lock it for ten minutes.
    let media = Arc::new(
        fcp_media::MediaManager::new(fcp_media::MediaConfig {
            rtp_port_start: 23200,
            rtp_port_end: 23300,
            ..Default::default()
        })
        .await
        .unwrap(),
    );
    let service = fcp_voicemail::VoicemailService::new(
        app.storage.clone() as Arc<dyn VoicemailStore>,
        media,
        fcp_voicemail::VoicemailConfig::default(),
    );
    for n in 1..=2 {
        let wrong = service
            .verify_pin(&app.tenant_a, &mailbox, "000001", Some("+15550001111"))
            .await
            .unwrap();
        assert_eq!(wrong, fcp_voicemail::PinCheck::Wrong { remaining: 3 - n });
    }
    let locked = service
        .verify_pin(&app.tenant_a, &mailbox, "000001", Some("+15550001111"))
        .await
        .unwrap();
    assert!(
        matches!(
            locked,
            fcp_voicemail::PinCheck::LockedNow { attempts: 3, .. }
        ),
        "{locked:?}"
    );
    // Locked: the right PIN does not open it.
    let refused = service
        .verify_pin(&app.tenant_a, &mailbox, "482915", None)
        .await
        .unwrap();
    assert!(
        matches!(refused, fcp_voicemail::PinCheck::Locked { until: Some(_) }),
        "{refused:?}"
    );

    // Listed as locked, with the count.
    let list = app
        .admin(Method::GET, "/api/v1/voicemail/mailboxes?locked=true", None)
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text);
    let row = list
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(mailbox))
        .cloned()
        .unwrap_or_else(|| panic!("listed: {}", list.text));
    assert_eq!(row["pin_locked"], true, "{row}");
    assert_eq!(row["failed_pin_attempts"], 3, "{row}");
    assert!(row["pin_locked_until"].is_string(), "{row}");
    let jwt = session(&app, "vera").await;
    let mine = app
        .send_as(&jwt, Method::GET, "/api/v1/me/voicemail", None)
        .await;
    assert_eq!(mine.json["pin_locked"], true, "{}", mine.text);

    // An administrator unlocks it; the right PIN opens it again.
    let unlock = app
        .admin(Method::POST, &format!("{path}/unlock"), None)
        .await;
    assert_eq!(unlock.status, StatusCode::OK, "{}", unlock.text);
    assert_eq!(unlock.json["pin_locked"], false, "{}", unlock.text);
    let opened = service
        .verify_pin(&app.tenant_a, &mailbox, "482915", None)
        .await
        .unwrap();
    assert!(
        matches!(
            opened,
            fcp_voicemail::PinCheck::Verified { weak: false, .. }
        ),
        "{opened:?}"
    );

    // Locked again, then the owner's new PIN unlocks it.
    for _ in 0..3 {
        service
            .verify_pin(&app.tenant_a, &mailbox, "000001", None)
            .await
            .unwrap();
    }
    let set = app
        .send_as(
            &jwt,
            Method::PUT,
            "/api/v1/me/voicemail",
            Some(json!({ "pin": "739154" })),
        )
        .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.text);
    assert_eq!(set.json["pin_locked"], false, "{}", set.text);
    let opened = service
        .verify_pin(&app.tenant_a, &mailbox, "739154", None)
        .await
        .unwrap();
    assert!(
        matches!(opened, fcp_voicemail::PinCheck::Verified { .. }),
        "{opened:?}"
    );

    // Back to the platform's policy.
    let back = app
        .admin(Method::DELETE, "/api/v1/voicemail/pin-policy", None)
        .await;
    assert_eq!(back.json["inherited"], true, "{}", back.text);
    app.finish().await;
}

/// The caller's own messages: marked, heard as audio and deleted, each
/// telling message waiting; someone else's is not found.
#[tokio::test]
async fn a_user_hears_marks_and_deletes_their_own_messages() {
    let app = require_app!();
    let (_, mailbox) = app.user_with_mailbox("ines", "+15550010021").await;
    let (_, theirs) = app.user_with_mailbox("joe", "+15550010022").await;
    let mine = app.leave_message(&mailbox, "+15550020021").await;
    let not_mine = app.leave_message(&theirs, "+15550020022").await;
    let jwt = session(&app, "ines").await;

    let audio = app
        .send_as(
            &jwt,
            Method::GET,
            &format!("/api/v1/me/voicemail/messages/{}/audio", mine.id),
            None,
        )
        .await;
    assert_eq!(audio.status, StatusCode::OK, "{}", audio.text);
    assert_eq!(
        audio.headers.get(header::CONTENT_TYPE).unwrap(),
        "audio/wav"
    );
    assert_eq!(audio.bytes.len(), wav_bytes(1600).len());

    let mut events = fcp_events::EventSubscriber::subscribe(
        app.event_bus.as_ref(),
        fcp_events::EventFilter::new(),
    )
    .await
    .unwrap();
    let path = format!("/api/v1/me/voicemail/messages/{}", mine.id);
    let saved = app
        .send_as(&jwt, Method::PUT, &path, Some(json!({ "status": "saved" })))
        .await;
    assert_eq!(saved.status, StatusCode::OK, "{}", saved.text);
    assert_eq!(saved.json["status"], "saved");
    assert_eq!(announced(&mut events, &mailbox).await, (0, 1));
    let deleting = app
        .send_as(
            &jwt,
            Method::PUT,
            &path,
            Some(json!({ "status": "deleted" })),
        )
        .await;
    assert_eq!(
        deleting.status,
        StatusCode::BAD_REQUEST,
        "{}",
        deleting.text
    );

    let other = format!("/api/v1/me/voicemail/messages/{}", not_mine.id);
    for (method, path, body) in [
        (
            Method::PUT,
            other.clone(),
            Some(json!({ "status": "heard" })),
        ),
        (Method::GET, format!("{other}/audio"), None),
        (Method::DELETE, other.clone(), None),
    ] {
        let res = app.send_as(&jwt, method.clone(), &path, body).await;
        assert_eq!(
            res.status,
            StatusCode::NOT_FOUND,
            "{method} {path}: {}",
            res.text
        );
    }
    assert!(app
        .storage
        .get_message(&not_mine.id)
        .await
        .unwrap()
        .is_some());

    let gone = app.send_as(&jwt, Method::DELETE, &path, None).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    assert_eq!(announced(&mut events, &mailbox).await, (0, 0));
    let again = app.send_as(&jwt, Method::DELETE, &path, None).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "{}", again.text);
    app.finish().await;
}

/// A greeting spoken from text: kept on the mailbox, made the active one
/// and back; a temporary one ends when asked, within a year; without TTS,
/// or when it fails, the user is told so.
#[tokio::test]
async fn a_user_has_a_greeting_spoken_and_chooses_it() {
    let (url, said) = stand_in_tts().await;
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    app.user_with_mailbox("gail", "+15550010031").await;
    let jwt = session(&app, "gail").await;
    let synth = "/api/v1/me/voicemail/greetings/synthesize";
    let body = |text: &str| json!({ "greeting_type": "unavailable", "text": text });

    let none = app
        .send_as(&jwt, Method::POST, synth, Some(body("Hi")))
        .await;
    assert_eq!(
        none.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        none.text
    );

    let app = app.with_tts(&url).await;
    let jwt = session(&app, "gail").await;
    let made = app
        .send_as(
            &jwt,
            Method::POST,
            synth,
            Some(body("Gail is away. Leave a message.")),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["greeting_type"], "unavailable");
    assert!(said
        .lock()
        .unwrap()
        .contains(&"Gail is away. Leave a message.".to_string()));
    let audio = app
        .send_as(
            &jwt,
            Method::GET,
            "/api/v1/me/voicemail/greetings/unavailable/audio",
            None,
        )
        .await;
    assert_eq!(audio.status, StatusCode::OK, "{}", audio.text);
    assert_eq!(audio.bytes.len(), wav_bytes(800).len());

    let temporary = app
        .send_as(
            &jwt,
            Method::POST,
            synth,
            Some(json!({ "greeting_type": "temporary", "text": "Out today",
                         "expires_in_hours": 8 })),
        )
        .await;
    assert_eq!(temporary.status, StatusCode::CREATED, "{}", temporary.text);
    assert!(
        temporary.json["expires_at"].is_string(),
        "{}",
        temporary.text
    );
    for (hours, what) in [
        (json!(0), "zero"),
        (json!(24 * 366), "past a year"),
        (json!(u64::MAX), "overflow"),
    ] {
        let res = app
            .send_as(
                &jwt,
                Method::POST,
                synth,
                Some(
                    json!({ "greeting_type": "temporary", "text": "x", "expires_in_hours": hours }),
                ),
            )
            .await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{what}: {}", res.text);
    }
    for (bad, what) in [
        (body("   "), "blank"),
        (body(&"a".repeat(2001)), "too long"),
        (json!({ "greeting_type": "jingle", "text": "x" }), "kind"),
    ] {
        let res = app.send_as(&jwt, Method::POST, synth, Some(bad)).await;
        assert_eq!(res.status, StatusCode::BAD_REQUEST, "{what}: {}", res.text);
    }
    let failed = app
        .send_as(&jwt, Method::POST, synth, Some(body("unspeakable")))
        .await;
    assert_eq!(
        failed.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        failed.text
    );

    let active = |kind: &str| format!("/api/v1/me/voicemail/greetings/{kind}/active");
    let on = app
        .send_as(
            &jwt,
            Method::PUT,
            &active("unavailable"),
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(on.status, StatusCode::OK, "{}", on.text);
    assert_eq!(on.json["is_active"], true);
    let listed = app
        .send_as(&jwt, Method::GET, "/api/v1/me/voicemail/greetings", None)
        .await;
    let is_active = |kind: &str| {
        listed
            .json
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["greeting_type"] == kind)
            .map(|g| g["is_active"].clone())
    };
    assert_eq!(
        is_active("unavailable"),
        Some(json!(true)),
        "{}",
        listed.text
    );
    let off = app
        .send_as(
            &jwt,
            Method::PUT,
            &active("unavailable"),
            Some(json!({ "active": false })),
        )
        .await;
    assert_eq!(off.json["is_active"], false, "{}", off.text);
    let missing = app
        .send_as(
            &jwt,
            Method::PUT,
            &active("busy"),
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.text);
    let unknown = app
        .send_as(
            &jwt,
            Method::PUT,
            &active("jingle"),
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{}", unknown.text);
    app.finish().await;
}

/// A prompt is changed in its tenant; a spoken one's new words are
/// spoken before they are kept, and refused, unchanged, when they cannot
/// be; `synthesize` speaks it again.
#[tokio::test]
async fn a_prompt_is_changed_and_spoken_again() {
    let (url, said) = stand_in_tts().await;
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let make = |body: Value| {
        let app = &app;
        async move {
            let res = app.admin(Method::POST, "/api/v1/prompts", Some(body)).await;
            assert_eq!(res.status, StatusCode::CREATED, "{}", res.text);
            res.json["id"].as_str().unwrap().to_string()
        }
    };
    let file = make(json!({ "name": "hold", "source_type": "file", "category": "ivr" })).await;
    let spoken =
        make(json!({ "name": "welcome", "source_type": "tts", "tts_text": "Welcome" })).await;
    let file_path = format!("/api/v1/prompts/{file}");
    let spoken_path = format!("/api/v1/prompts/{spoken}");

    let changed = app
        .admin(
            Method::PUT,
            &file_path,
            Some(json!({ "description": "Hold loop", "category": "moh" })),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.text);
    assert_eq!(changed.json["description"], "Hold loop");
    assert_eq!(changed.json["category"], "moh");
    let bad = app
        .admin(
            Method::PUT,
            &file_path,
            Some(json!({ "category": "jingles" })),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    let from_b = app
        .admin_in(
            app.tenant_b,
            Method::PUT,
            &file_path,
            Some(json!({ "description": "x" })),
        )
        .await;
    assert_eq!(from_b.status, StatusCode::NOT_FOUND, "{}", from_b.text);

    // No TTS: new words cannot be spoken, so nothing changes.
    let unspoken = app
        .admin(
            Method::PUT,
            &spoken_path,
            Some(json!({ "tts_text": "Hello" })),
        )
        .await;
    assert_eq!(
        unspoken.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        unspoken.text
    );
    let kept = app.admin(Method::GET, &spoken_path, None).await;
    assert_eq!(kept.json["tts_text"], "Welcome", "{}", kept.text);
    let no_tts = app
        .admin(Method::POST, &format!("{spoken_path}/synthesize"), None)
        .await;
    assert_eq!(
        no_tts.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        no_tts.text
    );

    let app = app.with_tts(&url).await;
    let synthesized = app
        .admin(Method::POST, &format!("{spoken_path}/synthesize"), None)
        .await;
    assert_eq!(synthesized.status, StatusCode::OK, "{}", synthesized.text);
    assert_eq!(synthesized.json["has_audio"], true, "{}", synthesized.text);
    assert_eq!(
        synthesized.json["file_size"].as_u64(),
        Some(wav_bytes(800).len() as u64)
    );
    let respoken = app
        .admin(
            Method::PUT,
            &spoken_path,
            Some(json!({ "tts_text": "Welcome to Acme", "tts_voice": "alto" })),
        )
        .await;
    assert_eq!(respoken.status, StatusCode::OK, "{}", respoken.text);
    assert_eq!(respoken.json["tts_text"], "Welcome to Acme");
    assert_eq!(respoken.json["has_audio"], true, "{}", respoken.text);
    assert!(said
        .lock()
        .unwrap()
        .contains(&"Welcome to Acme".to_string()));

    let failed = app
        .admin(
            Method::PUT,
            &spoken_path,
            Some(json!({ "tts_text": "unspeakable" })),
        )
        .await;
    assert_eq!(
        failed.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        failed.text
    );
    let kept = app.admin(Method::GET, &spoken_path, None).await;
    assert_eq!(kept.json["tts_text"], "Welcome to Acme", "{}", kept.text);
    assert_eq!(kept.json["has_audio"], true, "{}", kept.text);

    let nothing_to_say = app
        .admin(Method::POST, &format!("{file_path}/synthesize"), None)
        .await;
    assert_eq!(
        nothing_to_say.status,
        StatusCode::BAD_REQUEST,
        "{}",
        nothing_to_say.text
    );
    let theirs = app
        .admin_in(
            app.tenant_b,
            Method::POST,
            &format!("{spoken_path}/synthesize"),
            None,
        )
        .await;
    assert_eq!(theirs.status, StatusCode::NOT_FOUND, "{}", theirs.text);
    app.finish().await;
}

/// What the stand-in TTS has been asked to say, waited for: a renamed
/// user's greeting is made in the background.
async fn spoken(said: &Arc<std::sync::Mutex<Vec<String>>>, text: &str) -> bool {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if said.lock().unwrap().iter().any(|t| t == text) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    false
}

/// #343: a mailbox whose owner has a first and last name greets callers by
/// them, spoken once and kept; it is spoken again when the name or the
/// choice changes and not otherwise; standard and the owner's own greeting
/// are choices; an owner without names is greeted by the standard
/// greeting, and recording their own greeting makes it the one heard; a
/// recorded name is spliced into the sentence.
#[tokio::test]
async fn a_mailbox_greets_callers_by_its_owners_name() {
    let (url, said) = stand_in_tts().await;
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let app = app.with_tts(&url).await;
    let sentence = |name: &str| {
        format!("Sorry, {name} is not available. Please leave a message after the tone.")
    };

    let nina = app.create_user_with_role("nina", "end_user").await;
    let named = app
        .admin(
            Method::PUT,
            "/api/v1/users/nina",
            Some(json!({ "first_name": "Nina", "last_name": "Park" })),
        )
        .await;
    assert_eq!(named.status, StatusCode::OK, "{}", named.text);
    assert_eq!(named.json["first_name"], "Nina");
    assert_eq!(
        named.json["display_name"], "Nina Park",
        "reads as the names"
    );
    let made = app
        .admin(
            Method::POST,
            "/api/v1/voicemail/mailboxes",
            Some(json!({ "tenant_id": app.tenant_a, "user_id": nina, "pin": "4829" })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["greeting_choice"], Value::Null);
    assert_eq!(made.json["greeting_name"], "full_name");
    assert_eq!(made.json["greeting_heard"], "personalized", "{}", made.text);
    assert!(spoken(&said, &sentence("Nina Park")).await);
    let mailbox = made.json["id"].as_str().unwrap().to_string();
    let path = format!("/api/v1/voicemail/mailboxes/{mailbox}");
    let audio = app
        .admin(
            Method::GET,
            &format!("{path}/greetings/personalized/audio"),
            None,
        )
        .await;
    assert_eq!(audio.status, StatusCode::OK, "{}", audio.text);
    assert_eq!(&audio.bytes[..4], b"RIFF");
    // A personalized greeting is made, never uploaded.
    let upload = app
        .send_multipart(
            ADMIN_TOKEN,
            &format!("{path}/greetings"),
            &[
                ("greeting_type", None, b"personalized"),
                ("audio", Some(("g.wav", "audio/wav")), &wav_bytes(800)),
            ],
        )
        .await;
    assert_eq!(upload.status, StatusCode::BAD_REQUEST, "{}", upload.text);

    // Nothing the greeting says changed: not spoken again.
    let asked = said.lock().unwrap().len();
    let same = app
        .admin(Method::PUT, &path, Some(json!({ "max_messages": 50 })))
        .await;
    assert_eq!(same.status, StatusCode::OK, "{}", same.text);
    app.admin(
        Method::PUT,
        "/api/v1/users/nina",
        Some(json!({ "job_title": "Engineer" })),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        said.lock().unwrap().len(),
        asked,
        "{:?}",
        said.lock().unwrap()
    );

    // A new name, from wherever: spoken again.
    app.admin(
        Method::PUT,
        "/api/v1/users/nina",
        Some(json!({ "last_name": "Lee" })),
    )
    .await;
    assert!(spoken(&said, &sentence("Nina Lee")).await);
    // The display name, when the mailbox says it; one that is only the
    // names is not kept.
    let by_display = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({ "greeting_name": "display_name" })),
        )
        .await;
    assert_eq!(by_display.status, StatusCode::OK, "{}", by_display.text);
    assert_eq!(by_display.json["greeting_name"], "display_name");
    let jwt = session(&app, "nina").await;
    let profile = app
        .send_as(
            &jwt,
            Method::PUT,
            "/api/v1/me/profile",
            Some(json!({ "display_name": "Nina Lee" })),
        )
        .await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.text);
    let stored =
        fcp_core::CredentialStore::get_user_in_tenant(app.storage.as_ref(), "nina", &app.tenant_a)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(stored.display_name, None, "only the names: not kept");
    app.send_as(
        &jwt,
        Method::PUT,
        "/api/v1/me/profile",
        Some(json!({ "display_name": "Captain Lee" })),
    )
    .await;
    assert!(spoken(&said, &sentence("Captain Lee")).await);

    // Standard: the personalized greeting goes.
    let standard = app
        .send_as(
            &jwt,
            Method::PUT,
            "/api/v1/me/voicemail",
            Some(json!({ "greeting_choice": "standard" })),
        )
        .await;
    assert_eq!(standard.status, StatusCode::OK, "{}", standard.text);
    assert_eq!(standard.json["greeting_choice"], "standard");
    assert_eq!(standard.json["greeting_heard"], "standard");
    let greetings = app
        .admin(Method::GET, &format!("{path}/greetings"), None)
        .await;
    assert!(
        !greetings.text.contains("personalized"),
        "{}",
        greetings.text
    );
    let bad = app
        .send_as(
            &jwt,
            Method::PUT,
            "/api/v1/me/voicemail",
            Some(json!({ "greeting_choice": "jingle" })),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);

    // A recorded name, spliced between the sentence's halves.
    let name_wav = {
        // A second of something said, at 8 kHz.
        let mut wav = wav_bytes(8000);
        for (i, chunk) in wav[44..].chunks_mut(2).enumerate() {
            chunk.copy_from_slice(&(((i % 16) as i16 - 8) * 2000).to_le_bytes());
        }
        wav
    };
    let recorded = app
        .send_multipart(
            &jwt,
            "/api/v1/me/voicemail/greetings",
            &[
                ("greeting_type", None, b"name"),
                ("audio", Some(("name.wav", "audio/wav")), &name_wav),
            ],
        )
        .await;
    assert_eq!(recorded.status, StatusCode::CREATED, "{}", recorded.text);
    let spliced = app
        .send_as(
            &jwt,
            Method::PUT,
            "/api/v1/me/voicemail",
            Some(json!({ "greeting_choice": "personalized", "greeting_name": "recorded" })),
        )
        .await;
    assert_eq!(
        spliced.json["greeting_heard"], "personalized",
        "{}",
        spliced.text
    );
    assert!(spoken(&said, "Sorry,").await);
    assert!(
        spoken(
            &said,
            "is not available. Please leave a message after the tone."
        )
        .await
    );
    let audio = app
        .send_as(
            &jwt,
            Method::GET,
            "/api/v1/me/voicemail/greetings/personalized/audio",
            None,
        )
        .await;
    assert_eq!(audio.status, StatusCode::OK, "{}", audio.text);
    // Two halves of 800 samples, two gaps of 1000 and the name's second.
    let samples = (audio.bytes.len() - 44) / 2;
    assert_eq!(samples, 800 + 1000 + 8000 + 1000 + 800, "{samples}");

    // An owner without names: the standard greeting, until they record
    // their own, which is then what callers hear.
    let omar = app.create_user_with_role("omar", "end_user").await;
    let plain = app
        .admin(
            Method::POST,
            "/api/v1/voicemail/mailboxes",
            Some(json!({ "tenant_id": app.tenant_a, "user_id": omar, "pin": "4829" })),
        )
        .await;
    assert_eq!(plain.json["greeting_heard"], "standard", "{}", plain.text);
    assert!(!said.lock().unwrap().iter().any(|t| t.contains("omar")));
    let omar_box = plain.json["id"].as_str().unwrap().to_string();
    let own = app
        .send_multipart(
            ADMIN_TOKEN,
            &format!("/api/v1/voicemail/mailboxes/{omar_box}/greetings"),
            &[
                ("greeting_type", None, b"unavailable"),
                ("audio", Some(("g.wav", "audio/wav")), &wav_bytes(800)),
            ],
        )
        .await;
    assert_eq!(own.status, StatusCode::CREATED, "{}", own.text);
    let after = app
        .admin(
            Method::GET,
            &format!("/api/v1/voicemail/mailboxes/{omar_box}"),
            None,
        )
        .await;
    assert_eq!(after.json["greeting_choice"], "own", "{}", after.text);
    assert_eq!(after.json["greeting_heard"], "own");
    app.finish().await;
}

/// `docs/TENANT_SPEECH.md` S2: a tenant's speech settings are kept, read
/// back, checked, held to their tenant, and taken back to the defaults.
#[tokio::test]
async fn a_tenants_speech_settings_are_kept_and_cleared() {
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let fresh = app
        .admin(Method::GET, "/api/v1/speech/settings", None)
        .await;
    assert_eq!(fresh.status, StatusCode::OK, "{}", fresh.text);
    assert_eq!(fresh.json["configured"], false);
    assert!(fresh.json["voice"].is_null());

    let put = app
        .admin(
            Method::PUT,
            "/api/v1/speech/settings",
            Some(json!({
                "provider": "elevenlabs",
                "voice": "Rachel",
                "language": "en-GB",
                "voices": { "es": "es_ES-davefx-medium" },
            })),
        )
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);
    let got = app
        .admin(Method::GET, "/api/v1/speech/settings", None)
        .await;
    assert_eq!(got.json["configured"], true);
    assert_eq!(got.json["provider"], "elevenlabs");
    assert_eq!(got.json["voice"], "Rachel");
    assert_eq!(got.json["language"], "en-GB");
    assert_eq!(got.json["voices"]["es"], "es_ES-davefx-medium");

    // Another tenant's are its own.
    let theirs = app
        .admin_in(app.tenant_b, Method::GET, "/api/v1/speech/settings", None)
        .await;
    assert_eq!(theirs.json["configured"], false, "{}", theirs.text);

    let bad = app
        .admin(
            Method::PUT,
            "/api/v1/speech/settings",
            Some(json!({ "voice": "Rachel; DROP TABLE" })),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);

    let cleared = app
        .admin(Method::DELETE, "/api/v1/speech/settings", None)
        .await;
    assert_eq!(cleared.status, StatusCode::NO_CONTENT, "{}", cleared.text);
    let back = app
        .admin(Method::GET, "/api/v1/speech/settings", None)
        .await;
    assert_eq!(back.json["configured"], false);
    app.finish().await;
}

/// D8 finding 68: a spoken prompt whose file this admin does not hold (or
/// that was never made) is spoken for its preview, as a call would hear it;
/// with no TTS service the preview is refused, saying why.
#[tokio::test]
async fn a_spoken_prompt_with_no_file_here_is_previewed_by_tts() {
    let (url, said) = stand_in_tts().await;
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    // Made with no TTS: no file.
    let made = app
        .admin(
            Method::POST,
            "/api/v1/prompts",
            Some(
                json!({ "name": "after-hours", "source_type": "tts", "tts_text": "We are closed" }),
            ),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["has_audio"], false, "{}", made.text);
    let audio = format!(
        "/api/v1/prompts/{}/audio",
        made.json["id"].as_str().unwrap()
    );

    let refused = app.admin(Method::GET, &audio, None).await;
    assert_eq!(
        refused.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        refused.text
    );
    assert!(refused.text.contains("[tts]"), "{}", refused.text);

    let app = app.with_tts(&url).await;
    let played = app.admin(Method::GET, &audio, None).await;
    assert_eq!(played.status, StatusCode::OK, "{}", played.text);
    assert!(played.text.starts_with("RIFF"), "a WAV comes back");
    assert!(said.lock().unwrap().iter().any(|t| t == "We are closed"));

    // A file prompt with no file is still not found.
    let file = app
        .admin(
            Method::POST,
            "/api/v1/prompts",
            Some(json!({ "name": "hold", "source_type": "file", "category": "ivr" })),
        )
        .await;
    let missing = app
        .admin(
            Method::GET,
            &format!(
                "/api/v1/prompts/{}/audio",
                file.json["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.text);
    app.finish().await;
}

/// `docs/TENANT_SPEECH.md` S2b: the Speech page's providers and voices come
/// from the TTS server, and a preview speaks a choice not yet saved for the
/// tenant.
#[tokio::test]
async fn speech_providers_voices_and_a_preview_come_from_the_tts_server() {
    use axum::routing::{get, post};
    let bodies: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    let heard = Arc::clone(&bodies);
    let router = Router::new()
        .route(
            "/v1/providers",
            get(|| async {
                axum::Json(json!([
                    { "name": "piper", "is_default": true },
                    { "name": "elevenlabs", "is_default": false },
                ]))
            }),
        )
        .route(
            "/v1/voices",
            get(
                |axum::extract::Query(q): axum::extract::Query<
                    std::collections::HashMap<String, String>,
                >| async move {
                    let provider = q.get("provider").cloned().unwrap_or_else(|| "piper".into());
                    axum::Json(json!([{
                        "name": format!("{provider}-voice"),
                        "display_name": format!("A {provider} voice"),
                        "language": q.get("language").cloned().unwrap_or_default(),
                        "gender": null,
                        "metadata": {},
                    }]))
                },
            ),
        )
        .route(
            "/v1/synthesize",
            post(move |axum::Json(body): axum::Json<Value>| {
                let heard = Arc::clone(&heard);
                async move {
                    heard.lock().unwrap().push(body);
                    (StatusCode::OK, wav_bytes(800))
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    // No TTS service: none to choose from, and nothing to speak.
    let no_tts = app
        .admin(Method::GET, "/api/v1/speech/providers", None)
        .await;
    assert_eq!(no_tts.status, StatusCode::OK, "{}", no_tts.text);
    assert_eq!(
        no_tts.json.as_array().map(Vec::len),
        Some(0),
        "{}",
        no_tts.text
    );
    let no_preview = app
        .admin(
            Method::POST,
            "/api/v1/speech/preview",
            Some(json!({ "text": "hi" })),
        )
        .await;
    assert_eq!(
        no_preview.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        no_preview.text
    );
    let app = app.with_tts(&url).await;

    let providers = app
        .admin(Method::GET, "/api/v1/speech/providers", None)
        .await;
    assert_eq!(providers.status, StatusCode::OK, "{}", providers.text);
    assert_eq!(providers.json[0]["name"], "piper");
    assert_eq!(providers.json[0]["is_default"], true);
    assert_eq!(providers.json[1]["name"], "elevenlabs");

    let voices = app
        .admin(
            Method::GET,
            "/api/v1/speech/voices?provider=elevenlabs&language=fr-FR",
            None,
        )
        .await;
    assert_eq!(voices.status, StatusCode::OK, "{}", voices.text);
    assert_eq!(voices.json[0]["name"], "elevenlabs-voice");
    assert_eq!(voices.json[0]["language"], "fr-FR");

    let spoken = app
        .admin(
            Method::POST,
            "/api/v1/speech/preview",
            Some(json!({
                "text": "Bonjour",
                "provider": "elevenlabs",
                "voice": "elevenlabs-voice",
                "language": "fr-FR",
            })),
        )
        .await;
    assert_eq!(spoken.status, StatusCode::OK, "{}", spoken.text);
    assert!(spoken.bytes.starts_with(b"RIFF"), "a WAV");
    let asked = bodies.lock().unwrap().last().cloned().unwrap();
    assert_eq!(asked["provider"], "elevenlabs");
    assert_eq!(asked["voice"], "elevenlabs-voice");
    assert_eq!(asked["language"], "fr-FR");
    assert!(asked["tenant_id"].is_string(), "the tenant named: {asked}");

    let empty = app
        .admin(
            Method::POST,
            "/api/v1/speech/preview",
            Some(json!({ "text": " " })),
        )
        .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST, "{}", empty.text);
    app.finish().await;
}

/// `docs/TENANT_SPEECH.md` S3: a tenant's own TTS account is made with its
/// key, which is never shown again; chosen in the settings; listed among
/// the providers; changed keeping its key; and deleted, taking the choice
/// of it with it.
#[tokio::test]
async fn a_tenants_speech_account_is_made_chosen_and_deleted() {
    use axum::routing::{get, post};
    let asked: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    let heard = Arc::clone(&asked);
    let router = Router::new()
        .route(
            "/v1/providers",
            get(|| async { axum::Json(json!([{ "name": "piper", "is_default": true }])) }),
        )
        .route(
            "/v1/synthesize",
            post(move |axum::Json(body): axum::Json<Value>| {
                let heard = Arc::clone(&heard);
                async move {
                    heard.lock().unwrap().push(body);
                    (StatusCode::OK, wav_bytes(800))
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let app = app.with_tts(&url).await;
    let make = |body: Value| app.admin(Method::POST, "/api/v1/speech/accounts", Some(body));

    for (bad, why) in [
        (json!({ "name": "x", "kind": "openai" }), "no key"),
        (
            json!({ "name": "x", "kind": "azure", "secret": "k" }),
            "no region",
        ),
        (
            json!({ "name": "x", "kind": "aws_polly", "region": "us-east-1", "secret": "k" }),
            "no key id",
        ),
        (
            json!({ "name": "x", "kind": "elevenlabs", "secret": "k", "endpoint": "http://plain" }),
            "not https",
        ),
        (
            json!({ "name": " ", "kind": "openai", "secret": "k" }),
            "no name",
        ),
    ] {
        let r = make(bad).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{why}: {}", r.text);
    }

    let made = make(json!({
        "name": "Our ElevenLabs",
        "kind": "elevenlabs",
        "model": "eleven_multilingual_v2",
        "secret": "xi-very-secret",
    }))
    .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["has_key"], true);
    assert!(!made.text.contains("xi-very-secret"), "{}", made.text);
    let id = made.json["id"].as_str().unwrap().to_string();
    let provider = made.json["provider"].as_str().unwrap().to_string();
    assert_eq!(
        provider,
        format!("account:{}", id.strip_prefix("speech-").unwrap())
    );

    let again = make(json!({ "name": "our elevenlabs", "kind": "openai", "secret": "k" })).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.text);

    let listed = app
        .admin(Method::GET, "/api/v1/speech/accounts", None)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(
        listed.json.as_array().map(Vec::len),
        Some(1),
        "{}",
        listed.text
    );
    assert!(!listed.text.contains("xi-very-secret"));

    // Among the providers, after the TTS server's.
    let providers = app
        .admin(Method::GET, "/api/v1/speech/providers", None)
        .await;
    assert_eq!(providers.json[0]["name"], "piper", "{}", providers.text);
    assert_eq!(providers.json[1]["name"], provider.as_str());
    assert_eq!(providers.json[1]["label"], "Our ElevenLabs");
    assert_eq!(providers.json[1]["account"], true);

    // Chosen; an account the tenant does not have is refused.
    let chose = app
        .admin(
            Method::PUT,
            "/api/v1/speech/settings",
            Some(json!({ "provider": provider, "voice": "21m00Tcm4TlvDq8ikWAM" })),
        )
        .await;
    assert_eq!(chose.status, StatusCode::OK, "{}", chose.text);
    let stranger = app
        .admin(
            Method::PUT,
            "/api/v1/speech/settings",
            Some(json!({ "provider": format!("account:{}", uuid::Uuid::new_v4()) })),
        )
        .await;
    assert_eq!(
        stranger.status,
        StatusCode::BAD_REQUEST,
        "{}",
        stranger.text
    );

    // Tested: a sentence spoken through it, for this tenant.
    let path = format!("/api/v1/speech/accounts/{id}");
    let tested = app.admin(Method::POST, &format!("{path}/test"), None).await;
    assert_eq!(tested.status, StatusCode::OK, "{}", tested.text);
    assert!(tested.bytes.starts_with(b"RIFF"), "a WAV");
    let sent = asked.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent["provider"], provider.as_str(), "{sent}");
    assert!(sent["tenant_id"].is_string(), "{sent}");
    let missing = app
        .admin(
            Method::POST,
            &format!(
                "/api/v1/speech/accounts/speech-{}/test",
                uuid::Uuid::new_v4()
            ),
            None,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.text);

    // Changed without its key: the key is kept. Another vendor needs one.
    let renamed = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({ "name": "Voices", "kind": "elevenlabs" })),
        )
        .await;
    assert_eq!(renamed.status, StatusCode::OK, "{}", renamed.text);
    assert_eq!(renamed.json["name"], "Voices");
    assert_eq!(renamed.json["has_key"], true);
    let switched = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({ "name": "Voices", "kind": "openai" })),
        )
        .await;
    assert_eq!(
        switched.status,
        StatusCode::BAD_REQUEST,
        "{}",
        switched.text
    );

    // Deleted: the settings that chose it no longer do.
    let gone = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let settings = app
        .admin(Method::GET, "/api/v1/speech/settings", None)
        .await;
    assert!(settings.json["provider"].is_null(), "{}", settings.text);
    assert!(settings.json["voice"].is_null(), "{}", settings.text);
    let twice = app.admin(Method::DELETE, &path, None).await;
    assert_eq!(twice.status, StatusCode::NOT_FOUND, "{}", twice.text);
    app.finish().await;
}

/// `docs/TENANT_SPEECH.md` S3: the platform holds a provider back from
/// tenants. A tenant's administrator no longer sees or may choose it; the
/// platform administrator may; the default cannot be held back.
#[tokio::test]
async fn the_platform_holds_a_provider_back_from_tenants() {
    use axum::routing::get;
    let router = Router::new().route(
        "/v1/providers",
        get(|| async {
            axum::Json(json!([
                { "name": "piper", "is_default": true },
                { "name": "elevenlabs", "is_default": false },
            ]))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let app = app.with_tts(&url).await;
    app.create_user_with_role("speechta", "tenant_admin").await;
    let login = app.login("speechta", PASSWORD).await;
    let ta = login.json["token"].as_str().unwrap().to_string();

    let refused = app
        .send_as(
            &ta,
            Method::PUT,
            "/api/v1/system/speech",
            Some(json!({ "held_back": [] })),
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    let default = app
        .admin(
            Method::PUT,
            "/api/v1/system/speech",
            Some(json!({ "held_back": ["piper"] })),
        )
        .await;
    assert_eq!(default.status, StatusCode::BAD_REQUEST, "{}", default.text);

    let held = app
        .admin(
            Method::PUT,
            "/api/v1/system/speech",
            Some(json!({ "held_back": ["elevenlabs"] })),
        )
        .await;
    assert_eq!(held.status, StatusCode::OK, "{}", held.text);
    assert_eq!(held.json["providers"][1]["name"], "elevenlabs");
    assert_eq!(held.json["providers"][1]["offered"], false);
    assert_eq!(held.json["providers"][0]["offered"], true);
    let read = app.admin(Method::GET, "/api/v1/system/speech", None).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.text);
    assert_eq!(read.json["held_back"], json!(["elevenlabs"]));
    let not_theirs = app
        .send_as(&ta, Method::GET, "/api/v1/system/speech", None)
        .await;
    assert_eq!(
        not_theirs.status,
        StatusCode::FORBIDDEN,
        "{}",
        not_theirs.text
    );

    // The tenant's administrator: not listed, not choosable.
    let theirs = app
        .send_as(&ta, Method::GET, "/api/v1/speech/providers", None)
        .await;
    assert_eq!(theirs.status, StatusCode::OK, "{}", theirs.text);
    assert_eq!(
        theirs.json.as_array().map(Vec::len),
        Some(1),
        "{}",
        theirs.text
    );
    let chose = app
        .send_as(
            &ta,
            Method::PUT,
            "/api/v1/speech/settings",
            Some(json!({ "provider": "elevenlabs" })),
        )
        .await;
    assert_eq!(chose.status, StatusCode::FORBIDDEN, "{}", chose.text);

    // The platform's administrator still may.
    let all = app
        .admin(Method::GET, "/api/v1/speech/providers", None)
        .await;
    assert_eq!(all.json.as_array().map(Vec::len), Some(2), "{}", all.text);

    // Offered again.
    let back = app
        .admin(
            Method::PUT,
            "/api/v1/system/speech",
            Some(json!({ "held_back": [] })),
        )
        .await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.text);
    let chose = app
        .send_as(
            &ta,
            Method::PUT,
            "/api/v1/speech/settings",
            Some(json!({ "provider": "elevenlabs" })),
        )
        .await;
    assert_eq!(chose.status, StatusCode::OK, "{}", chose.text);
    app.finish().await;
}

/// `docs/TENANT_SPEECH.md` S4: the TTS server's hourly counts read back by
/// month or day and provider, an account by its name, the tenant's own
/// alone.
#[tokio::test]
async fn speech_usage_is_read_by_month_or_day_and_provider() {
    use fcp_core::speech::{SpeechUsage, SpeechUsageStore};
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let made = app
        .admin(
            Method::POST,
            "/api/v1/speech/accounts",
            Some(json!({ "name": "Ours", "kind": "openai", "secret": "sk" })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let account = made.json["provider"].as_str().unwrap().to_string();
    let at = |s: &str| -> SystemTime {
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .with_timezone(&chrono::Utc)
            .into()
    };
    let row = |tenant, provider: &str, hour: &str, chars, synthesized| SpeechUsage {
        tenant_id: tenant,
        provider: provider.into(),
        hour: at(hour),
        requests: 1,
        characters: chars,
        synthesized_characters: synthesized,
        recognized_ms: 0,
        site_id: None,
    };
    let a = app.tenant_a;
    let other = seed_tenant(&app.storage, "speech-usage-other").await;
    app.storage
        .add_speech_usage(&[
            row(a, "piper", "2026-10-31T23:00:00Z", 100, 100),
            row(a, "piper", "2026-11-01T00:00:00Z", 40, 0),
            row(a, "piper", "2026-11-02T09:00:00Z", 10, 10),
            row(a, &account, "2026-11-02T10:00:00Z", 7, 7),
            row(other, "piper", "2026-11-02T09:00:00Z", 999, 999),
        ])
        .await
        .unwrap();
    // Added to, not replaced.
    app.storage
        .add_speech_usage(&[row(a, "piper", "2026-11-02T09:00:00Z", 5, 0)])
        .await
        .unwrap();

    let months = app
        .admin(
            Method::GET,
            "/api/v1/speech/usage?from=2026-10-01&to=2026-12-01",
            None,
        )
        .await;
    assert_eq!(months.status, StatusCode::OK, "{}", months.text);
    let rows = months.json.as_array().unwrap();
    assert_eq!(rows.len(), 3, "{}", months.text);
    assert_eq!(rows[0]["period"], "2026-10");
    assert_eq!(rows[0]["characters"], 100);
    let nov_piper = rows
        .iter()
        .find(|r| r["period"] == "2026-11" && r["provider"] == "piper")
        .unwrap();
    assert_eq!(nov_piper["characters"], 55);
    assert_eq!(nov_piper["synthesized_characters"], 10);
    assert_eq!(nov_piper["requests"], 3);
    let nov_account = rows
        .iter()
        .find(|r| r["provider"] == account.as_str())
        .unwrap();
    assert_eq!(nov_account["label"], "Ours");

    let days = app
        .admin(
            Method::GET,
            "/api/v1/speech/usage?from=2026-11-02&to=2026-11-03&by=day",
            None,
        )
        .await;
    assert_eq!(days.status, StatusCode::OK, "{}", days.text);
    assert_eq!(days.json.as_array().map(Vec::len), Some(2), "{}", days.text);
    assert!(
        !days.text.contains("999"),
        "another tenant's: {}",
        days.text
    );

    for bad in ["by=week", "from=yesterday", "from=2026-11-03&to=2026-11-02"] {
        let r = app
            .admin(Method::GET, &format!("/api/v1/speech/usage?{bad}"), None)
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}: {}", r.text);
    }
    app.finish().await;
}

/// `docs/SPEECH_CAPS.md` C1: who caps what. The platform caps its
/// providers by default and per tenant, never the default provider nor a
/// tenant's account; a tenant caps its accounts and the platform's
/// providers (the lowest applying); where it stands this month; a preview
/// at a cap answers 429 `speech_cap_reached`.
#[tokio::test]
async fn speech_caps_are_set_by_whoever_pays() {
    use axum::routing::{get, post};
    use fcp_core::speech::{SpeechUsage, SpeechUsageStore};
    let router = Router::new()
        .route(
            "/v1/providers",
            get(|| async {
                axum::Json(json!([
                    { "name": "piper", "is_default": true },
                    { "name": "elevenlabs", "is_default": false },
                ]))
            }),
        )
        .route(
            "/v1/synthesize",
            post(|| async {
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    axum::Json(json!({
                        "error": "This month's speech cap on elevenlabs is reached (500 of 500 characters)",
                        "code": "speech_cap_reached",
                        "cap": 500,
                        "used": 500,
                    })),
                )
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let app = app.with_tts(&url).await;
    app.create_user_with_role("capta", "tenant_admin").await;
    let login = app.login("capta", PASSWORD).await;
    let ta = login.json["token"].as_str().unwrap().to_string();

    // The platform's default caps: not on the default, nor an unknown
    // provider, nor an account; a tenant's administrator may not.
    let put = |path: &str| format!("/api/v1/system/speech/caps/{path}");
    for (p, want) in [
        ("piper", StatusCode::BAD_REQUEST),
        ("nope", StatusCode::BAD_REQUEST),
        (
            "account:0f6a4e1c-5a8b-4d2e-9f00-000000000001",
            StatusCode::BAD_REQUEST,
        ),
        ("elevenlabs", StatusCode::NO_CONTENT),
    ] {
        let r = app
            .admin(
                Method::PUT,
                &put(p),
                Some(json!({ "monthly_characters": 500 })),
            )
            .await;
        assert_eq!(r.status, want, "{p}: {}", r.text);
    }
    let theirs = app
        .send_as(
            &ta,
            Method::PUT,
            &put("elevenlabs"),
            Some(json!({ "monthly_characters": 9 })),
        )
        .await;
    assert_eq!(theirs.status, StatusCode::FORBIDDEN, "{}", theirs.text);
    let listed = app
        .admin(Method::GET, "/api/v1/system/speech/caps", None)
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.text);
    assert_eq!(
        listed.json,
        json!([{ "provider": "elevenlabs", "unit": "characters", "monthly": 500 }])
    );
    let not_theirs = app
        .send_as(&ta, Method::GET, "/api/v1/system/speech/caps", None)
        .await;
    assert_eq!(
        not_theirs.status,
        StatusCode::FORBIDDEN,
        "{}",
        not_theirs.text
    );

    // The tenant's own: higher than the platform's changes nothing.
    let own = app
        .send_as(
            &ta,
            Method::PUT,
            "/api/v1/speech/caps/elevenlabs",
            Some(json!({ "monthly_characters": 1000 })),
        )
        .await;
    assert_eq!(own.status, StatusCode::NO_CONTENT, "{}", own.text);
    for (body, why) in [
        (
            json!({ "monthly_characters": null }),
            "a tenant's cap has a limit",
        ),
        (
            json!({ "monthly_characters": 2_000_000_000_000u64 }),
            "too big",
        ),
        (
            json!({ "monthly_characters": 5, "kind": "weekly" }),
            "no such kind",
        ),
    ] {
        let r = app
            .send_as(
                &ta,
                Method::PUT,
                "/api/v1/speech/caps/elevenlabs",
                Some(body),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{why}: {}", r.text);
    }
    let platform = app
        .send_as(
            &ta,
            Method::PUT,
            "/api/v1/speech/caps/elevenlabs",
            Some(json!({ "monthly_characters": 5, "kind": "platform" })),
        )
        .await;
    assert_eq!(platform.status, StatusCode::FORBIDDEN, "{}", platform.text);
    let default = app
        .send_as(
            &ta,
            Method::PUT,
            "/api/v1/speech/caps/piper",
            Some(json!({ "monthly_characters": 5 })),
        )
        .await;
    assert_eq!(default.status, StatusCode::BAD_REQUEST, "{}", default.text);

    // This month: 450 synthesized of 500, near.
    let hour = SystemTime::UNIX_EPOCH
        + std::time::Duration::from_secs(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                / 3600
                * 3600,
        );
    app.storage
        .add_speech_usage(&[SpeechUsage {
            tenant_id: app.tenant_a,
            provider: "elevenlabs".into(),
            hour,
            requests: 3,
            characters: 900,
            synthesized_characters: 450,
            recognized_ms: 0,
            site_id: None,
        }])
        .await
        .unwrap();
    let caps = app
        .send_as(&ta, Method::GET, "/api/v1/speech/caps", None)
        .await;
    assert_eq!(caps.status, StatusCode::OK, "{}", caps.text);
    let row = &caps.json[0];
    assert_eq!(row["provider"], "elevenlabs", "{}", caps.text);
    assert_eq!(
        (
            &row["platform_cap"],
            &row["own_cap"],
            &row["cap"],
            &row["used"],
            &row["state"]
        ),
        (
            &json!(500),
            &json!(1000),
            &json!(500),
            &json!(450),
            &json!("near")
        ),
        "{}",
        caps.text
    );
    assert_eq!(row["platform_override"], false);
    assert!(row["resets_at"]
        .as_str()
        .unwrap()
        .ends_with("-01T00:00:00Z"));

    // The platform lifts its cap for this tenant: the tenant's own applies.
    let lifted = app
        .admin(
            Method::PUT,
            "/api/v1/speech/caps/elevenlabs",
            Some(json!({ "monthly_characters": null, "kind": "platform" })),
        )
        .await;
    assert_eq!(lifted.status, StatusCode::NO_CONTENT, "{}", lifted.text);
    let caps = app
        .send_as(&ta, Method::GET, "/api/v1/speech/caps", None)
        .await;
    let row = &caps.json[0];
    assert_eq!(
        (
            &row["platform_cap"],
            &row["platform_override"],
            &row["cap"],
            &row["state"]
        ),
        (&Value::Null, &json!(true), &json!(1000), &json!("ok")),
        "{}",
        caps.text
    );

    // An account: the tenant's alone to cap, named by its name, gone with it.
    let made = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/speech/accounts",
            Some(json!({ "name": "Ours", "kind": "openai", "secret": "sk" })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let account = made.json["provider"].as_str().unwrap().to_string();
    let account_id = made.json["id"].as_str().unwrap().to_string();
    let capped = app
        .send_as(
            &ta,
            Method::PUT,
            &format!("/api/v1/speech/caps/{account}"),
            Some(json!({ "monthly_characters": 100 })),
        )
        .await;
    assert_eq!(capped.status, StatusCode::NO_CONTENT, "{}", capped.text);
    let platform = app
        .admin(
            Method::PUT,
            &format!("/api/v1/speech/caps/{account}"),
            Some(json!({ "monthly_characters": 1, "kind": "platform" })),
        )
        .await;
    assert_eq!(
        platform.status,
        StatusCode::BAD_REQUEST,
        "{}",
        platform.text
    );
    let stranger = app
        .send_as(
            &ta,
            Method::PUT,
            "/api/v1/speech/caps/account:0f6a4e1c-5a8b-4d2e-9f00-000000000001",
            Some(json!({ "monthly_characters": 100 })),
        )
        .await;
    assert_eq!(
        stranger.status,
        StatusCode::BAD_REQUEST,
        "{}",
        stranger.text
    );
    let caps = app
        .send_as(&ta, Method::GET, "/api/v1/speech/caps", None)
        .await;
    assert!(
        caps.json
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["provider"] == account.as_str() && r["label"] == "Ours" && r["cap"] == 100),
        "{}",
        caps.text
    );
    let gone = app
        .send_as(
            &ta,
            Method::DELETE,
            &format!("/api/v1/speech/accounts/{account_id}"),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let caps = app
        .send_as(&ta, Method::GET, "/api/v1/speech/caps", None)
        .await;
    assert!(!caps.text.contains(&account), "{}", caps.text);

    // A preview at a cap: 429, said why.
    let preview = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/speech/preview",
            Some(json!({ "text": "Hello", "provider": "elevenlabs" })),
        )
        .await;
    assert_eq!(
        preview.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        preview.text
    );
    assert_eq!(
        preview.json["code"], "speech_cap_reached",
        "{}",
        preview.text
    );
    assert!(preview.json["details"]
        .as_str()
        .unwrap()
        .contains("500 of 500"));

    // Removed, each by whoever set it.
    let refused = app
        .send_as(
            &ta,
            Method::DELETE,
            "/api/v1/speech/caps/elevenlabs?kind=platform",
            None,
        )
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.text);
    for (path, by_admin) in [
        ("/api/v1/speech/caps/elevenlabs?kind=platform", true),
        ("/api/v1/speech/caps/elevenlabs", false),
        ("/api/v1/system/speech/caps/elevenlabs", true),
    ] {
        let r = if by_admin {
            app.admin(Method::DELETE, path, None).await
        } else {
            app.send_as(&ta, Method::DELETE, path, None).await
        };
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{path}: {}", r.text);
    }
    let twice = app
        .send_as(&ta, Method::DELETE, "/api/v1/speech/caps/elevenlabs", None)
        .await;
    assert_eq!(twice.status, StatusCode::NOT_FOUND, "{}", twice.text);
    let caps = app
        .send_as(&ta, Method::GET, "/api/v1/speech/caps", None)
        .await;
    assert_eq!(caps.json, json!([]), "{}", caps.text);
    app.finish().await;
}

/// `docs/SPEECH_CAPS.md` C2: 80 % and 100 % of a cap said once per cap and
/// month, near never after reached; prices make an estimated cost.
#[tokio::test]
async fn speech_caps_warn_once_and_usage_is_priced() {
    use fcp_core::speech::{SpeechCap, SpeechCapKind, SpeechUsage, SpeechUsageStore};
    use fcp_events::SpeechEvent;
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let hour = SystemTime::UNIX_EPOCH
        + std::time::Duration::from_secs(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                / 3600
                * 3600,
        );
    let spoke = |tenant, provider: &str, n| SpeechUsage {
        tenant_id: tenant,
        provider: provider.into(),
        hour,
        requests: 1,
        characters: n,
        synthesized_characters: n,
        recognized_ms: 0,
        site_id: None,
    };
    let a = app.tenant_a;
    let other = seed_tenant(&app.storage, "speech-caps-other").await;
    app.storage
        .put_speech_cap(&SpeechCap {
            tenant_id: None,
            provider: "elevenlabs".into(),
            kind: SpeechCapKind::Platform,
            unit: fcp_core::speech::CapUnit::Characters,
            monthly_characters: Some(100),
        })
        .await
        .unwrap();
    let kinds = |raised: &[SpeechEvent]| -> Vec<(String, &'static str, u64)> {
        raised
            .iter()
            .map(|e| match e {
                SpeechEvent::CapNear {
                    tenant_id, used, ..
                } => (tenant_id.to_string(), "near", *used),
                SpeechEvent::CapReached {
                    tenant_id, used, ..
                } => (tenant_id.to_string(), "reached", *used),
                SpeechEvent::CapCleared {
                    tenant_id, reason, ..
                } => (
                    tenant_id.to_string(),
                    if reason == "month" {
                        "cleared: month"
                    } else {
                        "cleared: cap"
                    },
                    0,
                ),
            })
            .collect()
    };
    let now = SystemTime::now();
    assert!(fcp_api_core::v1::speech::sweep_caps(&app.state, now)
        .await
        .is_empty());

    // A: 85 of 100, near. The other tenant: straight past the cap.
    app.storage
        .add_speech_usage(&[spoke(a, "elevenlabs", 85), spoke(other, "elevenlabs", 150)])
        .await
        .unwrap();
    let raised = fcp_api_core::v1::speech::sweep_caps(&app.state, now).await;
    let mut got = kinds(&raised);
    got.sort();
    let mut want = vec![
        (a.to_string(), "near", 85),
        (other.to_string(), "reached", 150),
    ];
    want.sort();
    assert_eq!(got, want);
    let SpeechEvent::CapNear { month, cap, .. } = raised
        .iter()
        .find(|e| matches!(e, SpeechEvent::CapNear { .. }))
        .unwrap()
    else {
        unreachable!()
    };
    assert_eq!(*cap, 100);
    assert_eq!(month.len(), 7, "YYYY-MM: {month}");
    // Said once.
    assert!(fcp_api_core::v1::speech::sweep_caps(&app.state, now)
        .await
        .is_empty());
    // A reaches it.
    app.storage
        .add_speech_usage(&[spoke(a, "elevenlabs", 20)])
        .await
        .unwrap();
    let raised = fcp_api_core::v1::speech::sweep_caps(&app.state, now).await;
    assert_eq!(kinds(&raised), [(a.to_string(), "reached", 105)]);
    assert!(fcp_api_core::v1::speech::sweep_caps(&app.state, now)
        .await
        .is_empty());
    assert!(fcp_events::PlatformEvent::EVENT_TYPES.contains(&"speech.cap_reached"));

    // The other tenant's cap raised past its use: its warnings cleared,
    // once; passing the new cap is said again.
    app.storage
        .put_speech_cap(&SpeechCap {
            tenant_id: Some(other),
            provider: "elevenlabs".into(),
            kind: SpeechCapKind::Platform,
            unit: fcp_core::speech::CapUnit::Characters,
            monthly_characters: Some(1_000),
        })
        .await
        .unwrap();
    let raised = fcp_api_core::v1::speech::sweep_caps(&app.state, now).await;
    assert_eq!(kinds(&raised), [(other.to_string(), "cleared: cap", 0)]);
    assert!(fcp_api_core::v1::speech::sweep_caps(&app.state, now)
        .await
        .is_empty());
    app.storage
        .add_speech_usage(&[spoke(other, "elevenlabs", 700)])
        .await
        .unwrap();
    let raised = fcp_api_core::v1::speech::sweep_caps(&app.state, now).await;
    assert_eq!(kinds(&raised), [(other.to_string(), "near", 850)]);
    // The month turns: every warning of the last one cleared.
    let next = fcp_core::speech::month_of(now).1 + std::time::Duration::from_secs(3600);
    let raised = fcp_api_core::v1::speech::sweep_caps(&app.state, next).await;
    let mut got = kinds(&raised);
    got.sort();
    let mut want = vec![
        (a.to_string(), "cleared: month", 0),
        (other.to_string(), "cleared: month", 0),
    ];
    want.sort();
    assert_eq!(got, want);
    assert!(fcp_api_core::v1::speech::sweep_caps(&app.state, next)
        .await
        .is_empty());

    // Prices: the platform's on its provider, the tenant's on its account.
    let priced = app
        .admin(
            Method::PUT,
            "/api/v1/system/speech",
            Some(json!({ "held_back": [], "prices": { "elevenlabs": 30.0 } })),
        )
        .await;
    assert_eq!(priced.status, StatusCode::OK, "{}", priced.text);
    for bad in [json!({ "elevenlabs": -1.0 }), json!({ "account:x": 1.0 })] {
        let r = app
            .admin(
                Method::PUT,
                "/api/v1/system/speech",
                Some(json!({ "held_back": [], "prices": bad })),
            )
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.text);
    }
    let made = app
        .admin(
            Method::POST,
            "/api/v1/speech/accounts",
            Some(json!({ "name": "Priced", "kind": "openai", "secret": "sk",
                         "price_per_million": 15.0 })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["price_per_million"], 15.0);
    let account = made.json["provider"].as_str().unwrap().to_string();
    app.storage
        .add_speech_usage(&[spoke(a, &account, 2_000_000), spoke(a, "piper", 9)])
        .await
        .unwrap();
    let usage = app.admin(Method::GET, "/api/v1/speech/usage", None).await;
    assert_eq!(usage.status, StatusCode::OK, "{}", usage.text);
    let cost = |p: &str| {
        usage
            .json
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["provider"] == p)
            .map(|r| r["estimated_cost"].clone())
            .unwrap()
    };
    assert_eq!(cost("elevenlabs"), json!(0.0032), "{}", usage.text);
    assert_eq!(cost(&account), json!(30.0), "{}", usage.text);
    assert_eq!(cost("piper"), Value::Null, "{}", usage.text);
    app.finish().await;
}

/// `docs/SPEECH_CAPS.md` C3: for a tenant with a site, the sweep keeps each
/// capped provider's cap and the month's speech by where it was spoken, for
/// the journal to carry down; written only when it changes, gone with the
/// cap. A tenant without a site gets none.
#[tokio::test]
async fn speech_caps_are_carried_to_a_tenant_s_sites() {
    use fcp_core::speech::{SpeechCap, SpeechCapKind, SpeechUsage, SpeechUsageStore};
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let site = app
        .admin(
            Method::POST,
            "/api/v1/sites",
            Some(json!({ "name": "capped-site" })),
        )
        .await;
    assert!(site.status.is_success(), "{}", site.text);
    let site_id = site.json["id"].as_str().unwrap().to_string();
    let hour = SystemTime::UNIX_EPOCH
        + std::time::Duration::from_secs(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                / 3600
                * 3600,
        );
    let spoke = |tenant, n| SpeechUsage {
        tenant_id: tenant,
        provider: "elevenlabs".into(),
        hour,
        requests: 1,
        characters: n,
        synthesized_characters: n,
        recognized_ms: 0,
        site_id: None,
    };
    let a = app.tenant_a;
    let b = app.tenant_b;
    app.storage
        .put_speech_cap(&SpeechCap {
            tenant_id: None,
            provider: "elevenlabs".into(),
            kind: SpeechCapKind::Platform,
            unit: fcp_core::speech::CapUnit::Characters,
            monthly_characters: Some(1000),
        })
        .await
        .unwrap();
    app.storage
        .add_speech_usage(&[spoke(a, 30), spoke(b, 40)])
        .await
        .unwrap();
    app.storage
        .put_site_speech_usage(&site_id, &[spoke(a, 70)])
        .await
        .unwrap();
    let journaled = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM sync_journal WHERE table_name = 'site_speech_caps'",
        )
        .fetch_one(app.storage.pool())
        .await
        .unwrap()
    };

    fcp_api_core::v1::speech::sweep_caps(&app.state, SystemTime::now()).await;
    let rows = app.storage.site_speech_caps(&a).await.unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].cap, 1000);
    assert_eq!(rows[0].used.get(""), Some(&30));
    assert_eq!(rows[0].used.get(&site_id), Some(&70));
    assert_eq!(rows[0].used_elsewhere(&site_id), 30);
    assert!(
        app.storage.site_speech_caps(&b).await.unwrap().is_empty(),
        "tenant B has no site"
    );
    // Unchanged: nothing more journaled.
    let once = journaled().await;
    fcp_api_core::v1::speech::sweep_caps(&app.state, SystemTime::now()).await;
    assert_eq!(
        journaled().await,
        once,
        "an unchanged cap is not written again"
    );

    // The cap gone: so is the site's row.
    app.storage
        .delete_speech_cap(
            None,
            "elevenlabs",
            SpeechCapKind::Platform,
            fcp_core::speech::CapUnit::Characters,
        )
        .await
        .unwrap();
    fcp_api_core::v1::speech::sweep_caps(&app.state, SystemTime::now()).await;
    assert!(app.storage.site_speech_caps(&a).await.unwrap().is_empty());

    // At a site, what the link carried is read as the platform's cap on the
    // tenant, and what was spoken elsewhere counts toward it.
    let (month, _) = fcp_core::speech::month_of(SystemTime::now());
    app.storage
        .put_carried_speech_cap(
            &b,
            "openai-cloud",
            fcp_core::speech::CapUnit::Characters,
            month,
            500,
            120,
        )
        .await
        .unwrap();
    let caps = app.storage.all_speech_caps().await.unwrap();
    assert_eq!(
        fcp_core::speech::effective_cap(
            &caps,
            &b,
            "openai-cloud",
            fcp_core::speech::CapUnit::Characters
        ),
        Some(500)
    );
    let used = app.storage.used_since(month).await.unwrap();
    assert!(
        used.contains(&(
            b,
            "openai-cloud".to_string(),
            fcp_core::speech::CapUnit::Characters,
            120
        )),
        "{used:?}"
    );
    app.storage
        .delete_carried_speech_cap(&b, "openai-cloud", fcp_core::speech::CapUnit::Characters)
        .await
        .unwrap();
    assert!(app.storage.all_speech_caps().await.unwrap().is_empty());
    app.finish().await;
}

/// `docs/TENANT_RECOGNITION.md` R2: a tenant chooses what hears it — one of
/// the server's recognizers the platform offers, or its own account that
/// hears (Deepgram) — and the language it is heard in; a voice provider
/// that cannot speak, or a recognizer that cannot hear, is refused; the
/// default recognizer cannot be held back.
#[tokio::test]
async fn a_tenant_chooses_what_hears_it() {
    use axum::routing::get;
    let router = Router::new().route(
        "/v1/providers",
        get(|| async {
            axum::Json(json!([
                { "name": "piper", "is_default": true, "speaks": true, "hears": false },
                { "name": "deepgram", "is_default": false, "speaks": false, "hears": true,
                  "is_default_recognizer": true },
                { "name": "whisper", "is_default": false, "speaks": false, "hears": true },
            ]))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let app = app.with_tts(&url).await;
    app.create_user_with_role("heardta", "tenant_admin").await;
    let login = app.login("heardta", PASSWORD).await;
    let ta = login.json["token"].as_str().unwrap().to_string();

    let made = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/speech/accounts",
            Some(json!({ "name": "Our ears", "kind": "deepgram", "secret": "dg" })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let ears = made.json["provider"].as_str().unwrap().to_string();

    let providers = app
        .send_as(&ta, Method::GET, "/api/v1/speech/providers", None)
        .await;
    assert_eq!(providers.status, StatusCode::OK, "{}", providers.text);
    let find = |name: &str| {
        providers
            .json
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name}: {}", providers.text))
    };
    assert_eq!(
        (find(&ears)["speaks"].clone(), find(&ears)["hears"].clone()),
        (json!(false), json!(true))
    );
    assert_eq!(find("deepgram")["is_default_recognizer"], true);
    assert_eq!(find("piper")["hears"], false);

    let put = |body: Value| {
        let ta = ta.clone();
        let app = &app;
        async move {
            app.send_as(&ta, Method::PUT, "/api/v1/speech/settings", Some(body))
                .await
        }
    };
    let kept = put(json!({ "recognizer": ears, "recognition_language": "fr-CA" })).await;
    assert_eq!(kept.status, StatusCode::OK, "{}", kept.text);
    assert_eq!(kept.json["recognizer"], ears.as_str());
    assert_eq!(kept.json["recognition_language"], "fr-CA");
    let read = app
        .send_as(&ta, Method::GET, "/api/v1/speech/settings", None)
        .await;
    assert_eq!(read.json["recognizer"], ears.as_str(), "{}", read.text);
    for (body, why) in [
        (
            json!({ "provider": ears }),
            "a Deepgram account does not speak",
        ),
        (json!({ "recognizer": "piper" }), "piper does not hear"),
        (json!({ "recognizer": "nope" }), "no such recognizer"),
    ] {
        let r = put(body).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{why}: {}", r.text);
    }
    assert_eq!(
        put(json!({ "recognizer": "whisper" })).await.status,
        StatusCode::OK
    );

    // Held back: not the tenant's to choose; the default recognizer never.
    let held = app
        .admin(
            Method::PUT,
            "/api/v1/system/speech",
            Some(json!({ "held_back": ["whisper"] })),
        )
        .await;
    assert_eq!(held.status, StatusCode::OK, "{}", held.text);
    let offer = held.json["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "whisper")
        .cloned()
        .unwrap();
    assert_eq!(
        (offer["hears"].clone(), offer["offered"].clone()),
        (json!(true), json!(false))
    );
    assert_eq!(
        put(json!({ "recognizer": "whisper" })).await.status,
        StatusCode::FORBIDDEN
    );
    let default = app
        .admin(
            Method::PUT,
            "/api/v1/system/speech",
            Some(json!({ "held_back": ["deepgram"] })),
        )
        .await;
    assert_eq!(default.status, StatusCode::BAD_REQUEST, "{}", default.text);
    app.finish().await;
}

/// `docs/TENANT_RECOGNITION.md` R2b: a recording heard as a preview — by the
/// tenant's recognizer (the server's choice, the tenant named), or one
/// named; an account that only hears tested by hearing the default voice.
#[tokio::test]
async fn a_tenant_hears_a_preview_and_tests_an_account_that_hears() {
    use axum::routing::{get, post};
    let router = Router::new()
        .route(
            "/v1/providers",
            get(|| async {
                axum::Json(json!([
                    { "name": "piper", "is_default": true, "speaks": true, "hears": false },
                    { "name": "deepgram", "is_default": false, "speaks": false, "hears": true,
                      "is_default_recognizer": true },
                ]))
            }),
        )
        .route(
            "/v1/synthesize",
            post(|| async { (StatusCode::OK, wav_bytes(800)) }),
        )
        .route(
            "/v1/transcribe",
            post(
                |axum::extract::Query(q): axum::extract::Query<
                    std::collections::HashMap<String, String>,
                >| async move {
                    // What it was asked for, as the text.
                    axum::Json(json!({
                        "text": format!(
                            "{}|{}",
                            q.get("provider").cloned().unwrap_or_default(),
                            q.get("tenant_id").cloned().unwrap_or_default(),
                        ),
                        "is_final": true,
                    }))
                },
            ),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let app = app.with_tts(&url).await;
    app.create_user_with_role("hearta", "tenant_admin").await;
    let login = app.login("hearta", PASSWORD).await;
    let ta = login.json["token"].as_str().unwrap().to_string();
    let tenant = app.tenant_a.to_string();
    let recording = wav_bytes(1600);

    let heard = app
        .send_raw(
            &ta,
            Method::POST,
            "/api/v1/speech/recognize",
            "audio/wav",
            recording.clone(),
        )
        .await;
    assert_eq!(heard.status, StatusCode::OK, "{}", heard.text);
    assert_eq!(
        heard.json["text"],
        format!("|{tenant}"),
        "the tenant's, chosen there"
    );

    let made = app
        .send_as(
            &ta,
            Method::POST,
            "/api/v1/speech/accounts",
            Some(json!({ "name": "Our ears", "kind": "deepgram", "secret": "dg" })),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    let ears = made.json["provider"].as_str().unwrap().to_string();
    let id = made.json["id"].as_str().unwrap().to_string();
    let named = app
        .send_raw(
            &ta,
            Method::POST,
            &format!("/api/v1/speech/recognize?recognizer={ears}"),
            "audio/wav",
            recording.clone(),
        )
        .await;
    assert_eq!(named.status, StatusCode::OK, "{}", named.text);
    assert_eq!(named.json["text"], format!("{ears}|{tenant}"));
    for (path, body, why) in [
        (
            "/api/v1/speech/recognize?recognizer=piper",
            recording.clone(),
            "piper does not hear",
        ),
        (
            "/api/v1/speech/recognize",
            b"not a wav".to_vec(),
            "not a WAV",
        ),
    ] {
        let r = app
            .send_raw(&ta, Method::POST, path, "audio/wav", body)
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{why}: {}", r.text);
    }

    // The account that only hears, tested: the default voice, heard by it.
    let tested = app
        .send_as(
            &ta,
            Method::POST,
            &format!("/api/v1/speech/accounts/{id}/test"),
            None,
        )
        .await;
    assert_eq!(tested.status, StatusCode::OK, "{}", tested.text);
    assert_eq!(tested.json["spoken"], "This is Our ears.");
    assert_eq!(tested.json["heard"], format!("{ears}|{tenant}"));
    app.finish().await;
}

/// `docs/TENANT_RECOGNITION.md` R3: what is heard is counted in seconds and
/// capped in minutes — on a recognizer, never the default one, and on an
/// account that both speaks and hears beside its characters — priced by the
/// minute, and warned of as speech is.
#[tokio::test]
async fn recognition_is_counted_capped_in_minutes_and_priced() {
    use axum::routing::get;
    use fcp_core::speech::{SpeechUsage, SpeechUsageStore};
    let router = Router::new().route(
        "/v1/providers",
        get(|| async {
            axum::Json(json!([
                { "name": "piper", "is_default": true, "speaks": true, "hears": false },
                { "name": "deepgram", "speaks": false, "hears": true, "is_default_recognizer": true },
                { "name": "whisper", "speaks": false, "hears": true },
            ]))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    let Some(app) = App::build(DeploymentMode::default(), None).await else {
        return;
    };
    let app = app.with_tts(&url).await;
    let put = |path: &str, body: Value| {
        let path = path.to_string();
        let app = &app;
        async move { app.admin(Method::PUT, &path, Some(body)).await }
    };
    // What a minute cap may go on, and a character cap.
    for (path, body, want) in [
        (
            "/api/v1/system/speech/caps/whisper",
            json!({ "monthly": 60, "unit": "minutes" }),
            StatusCode::NO_CONTENT,
        ),
        (
            "/api/v1/system/speech/caps/piper",
            json!({ "monthly": 60, "unit": "minutes" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/api/v1/system/speech/caps/deepgram",
            json!({ "monthly": 60, "unit": "minutes" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/api/v1/system/speech/caps/whisper",
            json!({ "monthly": 60 }),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let r = put(path, body.clone()).await;
        assert_eq!(r.status, want, "{path} {body}: {}", r.text);
    }

    // An OpenAI account: capped in both units at once.
    let made = app
        .admin(
            Method::POST,
            "/api/v1/speech/accounts",
            Some(
                json!({ "name": "Both ways", "kind": "openai", "secret": "sk",
                         "price_per_minute": 0.25 }),
            ),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);
    assert_eq!(made.json["price_per_minute"], 0.25);
    let account = made.json["provider"].as_str().unwrap().to_string();
    for body in [
        json!({ "monthly": 10, "unit": "minutes" }),
        json!({ "monthly": 1000 }),
    ] {
        let r = put(&format!("/api/v1/speech/caps/{account}"), body).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text);
    }

    // 50 minutes heard by whisper, 3 by the account, this month.
    let hour = SystemTime::UNIX_EPOCH
        + std::time::Duration::from_secs(
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                / 3600
                * 3600,
        );
    let heard = |provider: &str, ms| SpeechUsage {
        tenant_id: app.tenant_a,
        provider: provider.into(),
        hour,
        requests: 1,
        characters: 0,
        synthesized_characters: 0,
        recognized_ms: ms,
        site_id: None,
    };
    app.storage
        .add_speech_usage(&[heard("whisper", 3_000_000), heard(&account, 180_000)])
        .await
        .unwrap();
    let caps = app.admin(Method::GET, "/api/v1/speech/caps", None).await;
    assert_eq!(caps.status, StatusCode::OK, "{}", caps.text);
    let row = |provider: &str, unit: &str| {
        caps.json
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["provider"] == provider && r["unit"] == unit)
            .cloned()
            .unwrap_or_else(|| panic!("{provider} {unit}: {}", caps.text))
    };
    let whisper = row("whisper", "minutes");
    assert_eq!(
        (&whisper["cap"], &whisper["used"], &whisper["state"]),
        (&json!(60), &json!(50), &json!("near"))
    );
    assert_eq!(row(&account, "minutes")["used"], 3);
    assert_eq!(row(&account, "characters")["cap"], 1000);

    // Priced by the minute: the platform's, and the account's own.
    let priced = put(
        "/api/v1/system/speech",
        json!({ "held_back": [], "minute_prices": { "whisper": 0.5 } }),
    )
    .await;
    assert_eq!(priced.status, StatusCode::OK, "{}", priced.text);
    let usage = app.admin(Method::GET, "/api/v1/speech/usage", None).await;
    let period = |p: &str| {
        usage
            .json
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["provider"] == p)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        period("whisper")["recognized_seconds"],
        3000,
        "{}",
        usage.text
    );
    assert_eq!(
        period("whisper")["estimated_cost"],
        json!(25.0),
        "{}",
        usage.text
    );
    assert_eq!(
        period(&account)["estimated_cost"],
        json!(0.75),
        "{}",
        usage.text
    );

    // Warned of in minutes.
    let raised = fcp_api_core::v1::speech::sweep_caps(&app.state, SystemTime::now()).await;
    assert!(
        raised.iter().any(|e| matches!(e,
            fcp_events::SpeechEvent::CapNear { provider, unit, used, .. }
                if provider == "whisper" && unit == "minutes" && *used == 50)),
        "{raised:?}"
    );

    // Taken off by unit.
    let gone = app
        .admin(
            Method::DELETE,
            "/api/v1/system/speech/caps/whisper?unit=minutes",
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    let gone = app
        .admin(
            Method::DELETE,
            &format!("/api/v1/speech/caps/{account}?unit=minutes"),
            None,
        )
        .await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT, "{}", gone.text);
    app.finish().await;
}

/// Email relays (docs/VOICEMAIL_PIN_AND_EMAIL.md §2.5, E1): the platform's
/// and a tenant's own, the password kept but never returned, a test email
/// through each, and a tenant administrator kept to its own.
#[tokio::test]
async fn email_relays_are_kept_and_tried() {
    let app = require_app!();
    let platform_mail = fcp_testkit::SmtpSink::start().await;
    let tenant_mail = fcp_testkit::SmtpSink::start().await;

    let none = app
        .admin(Method::GET, "/api/v1/system/email/relay", None)
        .await;
    assert_eq!(none.status, StatusCode::OK, "{}", none.text);
    assert!(none.json["relay"].is_null(), "{}", none.text);

    // The sink offers no AUTH: the relays it stands for take none.
    let relay = |sink: &fcp_testkit::SmtpSink, from: &str| {
        json!({ "host": sink.host(), "port": sink.port(), "security": "none",
                 "from_address": from, "from_name": "Phones",
                 "reply_to": "help@example.com" })
    };
    let with_login = |sink: &fcp_testkit::SmtpSink| {
        let mut r = relay(sink, "platform@example.com");
        r["username"] = json!("mailer");
        r["password"] = json!("s3cret-relay");
        r
    };
    let bad = app
        .admin(
            Method::PUT,
            "/api/v1/system/email/relay",
            Some(json!({ "host": "smtp.example.com", "from_address": "nobody" })),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    let put = app
        .admin(
            Method::PUT,
            "/api/v1/system/email/relay",
            Some(with_login(&platform_mail)),
        )
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);
    assert_eq!(put.json["has_password"], true, "{}", put.text);
    assert!(!put.text.contains("s3cret-relay"), "{}", put.text);

    // Saved again without a password: the kept one stays.
    let mut again = with_login(&platform_mail);
    again.as_object_mut().unwrap().remove("password");
    let put = app
        .admin(Method::PUT, "/api/v1/system/email/relay", Some(again))
        .await;
    assert_eq!(put.json["has_password"], true, "{}", put.text);
    let read = app
        .admin(Method::GET, "/api/v1/system/email/relay", None)
        .await;
    assert_eq!(read.json["relay"]["from_address"], "platform@example.com");
    assert!(!read.text.contains("s3cret-relay"), "{}", read.text);
    use fcp_core::email_relay::EmailRelayStore;
    let kept = app.storage.get_email_relay(None).await.unwrap().unwrap();
    assert_eq!(kept.relay.password.as_deref(), Some("s3cret-relay"));
    // A password without a username is refused; an empty one clears it.
    let mut orphan = relay(&platform_mail, "platform@example.com");
    orphan["password"] = json!("x");
    let bad = app
        .admin(Method::PUT, "/api/v1/system/email/relay", Some(orphan))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    let mut cleared = relay(&platform_mail, "platform@example.com");
    cleared["password"] = json!("");
    let put = app
        .admin(Method::PUT, "/api/v1/system/email/relay", Some(cleared))
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);
    assert_eq!(put.json["has_password"], false, "{}", put.text);

    // The platform's test email.
    let test = app
        .admin(
            Method::POST,
            "/api/v1/system/email/relay/test",
            Some(json!({ "to": "ops@example.com" })),
        )
        .await;
    assert_eq!(test.status, StatusCode::OK, "{}", test.text);
    assert_eq!(test.json["sent"], true, "{}", test.text);
    let got = platform_mail.wait_for(1, Duration::from_secs(10)).await;
    assert_eq!(got.len(), 1);
    assert!(got[0].subject().contains("Test email"), "{:?}", got[0]);

    // The tenant has none of its own: it sends through the platform's.
    let tenant = app.admin(Method::GET, "/api/v1/email/relay", None).await;
    assert_eq!(tenant.status, StatusCode::OK, "{}", tenant.text);
    assert!(tenant.json["relay"].is_null(), "{}", tenant.text);
    assert_eq!(tenant.json["platform_relay"], true, "{}", tenant.text);
    let test = app
        .admin(
            Method::POST,
            "/api/v1/email/relay/test",
            Some(json!({ "to": "ops@example.com" })),
        )
        .await;
    assert_eq!(test.json["sent"], true, "{}", test.text);
    assert_eq!(
        platform_mail
            .wait_for(2, Duration::from_secs(10))
            .await
            .len(),
        2
    );

    // Its own, then, used for its mail; an unsaved form can be tried first.
    let tried = app
        .admin(
            Method::POST,
            "/api/v1/email/relay/test",
            Some(json!({ "to": "ops@example.com",
                          "relay": relay(&tenant_mail, "tenant@example.com") })),
        )
        .await;
    assert_eq!(tried.json["sent"], true, "{}", tried.text);
    assert_eq!(
        tenant_mail.wait_for(1, Duration::from_secs(10)).await.len(),
        1
    );
    let own = app
        .admin(
            Method::PUT,
            "/api/v1/email/relay",
            Some(relay(&tenant_mail, "tenant@example.com")),
        )
        .await;
    assert_eq!(own.status, StatusCode::OK, "{}", own.text);
    assert_eq!(own.json["relay"]["from_address"], "tenant@example.com");
    let test = app
        .admin(
            Method::POST,
            "/api/v1/email/relay/test",
            Some(json!({ "to": "ops@example.com" })),
        )
        .await;
    assert_eq!(test.json["sent"], true, "{}", test.text);
    let got = tenant_mail.wait_for(2, Duration::from_secs(10)).await;
    assert_eq!(got.len(), 2);
    assert!(
        got[1]
            .header("From")
            .is_some_and(|f| f.contains("tenant@example.com")),
        "{:?}",
        got[1]
    );

    // A relay that is not there: the test says why.
    let dead = app
        .admin(
            Method::POST,
            "/api/v1/email/relay/test",
            Some(json!({ "to": "ops@example.com",
                          "relay": { "host": "127.0.0.1", "port": 1, "security": "none",
                                     "from_address": "x@example.com" } })),
        )
        .await;
    assert_eq!(dead.status, StatusCode::OK, "{}", dead.text);
    assert_eq!(dead.json["sent"], false, "{}", dead.text);
    assert!(dead.json["error"].as_str().is_some(), "{}", dead.text);

    // A tenant administrator keeps the tenant's and cannot reach the
    // platform's.
    app.create_user_with_role("mailta", "tenant_admin").await;
    let ta = session(&app, "mailta").await;
    let theirs = app
        .send_as(&ta, Method::GET, "/api/v1/email/relay", None)
        .await;
    assert_eq!(theirs.status, StatusCode::OK, "{}", theirs.text);
    let platform = app
        .send_as(&ta, Method::GET, "/api/v1/system/email/relay", None)
        .await;
    assert_eq!(platform.status, StatusCode::FORBIDDEN, "{}", platform.text);

    // Back to the platform's, and the platform's forgotten.
    let back = app.admin(Method::DELETE, "/api/v1/email/relay", None).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.text);
    assert!(back.json["relay"].is_null(), "{}", back.text);
    let gone = app
        .admin(Method::DELETE, "/api/v1/system/email/relay", None)
        .await;
    assert_eq!(gone.status, StatusCode::OK, "{}", gone.text);
    let test = app
        .admin(
            Method::POST,
            "/api/v1/email/relay/test",
            Some(json!({ "to": "ops@example.com" })),
        )
        .await;
    assert_eq!(test.status, StatusCode::BAD_REQUEST, "{}", test.text);
}

/// Voicemail by email's settings and record (`docs/VOICEMAIL_PIN_AND_EMAIL.md`
/// §2.6, E2): a mailbox's address is checked and `delete_after_email` kept
/// by the admin's and the owner's routes; the events server alone reads a
/// message's audio from the internal route; every email sent is listed,
/// filtered and exported, a tenant's for the tenant and all of them for the
/// platform.
#[tokio::test]
async fn voicemail_email_settings_and_deliveries() {
    let mut app = require_app!();
    let mail = fcp_testkit::SmtpSink::start().await;
    let (_, mailbox) = app.user_with_mailbox("mailbob", "+15185550177").await;
    let path = format!("/api/v1/voicemail/mailboxes/{mailbox}");

    let bad = app
        .admin(
            Method::PUT,
            &path,
            Some(json!({ "email_address": "bob at example" })),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    let put = app
        .admin(
            Method::PUT,
            &path,
            Some(
                json!({ "email_notification": true, "email_address": " bob@example.com ",
                          "delete_after_email": true }),
            ),
        )
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);
    let read = app.admin(Method::GET, &path, None).await;
    assert_eq!(read.json["delete_after_email"], true, "{}", read.text);
    assert_eq!(
        read.json["email_address"], "bob@example.com",
        "{}",
        read.text
    );

    // The owner turns it off on their own page; an empty address clears it.
    let bob = session(&app, "mailbob").await;
    let mine = app
        .send_as(
            &bob,
            Method::PUT,
            "/api/v1/me/voicemail",
            Some(json!({ "delete_after_email": false, "email_address": "" })),
        )
        .await;
    assert_eq!(mine.status, StatusCode::OK, "{}", mine.text);
    let mine = app
        .send_as(&bob, Method::GET, "/api/v1/me/voicemail", None)
        .await;
    assert_eq!(mine.json["delete_after_email"], false, "{}", mine.text);
    assert!(mine.json["email_address"].is_null(), "{}", mine.text);

    // A message's audio, for the events server and nobody else.
    let message = app.leave_message(&mailbox, "+15185550199").await;
    let audio = format!("/internal/voicemail/messages/{}/audio", message.id);
    let closed = app.admin(Method::GET, &audio, None).await;
    assert_eq!(
        closed.status,
        StatusCode::NOT_FOUND,
        "no events token here, no route: {}",
        closed.text
    );
    app.state = app
        .state
        .clone()
        .with_events_server_auth_token(Some("events-token-e2".into()));
    app.router = create_router(app.state.clone(), &test_api_config());
    let wrong = app.admin(Method::GET, &audio, None).await;
    assert_eq!(
        wrong.status,
        StatusCode::UNAUTHORIZED,
        "the admin's token is not it"
    );
    let right = app
        .send(
            Method::GET,
            &audio,
            &[(AUTH_HEADER, "Bearer events-token-e2")],
            None,
        )
        .await;
    assert_eq!(right.status, StatusCode::OK, "{}", right.text);
    assert_eq!(right.bytes, std::fs::read(&message.recording_path).unwrap());
    let missing = app
        .send(
            Method::GET,
            "/internal/voicemail/messages/no-such/audio",
            &[(AUTH_HEADER, "Bearer events-token-e2")],
            None,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // Two test emails, one sent and one not: both kept.
    let relay = json!({ "host": mail.host(), "port": mail.port(), "security": "none",
                        "from_address": "platform@example.com" });
    let put = app
        .admin(Method::PUT, "/api/v1/system/email/relay", Some(relay))
        .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text);
    let sent = app
        .admin(
            Method::POST,
            "/api/v1/email/relay/test",
            Some(json!({ "to": "ops@example.com" })),
        )
        .await;
    assert_eq!(sent.json["sent"], true, "{}", sent.text);
    let dead = app
        .admin(
            Method::POST,
            "/api/v1/email/relay/test",
            Some(json!({ "to": "ops@example.com",
                          "relay": { "host": "127.0.0.1", "port": 1, "security": "none",
                                     "from_address": "x@example.com" } })),
        )
        .await;
    assert_eq!(dead.json["sent"], false, "{}", dead.text);

    let list = app
        .admin(Method::GET, "/api/v1/email/deliveries", None)
        .await;
    assert_eq!(list.status, StatusCode::OK, "{}", list.text);
    assert_eq!(list.body["total"], 2, "{}", list.text);
    assert_eq!(
        list.json[0]["status"], "failed",
        "newest first: {}",
        list.text
    );
    assert_eq!(list.json[0]["kind"], "test");
    assert!(list.json[0]["error"].as_str().is_some(), "{}", list.text);
    assert_eq!(list.json[1]["status"], "sent");
    assert!(list.json[1]["sent_at"].as_str().is_some(), "{}", list.text);
    let failed = app
        .admin(Method::GET, "/api/v1/email/deliveries?status=failed", None)
        .await;
    assert_eq!(failed.body["total"], 1, "{}", failed.text);
    let paged = app
        .admin(Method::GET, "/api/v1/email/deliveries?limit=1", None)
        .await;
    let cursor = paged.body["next_cursor"]
        .as_str()
        .expect("a next page")
        .to_string();
    let next = app
        .admin(
            Method::GET,
            &format!("/api/v1/email/deliveries?limit=1&cursor={cursor}"),
            None,
        )
        .await;
    assert_eq!(next.json[0]["status"], "sent", "{}", next.text);
    assert!(next.body["next_cursor"].is_null(), "{}", next.text);
    let bad = app
        .admin(Method::GET, "/api/v1/email/deliveries?status=lost", None)
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.text);
    let csv = app
        .admin(Method::GET, "/api/v1/email/deliveries/export", None)
        .await;
    assert_eq!(csv.status, StatusCode::OK, "{}", csv.text);
    assert!(csv.text.starts_with("id,tenant_id,kind,"), "{}", csv.text);
    assert_eq!(csv.text.lines().count(), 3, "{}", csv.text);

    // The platform sees every tenant's, or its own alone.
    let all = app
        .admin(Method::GET, "/api/v1/system/email/deliveries", None)
        .await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.text);
    assert_eq!(all.body["total"], 2, "{}", all.text);
    let own = app
        .admin(
            Method::GET,
            "/api/v1/system/email/deliveries?tenant=platform",
            None,
        )
        .await;
    assert_eq!(own.body["total"], 0, "{}", own.text);
    let jsonl = app
        .admin(
            Method::GET,
            "/api/v1/system/email/deliveries/export?format=jsonl",
            None,
        )
        .await;
    assert_eq!(jsonl.text.lines().count(), 2, "{}", jsonl.text);

    // A tenant administrator reads the tenant's, not the platform's.
    app.create_user_with_role("mailta2", "tenant_admin").await;
    let ta = session(&app, "mailta2").await;
    let theirs = app
        .send_as(&ta, Method::GET, "/api/v1/email/deliveries", None)
        .await;
    assert_eq!(theirs.status, StatusCode::OK, "{}", theirs.text);
    let platform = app
        .send_as(&ta, Method::GET, "/api/v1/system/email/deliveries", None)
        .await;
    assert_eq!(platform.status, StatusCode::FORBIDDEN, "{}", platform.text);

    // Forgotten with the call records; nothing still being tried is.
    use fcp_core::email_delivery::EmailDeliveryStore;
    let tenant: fcp_core::TenantId = list.json[0]["tenant_id"].as_str().unwrap().parse().unwrap();
    let gone = app
        .storage
        .delete_email_deliveries_before(
            Some(&tenant),
            std::time::SystemTime::now() + Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(gone, 2);
}

/// docs/VOICEMAIL_PIN_AND_EMAIL.md V2: a mailbox's lock and a hoteling
/// PIN's kept in the sign-in lockout history (the extension or username,
/// the numbers or phones the wrong PINs came from, no end for a lock until
/// unlocked), lifted there by an unlock; a hoteling PIN set under the
/// policy, counted, shown and unlocked; a site's lockout kept once under
/// its own id and brought up to date when it comes again.
#[tokio::test]
async fn pin_lockouts_are_kept_with_the_sign_in_history() {
    use fcp_core::sign_in_security::{LockoutKind, SignInSecurityStore};
    let app = require_app!();
    let (_, mailbox) = app.user_with_mailbox("wade", "+15550010013").await;
    let stored = app.storage.get_mailbox(&mailbox).await.unwrap().unwrap();

    // Three wrong PINs, a lock until someone unlocks it.
    for caller in ["+15550002222", "+15550003333", "+15550002222"] {
        app.storage
            .record_pin_failure(&app.tenant_a, &mailbox, Some(caller), 3, 0)
            .await
            .unwrap();
    }
    let history = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/lockouts?kind=voicemail_pin",
            None,
        )
        .await;
    assert_eq!(history.status, StatusCode::OK, "{}", history.text);
    let row = history.json[0].clone();
    assert_eq!(row["kind"], "voicemail_pin", "{row}");
    assert_eq!(row["username"], json!(stored.extension), "{row}");
    assert_eq!(
        row["source_ips"],
        json!(["+15550003333", "+15550002222"]),
        "{row}"
    );
    assert_eq!(row["attempts"], 3, "{row}");
    assert_eq!(row["locked_until"], Value::Null, "{row}");
    assert_eq!(row["running"], true, "{row}");
    assert_eq!(row["tenant_id"], json!(app.tenant_a.to_string()), "{row}");

    // Unlocked: lifted in the history, by whom.
    let unlock = app
        .admin(
            Method::POST,
            &format!("/api/v1/voicemail/mailboxes/{mailbox}/unlock"),
            None,
        )
        .await;
    assert_eq!(unlock.status, StatusCode::OK, "{}", unlock.text);
    let history = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/lockouts?kind=voicemail_pin",
            None,
        )
        .await;
    let row = history.json[0].clone();
    assert_eq!(row["running"], false, "{row}");
    assert!(row["unlocked_by"].is_string(), "{row}");

    // A hoteling PIN is set under the policy.
    app.create_user_with_role("hank", "end_user").await;
    let path = "/api/v1/users/hank";
    let weak = app
        .admin(Method::PUT, path, Some(json!({ "pin": "1234" })))
        .await;
    assert_eq!(weak.status, StatusCode::BAD_REQUEST, "{}", weak.text);
    assert!(weak.text.contains("easy to guess"), "{}", weak.text);
    let set = app
        .admin(Method::PUT, path, Some(json!({ "pin": "582947" })))
        .await;
    assert_eq!(set.status, StatusCode::OK, "{}", set.text);
    let hank = app.admin(Method::GET, path, None).await;
    assert_eq!(hank.json["hoteling_pin_locked"], false, "{}", hank.text);
    let hank_id = hank.json["id"].as_str().unwrap().to_string();

    // Six wrong PINs at a host (the platform's default) lock it for half
    // an hour.
    for _ in 0..6 {
        app.storage
            .record_user_pin_failure(&app.tenant_a, &hank_id, Some("dev-lobby"), 6, 1800)
            .await
            .unwrap();
    }
    let hank = app.admin(Method::GET, path, None).await;
    assert_eq!(hank.json["hoteling_pin_locked"], true, "{}", hank.text);
    assert!(
        hank.json["hoteling_pin_locked_until"].is_string(),
        "{}",
        hank.text
    );
    let listed = app.admin(Method::GET, "/api/v1/users?q=hank", None).await;
    assert_eq!(
        listed.json[0]["hoteling_pin_locked"], true,
        "{}",
        listed.text
    );
    let history = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/lockouts?kind=hoteling_pin",
            None,
        )
        .await;
    let row = history.json[0].clone();
    assert_eq!(row["username"], "hank", "{row}");
    assert_eq!(row["source_ips"], json!(["dev-lobby"]), "{row}");
    assert!(row["locked_until"].is_string(), "{row}");
    assert!(row["secs_left"].as_u64().unwrap() > 1700, "{row}");

    // Unlocked by an administrator.
    let unlock = app
        .admin(Method::POST, &format!("{path}/pin/unlock"), None)
        .await;
    assert_eq!(unlock.status, StatusCode::OK, "{}", unlock.text);
    assert_eq!(unlock.json["hoteling_pin_locked"], false, "{}", unlock.text);
    let history = app
        .admin(
            Method::GET,
            "/api/v1/system/sign-in-security/lockouts?kind=hoteling_pin",
            None,
        )
        .await;
    assert_eq!(history.json[0]["running"], false, "{}", history.text);

    // What a site's link ships: both lockouts, lifted; kept at a cloud once
    // under the site's id, and updated when shipped again.
    let shipped = app.storage.lockouts_after(0, 100).await.unwrap();
    let (_, hoteling) = shipped
        .iter()
        .find(|(_, l)| l.record.kind == LockoutKind::HotelingPin)
        .cloned()
        .expect("the hoteling lockout is shipped");
    assert!(hoteling.unlocked_at.is_some(), "{hoteling:?}");
    let mut running = hoteling.clone();
    running.unlocked_at = None;
    running.unlocked_by = None;
    app.storage
        .record_site_lockout("site-test", &running)
        .await
        .unwrap();
    app.storage
        .record_site_lockout("site-test", &hoteling)
        .await
        .unwrap();
    let kept = app
        .storage
        .list_lockouts(Some(LockoutKind::HotelingPin), Some("hank"), None, 10)
        .await
        .unwrap();
    let at_site: Vec<_> = kept
        .iter()
        .filter(|l| l.site_id.as_deref() == Some("site-test"))
        .collect();
    assert_eq!(at_site.len(), 1, "{kept:?}");
    assert!(at_site[0].unlocked_at.is_some(), "{kept:?}");
    // A site's rows are not shipped on again.
    assert!(app
        .storage
        .lockouts_after(0, 100)
        .await
        .unwrap()
        .iter()
        .all(|(_, l)| l.site_id.is_none()),);
}
