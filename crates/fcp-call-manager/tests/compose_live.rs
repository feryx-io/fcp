//! The shipped stack, live (`docs/NIGHTLY_STACK.md` phase 2): the
//! images the Images workflow built, brought up by `docker compose` with
//! the shipped `.env`, and used as a phone would. Unlike `compose_stack.rs`
//! this test starts nothing: it expects the stack on the compose file's
//! ports and is gated on `FCP_LIVE_STACK`, which the workflow's `stack`
//! job sets — `fresh` for a stack that has never been used, when the
//! test makes the tenant, the users and their extensions through the
//! admin API; `upgraded` for a stack that was `fresh` on the previous
//! release and has been upgraded in place to this one
//! (`docs/DEEP_TESTING.md` D5c), when they must all still be there and
//! the call manager must run this release; `restored` for the same stack
//! after `backup.sh`, `down -v` and `restore.sh`, likewise. In
//! both, every service answers its health check, two phones register at
//! the call manager (one over SIPS with the stack's own CA, given as
//! `FCP_LIVE_CA`), one calls the other and a tone is heard through the
//! container's media path, the admin's node list has the call manager
//! with its release and no skew, and the call's record reaches the
//! database through the job worker. A prompt uploaded through the admin
//! is a file every node that plays prompts opens at the path its row
//! names (the shared `prompts` volume), and it comes back with a restore.
//! `system` (`docs/SCHEDULED_BACKUPS.md` B3c) is the restored stack with
//! restores switched on: a backup to a directory through the admin, a user
//! made after it, the whole system restored from the admin to that point —
//! the user gone, the old database kept, every service healthy again, the
//! prompt still opened, and a call carried.
//! `populate` and `populated` (`docs/DEEP_TESTING_2.md` D5c) bracket an
//! upgrade from a release tag: on the old release, what it has of an SNMP
//! destination, a backup destination with a backup, and a provider
//! account, each with a secret sealed by it; after the upgrade, each is
//! still there and its secret still opens — a test trap reaches a manager
//! with the community, the backup's point is listed and another backup
//! runs, the account checks against the provider with its key.
//! Skipped, with a notice, when
//! `FCP_LIVE_STACK` is unset, so `cargo test --all-targets` never waits
//! on a stack.

use fcp_testkit::compose::ComposeStack;
use fcp_testkit::smoke::{http_request, loopback, trust_ca};
use fcp_testkit::Phone;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

const REALM: &str = "fcp.local"; // the compose call manager's realm
const TENANT: &str = "live";
/// One the admin API's password policy accepts.
const PASSWORD: &str = "Alice-lives-2026!";
const A_WHILE: Duration = Duration::from_secs(20);
/// The compose call manager's node id.
const CALL_MANAGER_NODE: &str = "cm-docker-01";

/// The prompt the live test uploads, and the containers that must open it:
/// the admin writes it into the `prompts` volume, and these play prompts.
const PROMPT: &str = "live_prompt";
const PROMPT_READERS: [&str; 4] = [
    "fcp-call-manager",
    "fcp-ivr",
    "fcp-voicemail",
    "fcp-conference",
];

/// Every service the compose file runs by default, by the health URL the
/// testkit read from it.
const SERVICES: [&str; 12] = [
    "fcp-events-server",
    "fcp-admin",
    "fcp-api-gateway",
    "fcp-call-manager",
    "fcp-conference",
    "fcp-ivr",
    "fcp-voicemail",
    "fcp-presence",
    "fcp-sbc",
    "fcp-media",
    "fcp-webrtc-gw",
    "fcp-jobs",
];

#[derive(PartialEq)]
enum Mode {
    Fresh,
    Upgraded,
    Restored,
}

impl Mode {
    fn name(&self) -> &'static str {
        match self {
            Mode::Fresh => "fresh",
            Mode::Upgraded => "upgraded",
            Mode::Restored => "restored",
        }
    }
}

struct Admin {
    token: String,
}

impl Admin {
    async fn call(
        &self,
        method: &str,
        path: &str,
        tenant: Option<&str>,
        body: Option<&str>,
    ) -> (u16, serde_json::Value) {
        let bearer = format!("Bearer {}", self.token);
        let mut headers = vec![
            ("Authorization", bearer.as_str()),
            ("Content-Type", "application/json"),
        ];
        if let Some(tenant) = tenant {
            headers.push(("x-fcp-tenant-id", tenant));
        }
        let url = loopback(8080, path);
        let (code, text) = http_request(method, &url, &headers, body)
            .await
            .unwrap_or_else(|e| panic!("{method} {url}: {e}"));
        (
            code,
            serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)),
        )
    }

    /// The live prompt's file as its row names it: made and uploaded when
    /// `upload`, found otherwise; `None` when the row has no audio.
    async fn prompt_audio(&self, tenant: &str, upload: bool) -> Option<String> {
        let (code, listed) = self
            .call("GET", "/api/v1/prompts?limit=200", Some(tenant), None)
            .await;
        assert_eq!(code, 200, "{listed}");
        let found = listed["data"]
            .as_array()
            .and_then(|list| list.iter().find(|p| p["name"] == PROMPT))
            .cloned();
        let prompt = match found {
            Some(p) => p,
            None if upload => {
                let body =
                    format!(r#"{{"name":"{PROMPT}","language":"en-US","source_type":"file"}}"#);
                let (code, made) = self
                    .call("POST", "/api/v1/prompts", Some(tenant), Some(&body))
                    .await;
                assert!(code == 200 || code == 201, "{made}");
                made
            }
            None => panic!("the live prompt is gone: {listed}"),
        };
        let id = prompt["id"].as_str().expect("the prompt's id").to_string();
        if upload && prompt["has_audio"] != true {
            self.upload_audio(tenant, &id).await;
        }
        let (code, now) = self
            .call("GET", &format!("/api/v1/prompts/{id}"), Some(tenant), None)
            .await;
        assert_eq!(code, 200, "{now}");
        now["audio_path"].as_str().map(String::from)
    }

    /// A second of 8 kHz silence as the prompt's audio, by multipart.
    async fn upload_audio(&self, tenant: &str, id: &str) {
        let samples = 8000u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(samples * 2).to_le_bytes());
        wav.resize(wav.len() + (samples * 2) as usize, 0);
        let boundary = "fcp-live-boundary";
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"live.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(&wav);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let res = reqwest::Client::new()
            .post(loopback(8080, &format!("/api/v1/prompts/{id}/audio")))
            .bearer_auth(&self.token)
            .header("x-fcp-tenant-id", tenant)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .send()
            .await
            .expect("upload the prompt's audio");
        let code = res.status();
        assert!(
            code.is_success(),
            "upload: {code} {}",
            res.text().await.unwrap_or_default()
        );
    }

    /// The live tenant's id: made in a fresh stack, found in any other.
    async fn tenant(&self, mode: &Mode) -> String {
        if *mode == Mode::Fresh {
            let (code, made) = self
                .call(
                    "POST",
                    "/api/v1/tenants",
                    None,
                    Some(&serde_json::json!({ "name": TENANT }).to_string()),
                )
                .await;
            assert_eq!(code, 201, "{made}");
            let id = made["id"].as_str().expect("a tenant id").to_string();
            // The realm the phones register in is this tenant's.
            let (code, updated) = self
                .call(
                    "PUT",
                    &format!("/api/v1/tenants/{id}"),
                    None,
                    Some(&serde_json::json!({ "sip_domains": [REALM] }).to_string()),
                )
                .await;
            assert_eq!(code, 200, "{updated}");
            return id;
        }
        let (code, listed) = self.call("GET", "/api/v1/tenants", None, None).await;
        assert_eq!(code, 200, "{listed}");
        let tenants = listed
            .as_array()
            .cloned()
            .or_else(|| listed["data"].as_array().cloned())
            .unwrap_or_default();
        tenants
            .iter()
            .find(|t| t["name"] == TENANT)
            .and_then(|t| t["id"].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| {
                panic!(
                    "the {} stack has the tenant {TENANT}: {listed}",
                    mode.name()
                )
            })
    }

    /// A user with an extension that rings them.
    async fn user(&self, tenant: &str, username: &str, extension: &str) {
        let (code, made) = self
            .call(
                "POST",
                "/api/v1/users",
                Some(tenant),
                Some(
                    &serde_json::json!({
                        "username": username,
                        "password": PASSWORD,
                        "display_name": username,
                        "tenant_id": tenant,
                    })
                    .to_string(),
                ),
            )
            .await;
        assert_eq!(code, 201, "{made}");
        let id = made["id"].as_str().expect("a user id");
        let (code, ext) = self
            .call(
                "POST",
                "/api/v1/extensions",
                Some(tenant),
                Some(
                    &serde_json::json!({
                        "number": extension,
                        "target": { "type": "user", "id": id },
                        "tenant_id": tenant,
                    })
                    .to_string(),
                ),
            )
            .await;
        assert_eq!(code, 201, "{ext}");
    }

    /// The tenant's call records once at least `n` are stored.
    async fn call_records(&self, tenant: &str, n: usize) -> Vec<serde_json::Value> {
        let deadline = tokio::time::Instant::now() + A_WHILE;
        loop {
            let (code, cdrs) = self.call("GET", "/api/v1/cdrs", Some(tenant), None).await;
            assert_eq!(code, 200, "{cdrs}");
            let calls: Vec<serde_json::Value> = cdrs["data"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter(|r| r["kind"] == "call")
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if calls.len() >= n {
                return calls;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "{} of {n} call records reached the database: {cdrs}",
                calls.len()
            );
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_shipped_stack_carries_a_call() {
    let mode = match std::env::var("FCP_LIVE_STACK").as_deref() {
        Ok("fresh") => Mode::Fresh,
        Ok("upgraded") => Mode::Upgraded,
        Ok("restored") => Mode::Restored,
        // The whole-system restore and the configuration kept across an
        // upgrade have their own tests below.
        Ok("system" | "populate" | "populated") => return,
        Ok(other) => panic!(
            "FCP_LIVE_STACK is {other:?}; it is `fresh`, `upgraded`, `restored`, `system`, \
             `populate` or `populated`"
        ),
        Err(_) => {
            eprintln!("FCP_LIVE_STACK not set; skipping the live stack test");
            return;
        }
    };
    let stack = ComposeStack::load();
    let admin = Admin {
        token: stack.dotenv("FCP_ADMIN_AUTH_TOKEN"),
    };
    let cm_token = stack.dotenv("FCP_CALL_MANAGER_API_TOKEN");
    let ca = std::env::var("FCP_LIVE_CA").ok();
    if let Some(ca) = &ca {
        trust_ca(Path::new(ca));
    }

    // Every service answers the health check the compose file gave it.
    for name in SERVICES {
        let url = &stack.service(name).health_url;
        let (code, body) = http_request("GET", url, &[], None)
            .await
            .unwrap_or_else(|e| panic!("{name} {url}: {e}"));
        assert_eq!(code, 200, "{name} {url}: {body}");
    }

    // The admin serves its UI, not the placeholder a binary built without
    // it embeds (docs/DEEP_TESTING.md D7). Checked on the restored stack,
    // which always runs this release's images: a fresh one may be the
    // previous release's, from before the image built the UI.
    if mode == Mode::Restored {
        let (code, page) = http_request("GET", &loopback(8080, "/admin/"), &[], None)
            .await
            .expect("GET /admin/");
        assert_eq!(code, 200, "{page}");
        assert!(
            page.contains("<div id=\"root\"") && !page.contains("Admin UI not built"),
            "the admin image serves no UI: {page}"
        );
    }

    // The tenant and its users: made once, expected thereafter.
    let tenant = admin.tenant(&mode).await;
    if mode == Mode::Fresh {
        admin.user(&tenant, "alice", "1001").await;
        admin.user(&tenant, "bob", "1002").await;
    }

    // The records the stack holds already: none in a fresh one, and in
    // any other at least the fresh stack's call, read by this release.
    let before = if mode == Mode::Fresh {
        0
    } else {
        let records = admin.call_records(&tenant, 1).await;
        records.len()
    };

    // Two phones register with the sealed passwords, one of them over
    // SIPS with the CA the certs service made.
    let cm_sip: SocketAddr = "127.0.0.1:5060".parse().unwrap();
    let alice = Phone::new("alice", PASSWORD, REALM, cm_sip)
        .await
        .expect("phone binds");
    let bob = Phone::new("bob", PASSWORD, REALM, cm_sip)
        .await
        .expect("phone binds");
    assert_eq!(alice.register().await.expect("REGISTER"), 200);
    assert_eq!(bob.register().await.expect("REGISTER"), 200);
    if let Some(ca) = &ca {
        let cm_sips: SocketAddr = "127.0.0.1:5061".parse().unwrap();
        let secure = Phone::new_tls("alice", PASSWORD, REALM, cm_sips, Path::new(ca))
            .await
            .expect("TLS phone binds");
        assert_eq!(
            secure.register().await.expect("REGISTER over SIPS"),
            200,
            "the call manager's certificate is the certs service's, under its CA"
        );
    }

    // Alice calls Bob; a tone crosses the container's media path.
    let call = alice.call("1002").await.expect("INVITE sent");
    let Some(incoming) = bob.incoming(A_WHILE).await else {
        panic!("Bob's phone did not ring");
    };
    let bob_call = incoming.answer().await.expect("Bob answers");
    call.answered(A_WHILE)
        .await
        .expect("Alice hears the answer");
    call.media().play_tone(440.0, 4000);
    assert!(
        bob_call.media().heard(440, A_WHILE).await,
        "Bob hears Alice's tone through the stack"
    );
    assert_eq!(call.hangup().await.expect("BYE"), 200);
    assert!(bob_call.ended(A_WHILE).await);

    // The admin's node list has the call manager with its release, and the
    // cluster runs one release; the call manager's own status agrees.
    let (code, nodes) = admin.call("GET", "/api/v1/cluster/nodes", None, None).await;
    assert_eq!(code, 200, "{nodes}");
    let cm = nodes["nodes"]
        .as_array()
        .and_then(|list| list.iter().find(|n| n["node_id"] == CALL_MANAGER_NODE))
        .unwrap_or_else(|| panic!("the call manager on the node list: {nodes}"));
    let version = cm["version"]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| panic!("the node's release: {cm}"))
        .to_string();
    let (code, stats) = admin.call("GET", "/api/v1/cluster/stats", None, None).await;
    assert_eq!(code, 200, "{stats}");
    assert_eq!(stats["stats"]["version_skew"], false, "{stats}");
    let bearer = format!("Bearer {cm_token}");
    let (code, text) = http_request(
        "GET",
        &loopback(8084, "/status"),
        &[("Authorization", &bearer)],
        None,
    )
    .await
    .expect("the call manager's status");
    assert_eq!(code, 200, "{text}");
    let status: serde_json::Value = serde_json::from_str(&text).expect("status is JSON");
    assert_eq!(status["cluster_versions"]["skew"], false, "{status}");
    // Upgraded, the call manager runs this release: the images were built
    // from this checkout. Not on a run given other images to upgrade to
    // (`FCP_LIVE_VERSION=any`: a dispatch naming `image_tag`).
    let any_version = std::env::var("FCP_LIVE_VERSION").as_deref() == Ok("any");
    if mode == Mode::Upgraded && !any_version {
        assert_eq!(
            version,
            env!("CARGO_PKG_VERSION"),
            "the upgraded call manager runs this release"
        );
    }
    assert!(
        status["cluster_versions"]["versions"][&version]
            .as_array()
            .is_some_and(|nodes| nodes.iter().any(|n| n == CALL_MANAGER_NODE)),
        "the call manager groups itself under {version}: {status}"
    );

    // The call's record crossed the stream to the job worker and the
    // database, beside those the stack held: carried by the upgrade's
    // migrations, or by the dump.
    let records = admin.call_records(&tenant, before + 1).await;
    assert!(
        records.iter().all(|r| r["node_id"] == CALL_MANAGER_NODE),
        "every record is this call manager's: {records:?}"
    );
    // The prompt uploaded through the admin, opened at its row's path by
    // every node that plays prompts. Made when fresh, on the previous
    // release's compose project, which may keep uploads in the admin's /tmp
    // (before v0.25.681): checked once this release runs. After the upgrade
    // it is uploaded again if that lost it; restored, it must be there from
    // the backup.
    let path = admin
        .prompt_audio(&tenant, mode != Mode::Restored)
        .await
        .unwrap_or_else(|| panic!("the live prompt has no audio ({})", mode.name()));
    let mut path = path;
    if mode == Mode::Upgraded && !opened_by("fcp-call-manager", &path) {
        eprintln!("the live prompt's file did not survive the upgrade (kept in /tmp before); uploading it again");
        let (code, listed) = admin
            .call("GET", "/api/v1/prompts?limit=200", Some(&tenant), None)
            .await;
        assert_eq!(code, 200, "{listed}");
        let id = listed["data"]
            .as_array()
            .and_then(|l| l.iter().find(|p| p["name"] == PROMPT))
            .and_then(|p| p["id"].as_str())
            .expect("the live prompt")
            .to_string();
        admin.upload_audio(&tenant, &id).await;
        path = admin
            .prompt_audio(&tenant, false)
            .await
            .expect("audio after the upload");
    }
    for reader in PROMPT_READERS {
        if mode == Mode::Fresh {
            break;
        }
        assert!(
            opened_by(reader, &path),
            "{reader} cannot open the prompt the admin wrote at {path} ({})",
            mode.name()
        );
    }

    println!(
        "live stack ({}): {} on the node list, {} call record(s), release {version}",
        mode.name(),
        CALL_MANAGER_NODE,
        records.len()
    );
}

/// Whether `container` holds a non-empty file at `path`.
fn opened_by(container: &str, path: &str) -> bool {
    std::process::Command::new("docker")
        .args(["exec", container, "test", "-s", path])
        .status()
        .is_ok_and(|s| s.success())
}

/// The whole system restored from the admin (`docs/SCHEDULED_BACKUPS.md`
/// B3c), on the stack the earlier modes left, with
/// `docker-compose.restore.yml` on.
#[tokio::test]
async fn the_whole_system_is_restored_from_the_admin() {
    if std::env::var("FCP_LIVE_STACK").as_deref() != Ok("system") {
        eprintln!("FCP_LIVE_STACK is not `system`; skipping the whole-system restore");
        return;
    }
    let stack = ComposeStack::load();
    let admin = Admin {
        token: stack.dotenv("FCP_ADMIN_AUTH_TOKEN"),
    };
    // The WebRTC gateway's health check is HTTPS under the stack's own CA.
    if let Ok(ca) = std::env::var("FCP_LIVE_CA") {
        trust_ca(Path::new(&ca));
    }
    let tenant = admin.tenant(&Mode::Restored).await;

    // Restores are on: the backup service has the Docker socket.
    let (code, caps) = admin
        .call("GET", "/api/v1/system/backups/capabilities", None, None)
        .await;
    assert_eq!(code, 200, "{caps}");
    assert_eq!(caps["full_restore"], true, "restores switched on: {caps}");

    // A destination in the backup service's own volume, and a backup now.
    let body = serde_json::json!({
        "name": "Live restore",
        "target": { "type": "directory", "path": "/var/lib/fcp-backup/live-repo" },
        "keep": { "daily": 7, "weekly": 0, "monthly": 0 },
        "enabled": true,
    });
    let (code, dest) = admin
        .call(
            "POST",
            "/api/v1/system/backups/destinations",
            None,
            Some(&body.to_string()),
        )
        .await;
    assert_eq!(code, 201, "{dest}");
    let dest = dest["id"]
        .as_str()
        .expect("the destination's id")
        .to_string();
    let (code, run) = admin
        .call(
            "POST",
            &format!("/api/v1/system/backups/destinations/{dest}/run"),
            None,
            None,
        )
        .await;
    assert!(code == 200 || code == 202, "{run}");
    let run = run["id"].as_str().expect("the run's id").to_string();
    let deadline = std::time::Instant::now() + Duration::from_secs(600);
    loop {
        let (code, now) = admin
            .call(
                "GET",
                &format!("/api/v1/system/backups/runs/{run}"),
                None,
                None,
            )
            .await;
        assert_eq!(code, 200, "{now}");
        match now["state"].as_str() {
            Some("succeeded") => break,
            Some("failed") => panic!("the backup failed: {now}"),
            _ if std::time::Instant::now() > deadline => panic!("the backup never finished: {now}"),
            _ => tokio::time::sleep(Duration::from_secs(5)).await,
        }
    }

    // After the point: a user who must not survive the restore.
    admin.user(&tenant, "carol", "1003").await;
    assert!(has_user(&admin, &tenant, "carol").await);

    // The point, by its run, and the restore, confirmed by its time.
    let (code, points) = admin
        .call(
            "GET",
            &format!("/api/v1/system/backups/destinations/{dest}/snapshots"),
            None,
            None,
        )
        .await;
    assert_eq!(code, 200, "{points}");
    let point = points["data"]
        .as_array()
        .and_then(|l| l.iter().find(|p| p["run"] == run.as_str()))
        .unwrap_or_else(|| panic!("the run's point: {points}"))
        .clone();
    let confirm = serde_json::json!({ "confirm": point["time"] });
    let (code, started) = admin
        .call(
            "POST",
            &format!("/api/v1/system/backups/destinations/{dest}/snapshots/{run}/restore-system"),
            None,
            Some(&confirm.to_string()),
        )
        .await;
    assert!(code == 200 || code == 202, "{started}");

    // The admin is stopped part way: asked again until the restore ends.
    let deadline = std::time::Instant::now() + Duration::from_secs(900);
    let restore = loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let url = loopback(8080, "/api/v1/system/backups/restores/current");
        let bearer = format!("Bearer {}", admin.token);
        if let Ok((200, text)) =
            http_request("GET", &url, &[("Authorization", &bearer)], None).await
        {
            let now: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
            if matches!(now["state"].as_str(), Some("succeeded" | "failed")) {
                break now;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the restore never ended"
        );
    };
    assert_eq!(restore["state"], "succeeded", "{restore}");
    assert!(
        restore["previous_database"]
            .as_str()
            .is_some_and(|d| d.contains("_before_")),
        "the old database kept: {restore}"
    );

    // Every service healthy again.
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    for name in SERVICES {
        let url = &stack.service(name).health_url;
        loop {
            if let Ok((200, _)) = http_request("GET", url, &[], None).await {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{name} not healthy after the restore"
            );
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    }

    // The point's state: no Carol, Alice and Bob kept, the prompt opened.
    assert!(
        !has_user(&admin, &tenant, "carol").await,
        "Carol came after the point"
    );
    assert!(has_user(&admin, &tenant, "alice").await);
    let path = admin
        .prompt_audio(&tenant, false)
        .await
        .expect("the live prompt's audio, restored");
    for reader in PROMPT_READERS {
        assert!(
            opened_by(reader, &path),
            "{reader} cannot open {path} after the restore"
        );
    }

    // And a call is carried.
    let cm_sip: SocketAddr = "127.0.0.1:5060".parse().unwrap();
    let alice = Phone::new("alice", PASSWORD, REALM, cm_sip)
        .await
        .expect("phone binds");
    let bob = Phone::new("bob", PASSWORD, REALM, cm_sip)
        .await
        .expect("phone binds");
    assert_eq!(alice.register().await.expect("REGISTER"), 200);
    assert_eq!(bob.register().await.expect("REGISTER"), 200);
    let call = alice.call("1002").await.expect("INVITE sent");
    let Some(incoming) = bob.incoming(A_WHILE).await else {
        panic!("Bob's phone did not ring after the restore");
    };
    let bob_call = incoming.answer().await.expect("Bob answers");
    call.answered(A_WHILE)
        .await
        .expect("Alice hears the answer");
    call.media().play_tone(440.0, 4000);
    assert!(
        bob_call.media().heard(440, A_WHILE).await,
        "a tone after the restore"
    );
    assert_eq!(call.hangup().await.expect("BYE"), 200);
    println!(
        "live stack (system): restored to {} from run {run}, the old database kept as {}",
        point["time"], restore["previous_database"]
    );
}

/// Whether the tenant has a user by that name.
async fn has_user(admin: &Admin, tenant: &str, username: &str) -> bool {
    let (code, listed) = admin
        .call(
            "GET",
            &format!("/api/v1/users?q={username}&limit=50"),
            Some(tenant),
            None,
        )
        .await;
    assert_eq!(code, 200, "{listed}");
    listed["data"]
        .as_array()
        .is_some_and(|l| l.iter().any(|u| u["username"] == username))
}

/// What `populate` made, for `populated` to find (`FCP_LIVE_STATE`).
fn state_file() -> std::path::PathBuf {
    std::env::var("FCP_LIVE_STATE")
        .map(Into::into)
        .unwrap_or_else(|_| std::env::temp_dir().join("fcp-live-populated.json"))
}

const SNMP_COMMUNITY: &str = "upgrade-noc-community";
const TELNYX_KEY: &str = "KEYupgrade-live-telnyx";

/// Saves one platform setting through the admin.
async fn platform_setting(admin: &Admin, key: &str, value: serde_json::Value) {
    let body = serde_json::json!({
        "changes": [{ "layer": "platform", "key": key, "value": value }]
    });
    let (code, said) = admin
        .call(
            "PUT",
            "/api/v1/system/settings",
            None,
            Some(&body.to_string()),
        )
        .await;
    assert_eq!(code, 200, "saving {key}: {said}");
    // Live, but applied on each node's next beacon tick: until every
    // admin says it runs on the store's version now.
    let (code, store) = admin
        .call("GET", "/api/v1/system/settings", None, None)
        .await;
    assert_eq!(code, 200, "{store}");
    let version = store["version"].as_i64().expect("the store's version");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let (code, listed) = admin
            .call("GET", "/api/v1/system/services", None, None)
            .await;
        assert_eq!(code, 200, "{listed}");
        let services = listed["data"]
            .as_array()
            .or_else(|| listed.as_array())
            .cloned()
            .unwrap_or_default();
        // The cloud's own admins: a site's (`site_id` set, reported up its
        // link) keeps the site's settings, not these.
        let admins: Vec<&serde_json::Value> = services
            .iter()
            .filter(|s| s["kind"] == "admin" && s["site_id"].is_null())
            .collect();
        if !admins.is_empty()
            && admins
                .iter()
                .all(|s| s["settings"]["version"].as_i64() >= Some(version))
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the admin never applied {key} (version {version}): {listed}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Runs a backup to `dest` through the admin and waits for it to succeed;
/// the run's id.
async fn backup_now(admin: &Admin, dest: &str) -> String {
    let (code, run) = admin
        .call(
            "POST",
            &format!("/api/v1/system/backups/destinations/{dest}/run"),
            None,
            None,
        )
        .await;
    assert!(code == 200 || code == 202, "{run}");
    let run = run["id"].as_str().expect("the run's id").to_string();
    let deadline = std::time::Instant::now() + Duration::from_secs(600);
    loop {
        let (code, now) = admin
            .call(
                "GET",
                &format!("/api/v1/system/backups/runs/{run}"),
                None,
                None,
            )
            .await;
        assert_eq!(code, 200, "{now}");
        match now["state"].as_str() {
            Some("succeeded") => return run,
            Some("failed") => panic!("the backup failed: {now}"),
            _ if std::time::Instant::now() > deadline => panic!("the backup never finished: {now}"),
            _ => tokio::time::sleep(Duration::from_secs(5)).await,
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_was_configured_survives_the_upgrade() {
    let populate = match std::env::var("FCP_LIVE_STACK").as_deref() {
        Ok("populate") => true,
        Ok("populated") => false,
        _ => {
            eprintln!("FCP_LIVE_STACK is not `populate` or `populated`; skipping");
            return;
        }
    };
    let stack = ComposeStack::load();
    let admin = Admin {
        token: stack.dotenv("FCP_ADMIN_AUTH_TOKEN"),
    };
    // The admin and the events server are on the compose network: a
    // stand-in is on every interface of this host, and they reach it by
    // its address.
    let host_ip = stack.dotenv("HOST_IP");
    let host: std::net::IpAddr = host_ip.parse().expect("HOST_IP is an address");
    if populate {
        let mut made = serde_json::Map::new();
        // An SNMP destination with a sealed community, where the release
        // has them (v0.25.828 on).
        let (code, listed) = admin
            .call("GET", "/api/v1/system/snmp/destinations", None, None)
            .await;
        if code == 200 {
            let body = serde_json::json!({
                "name": "Upgrade NOC",
                "host": "127.0.0.1",
                "port": 9,
                "version": "v2c",
                "community": SNMP_COMMUNITY,
                "notify": "trap",
            });
            let (code, dest) = admin
                .call(
                    "POST",
                    "/api/v1/system/snmp/destinations",
                    None,
                    Some(&body.to_string()),
                )
                .await;
            assert_eq!(code, 201, "{dest}");
            made.insert("snmp".into(), dest["id"].clone());
        } else {
            eprintln!("::notice::this release has no SNMP destinations ({code} {listed})");
        }
        // A backup destination, its repository password sealed, and a
        // backup to it.
        let body = serde_json::json!({
            "name": "Upgrade",
            "target": { "type": "directory", "path": "/var/lib/fcp-backup/upgrade-repo" },
            "keep": { "daily": 7, "weekly": 0, "monthly": 0 },
            "enabled": true,
        });
        let (code, dest) = admin
            .call(
                "POST",
                "/api/v1/system/backups/destinations",
                None,
                Some(&body.to_string()),
            )
            .await;
        assert_eq!(code, 201, "{dest}");
        let dest = dest["id"]
            .as_str()
            .expect("the destination's id")
            .to_string();
        let run = backup_now(&admin, &dest).await;
        made.insert(
            "backup".into(),
            serde_json::json!({ "destination": dest, "run": run }),
        );
        // A provider account, its key sealed, checked against a stand-in
        // Telnyx.
        let telnyx = fcp_testkit::pstn::StandInTelnyx::start_on(Some(&host_ip), TELNYX_KEY)
            .await
            .unwrap();
        platform_setting(
            &admin,
            "pstn.providers.telnyx_api_url",
            serde_json::json!(telnyx.url()),
        )
        .await;
        let body = serde_json::json!({
            "provider": "telnyx",
            "name": "Upgrade Telnyx",
            "credentials": { "api_key": TELNYX_KEY },
        });
        let (code, account) = admin
            .call(
                "POST",
                "/api/v1/system/pstn/accounts",
                None,
                Some(&body.to_string()),
            )
            .await;
        assert_eq!(code, 201, "{account}");
        made.insert("pstn".into(), account["id"].clone());
        std::fs::write(state_file(), serde_json::Value::Object(made).to_string()).unwrap();
        return;
    }

    let made: serde_json::Value =
        serde_json::from_slice(&std::fs::read(state_file()).expect("what `populate` made"))
            .unwrap();
    // The SNMP destination's community opens: a test trap carries it.
    if let Some(id) = made["snmp"].as_str() {
        let manager =
            fcp_testkit::snmp::StandInManager::start_on(Some(host), &[SNMP_COMMUNITY], Vec::new())
                .await;
        let (code, dest) = admin
            .call(
                "GET",
                &format!("/api/v1/system/snmp/destinations/{id}"),
                None,
                None,
            )
            .await;
        assert_eq!(code, 200, "the destination is still there: {dest}");
        let body = serde_json::json!({
            "name": dest["name"],
            "host": host_ip,
            "port": manager.addr().port(),
            "version": "v2c",
            "notify": "trap",
        });
        let (code, said) = admin
            .call(
                "PUT",
                &format!("/api/v1/system/snmp/destinations/{id}"),
                None,
                Some(&body.to_string()),
            )
            .await;
        assert_eq!(code, 200, "moved, its community kept: {said}");
        let (code, test) = admin
            .call(
                "POST",
                &format!("/api/v1/system/snmp/destinations/{id}/test"),
                None,
                None,
            )
            .await;
        assert_eq!(code, 200, "{test}");
        assert!(
            manager
                .expect(Duration::from_secs(10), |_| true)
                .await
                .is_some(),
            "the test trap (the only thing sent here), under the community sealed before the upgrade: {test}"
        );
    }
    // The backup's point is listed, and another backup runs: the
    // repository's password opens.
    let dest = made["backup"]["destination"].as_str().unwrap();
    let run = made["backup"]["run"].as_str().unwrap();
    let (code, points) = admin
        .call(
            "GET",
            &format!("/api/v1/system/backups/destinations/{dest}/snapshots"),
            None,
            None,
        )
        .await;
    assert_eq!(code, 200, "{points}");
    assert!(
        points["data"]
            .as_array()
            .or_else(|| points.as_array())
            .is_some_and(|l| l.iter().any(|p| p["run"] == run)),
        "the point from before the upgrade: {points}"
    );
    backup_now(&admin, dest).await;
    // The provider account's key opens: it checks against the provider.
    let id = made["pstn"].as_str().unwrap();
    let telnyx = fcp_testkit::pstn::StandInTelnyx::start_on(Some(&host_ip), TELNYX_KEY)
        .await
        .unwrap();
    platform_setting(
        &admin,
        "pstn.providers.telnyx_api_url",
        serde_json::json!(telnyx.url()),
    )
    .await;
    let (code, checked) = admin
        .call(
            "POST",
            &format!("/api/v1/system/pstn/accounts/{id}/check"),
            None,
            None,
        )
        .await;
    assert_eq!(code, 200, "{checked}");
    assert_eq!(
        checked["account"]["status"], "ok",
        "the key sealed before: {checked}"
    );
}
