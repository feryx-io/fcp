//! D8a: the D8 server checked from outside after every upgrade
//! (`docs/DEEP_TESTING_2.md` D8a, Q9).
//!
//! The D8 server is a deployed stack on the internet (`deploy/gcp-d8`).
//! This suite reaches it by its public name, as a customer's phones and an
//! operator's browser do, and checks what the hand smoke test after each
//! upgrade used to check:
//! - two phones register over TLS from out here, through this machine's
//!   NAT and the provider's;
//! - they call each other, with audio both ways;
//! - a flow plays its prompt;
//! - voicemail takes a message;
//! - a room carries audio between them;
//! - the admin's API answers a round of reads, with the call's record;
//! - an SNMP test trap reaches a listener on the VM.
//!
//! Its users, numbers, flow and room live in a tenant of its own,
//! `d8-smoke`, made by the first run and kept for the next. A run leaves
//! nothing else behind: the phones unregister, the voicemail is deleted
//! and so is the SNMP destination.
//!
//! Skipped unless `FCP_D8_DOMAIN` (the server's name) and `FCP_D8_TOKEN`
//! (the admin's static token) are set. `deploy/gcp-d8/smoke.sh` sets them
//! and `FCP_D8_VM` (`<vm>:<zone>`, for the SNMP listener over IAP SSH).

use fcp_testkit::Phone;
use serde_json::{json, Value};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

const TENANT: &str = "d8-smoke";
const USER_A: (&str, &str) = ("smoke-a", "2901");
const USER_B: (&str, &str) = ("smoke-b", "2902");
/// Never registered: its calls go to its mailbox.
const USER_VM: (&str, &str) = ("smoke-vm", "2903");
const ROOM: &str = "2990";
const FLOW: &str = "d8-smoke-flow";
const FLOW_NUMBER: &str = "+15550102990";
const PROMPT: &str = "d8-smoke-tone";
/// The prompt's tone, apart from the phones' own.
const PROMPT_HZ: u32 = 1200;
/// Where the SNMP listener on the VM waits.
const TRAP_PORT: u16 = 11162;
/// The internet is slower than loopback.
const SOON: Duration = Duration::from_secs(15);

struct D8 {
    domain: String,
    base: String,
    token: String,
    http: reqwest::Client,
}

impl D8 {
    /// The server named by the environment, or `None` to skip.
    fn from_env() -> Option<Self> {
        let domain = std::env::var("FCP_D8_DOMAIN").ok()?;
        let token = std::env::var("FCP_D8_TOKEN").ok()?;
        let base =
            std::env::var("FCP_D8_ADMIN_URL").unwrap_or_else(|_| format!("https://{domain}:8444"));
        Some(Self {
            domain,
            base,
            token,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .expect("an HTTP client"),
        })
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        tenant: Option<&str>,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut req = self
            .http
            .request(method.clone(), format!("{}/api/v1{path}", self.base))
            .bearer_auth(&self.token);
        if let Some(tenant) = tenant {
            req = req.header("x-fcp-tenant-id", tenant);
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        let res = req
            .send()
            .await
            .unwrap_or_else(|e| panic!("{method} {path}: {e}"));
        let status = res.status().as_u16();
        let text = res.text().await.unwrap_or_default();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn get(&self, path: &str, tenant: Option<&str>) -> (u16, Value) {
        self.call(reqwest::Method::GET, path, tenant, None).await
    }

    async fn post(&self, path: &str, tenant: Option<&str>, body: Value) -> (u16, Value) {
        self.call(reqwest::Method::POST, path, tenant, Some(body))
            .await
    }

    /// The rows of a list, paged or not.
    fn rows(v: &Value) -> Vec<Value> {
        v.as_array()
            .or_else(|| v["data"].as_array())
            .cloned()
            .unwrap_or_default()
    }

    /// The suite's tenant, made the first time, its SIP domain claimed.
    async fn tenant(&self) -> String {
        let (code, listed) = self.get("/tenants?limit=1000", None).await;
        assert_eq!(code, 200, "{listed}");
        let id = match Self::rows(&listed)
            .iter()
            .find(|t| t["name"] == TENANT)
            .and_then(|t| t["id"].as_str())
        {
            Some(id) => id.to_string(),
            None => {
                let (code, made) = self.post("/tenants", None, json!({ "name": TENANT })).await;
                assert_eq!(code, 201, "make {TENANT}: {made}");
                made["id"].as_str().expect("a tenant id").to_string()
            }
        };
        let (code, updated) = self
            .call(
                reqwest::Method::PUT,
                &format!("/tenants/{id}"),
                None,
                Some(json!({ "sip_domains": [self.sip_domain()] })),
            )
            .await;
        assert_eq!(code, 200, "claim {}: {updated}", self.sip_domain());
        id
    }

    /// The domain the suite's phones are in: the tenant's own.
    fn sip_domain(&self) -> String {
        format!("smoke.{}", self.domain)
    }

    /// A user with an extension, made the first time; a new password each
    /// run, so none is kept anywhere. Returns its id and password.
    async fn user(&self, tenant: &str, (name, extension): (&str, &str)) -> (String, String) {
        let password = format!("Sm0ke-{}", uuid::Uuid::new_v4().simple());
        let (code, found) = self.get(&format!("/users/{name}"), Some(tenant)).await;
        let id = if code == 200 {
            let (code, set) = self
                .call(
                    reqwest::Method::PUT,
                    &format!("/users/{name}/password"),
                    Some(tenant),
                    Some(json!({ "password": password })),
                )
                .await;
            assert!(code < 300, "{name}'s password: {code} {set}");
            found["id"].as_str().expect("a user id").to_string()
        } else {
            let (code, made) = self
                .post(
                    "/users",
                    Some(tenant),
                    json!({
                        "username": name, "password": password, "display_name": name,
                        "tenant_id": tenant,
                    }),
                )
                .await;
            assert_eq!(code, 201, "make {name}: {made}");
            let id = made["id"].as_str().expect("a user id").to_string();
            let (code, ext) = self
                .post(
                    "/extensions",
                    Some(tenant),
                    json!({
                        "number": extension, "target": { "type": "user", "id": id },
                        "tenant_id": tenant,
                    }),
                )
                .await;
            assert_eq!(code, 201, "{name}'s extension: {ext}");
            id
        };
        (id, password)
    }

    /// The mailbox of `user_id`, made the first time.
    async fn mailbox(&self, tenant: &str, user_id: &str) -> String {
        let (code, listed) = self
            .get("/voicemail/mailboxes?limit=1000", Some(tenant))
            .await;
        assert_eq!(code, 200, "{listed}");
        if let Some(id) = Self::rows(&listed)
            .iter()
            .find(|m| m["user_id"] == user_id)
            .and_then(|m| m["id"].as_str())
        {
            return id.to_string();
        }
        let (code, made) = self
            .post(
                "/voicemail/mailboxes",
                Some(tenant),
                json!({ "tenant_id": tenant, "user_id": user_id, "pin": "4829" }),
            )
            .await;
        assert_eq!(code, 201, "the mailbox: {made}");
        made["id"].as_str().expect("a mailbox id").to_string()
    }

    /// The prompt the flow plays, a tone, uploaded the first time.
    async fn prompt(&self, tenant: &str) -> String {
        let (code, listed) = self.get("/prompts?limit=1000", Some(tenant)).await;
        assert_eq!(code, 200, "{listed}");
        let found = Self::rows(&listed)
            .into_iter()
            .find(|p| p["name"] == PROMPT && p["tenant_id"] == tenant);
        let prompt = match found {
            Some(p) => p,
            None => {
                let (code, made) = self
                    .post(
                        "/prompts",
                        Some(tenant),
                        json!({ "name": PROMPT, "language": "en-US", "source_type": "file" }),
                    )
                    .await;
                assert!(code == 200 || code == 201, "the prompt: {made}");
                made
            }
        };
        let id = prompt["id"].as_str().expect("a prompt id").to_string();
        if prompt["has_audio"] != true {
            self.upload_tone(tenant, &id).await;
        }
        id
    }

    /// Three seconds of the prompt's tone, 8 kHz 16-bit mono.
    async fn upload_tone(&self, tenant: &str, id: &str) {
        let samples: Vec<i16> = (0..24_000)
            .map(|n| {
                let t = n as f32 / 8000.0;
                (12_000.0 * (2.0 * std::f32::consts::PI * PROMPT_HZ as f32 * t).sin()) as i16
            })
            .collect();
        let mut wav = Vec::new();
        let bytes = (samples.len() * 2) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + bytes).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&bytes.to_le_bytes());
        for s in samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }
        let part = reqwest::multipart::Part::bytes(wav)
            .file_name("tone.wav")
            .mime_str("audio/wav")
            .unwrap();
        let res = self
            .http
            .post(format!("{}/api/v1/prompts/{id}/audio", self.base))
            .bearer_auth(&self.token)
            .header("x-fcp-tenant-id", tenant)
            .multipart(reqwest::multipart::Form::new().part("audio", part))
            .send()
            .await
            .expect("upload the prompt");
        let code = res.status();
        assert!(
            code.is_success(),
            "upload: {code} {}",
            res.text().await.unwrap_or_default()
        );
    }

    /// A flow that answers, plays the prompt and hangs up, and the number
    /// that runs it: made the first time.
    async fn flow(&self, tenant: &str, prompt: &str) {
        let (code, _) = self.get(&format!("/flows/{FLOW}"), Some(tenant)).await;
        if code != 200 {
            let (code, made) = self
                .post(
                    "/flows",
                    Some(tenant),
                    json!({
                        "id": FLOW, "name": "D8 smoke", "initial_node": "answer",
                        "enabled": true, "variables": {},
                        "nodes": {
                            "answer": { "id": "answer", "name": "Answer", "type": "answer", "next": "play" },
                            "play": { "id": "play", "name": "Play", "type": "play",
                                      "url": format!("/api/v1/prompts/{prompt}/audio"),
                                      "loop_count": 3, "next": "hangup" },
                            "hangup": { "id": "hangup", "name": "Hangup", "type": "hangup", "reason": "normal" }
                        }
                    }),
                )
                .await;
            assert_eq!(code, 201, "the flow: {made}");
        }
        let (code, listed) = self.get("/phone-numbers?limit=1000", Some(tenant)).await;
        assert_eq!(code, 200, "{listed}");
        let number = match Self::rows(&listed)
            .iter()
            .find(|n| n["e164"] == FLOW_NUMBER)
            .and_then(|n| n["id"].as_str())
        {
            Some(id) => id.to_string(),
            None => {
                let (code, made) = self
                    .post(
                        "/phone-numbers",
                        Some(tenant),
                        json!({ "e164": FLOW_NUMBER, "tenant_id": tenant }),
                    )
                    .await;
                assert_eq!(code, 201, "the flow's number: {made}");
                made["id"].as_str().expect("a number id").to_string()
            }
        };
        let (code, bindings) = self.get("/line-bindings?limit=1000", Some(tenant)).await;
        assert_eq!(code, 200, "{bindings}");
        if !Self::rows(&bindings)
            .iter()
            .any(|b| b["phone_number_id"] == number.as_str())
        {
            let (code, made) = self
                .post(
                    "/line-bindings",
                    Some(tenant),
                    json!({ "phone_number_id": number, "binding_type": "ivr", "flow_id": FLOW }),
                )
                .await;
            assert_eq!(code, 201, "the flow's binding: {made}");
        }
    }

    /// The room, made the first time.
    async fn room(&self, tenant: &str, owner: &str) {
        let (code, listed) = self
            .get("/conferences/meetings?limit=1000", Some(tenant))
            .await;
        assert_eq!(code, 200, "{listed}");
        if Self::rows(&listed).iter().any(|m| m["room_number"] == ROOM) {
            return;
        }
        let (code, made) = self
            .post(
                "/conferences/meetings",
                Some(tenant),
                json!({ "room_number": ROOM, "name": "D8 smoke", "owner_id": owner }),
            )
            .await;
        assert_eq!(code, 201, "the room: {made}");
    }
}

/// The address this machine reaches `to` from: what a phone here names.
fn local_address_towards(to: SocketAddr) -> IpAddr {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").expect("a socket");
    socket.connect(to).expect("a route to the server");
    socket.local_addr().expect("its address").ip()
}

/// The CAs a phone trusts: the server's certificate is a public one.
fn public_roots() -> PathBuf {
    std::env::var("FCP_D8_CA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/etc/ssl/certs/ISRG_Root_X1.pem"))
}

/// What a leg sent and got, and where it sent: for a message.
async fn leg_report(leg: &fcp_testkit::media::MediaLeg) -> String {
    let to = leg
        .remote()
        .await
        .map(|r| r.addr.to_string())
        .unwrap_or("nowhere".into());
    format!(
        "{} packets in, {} out to {to}",
        leg.packets_received(),
        leg.packets_sent()
    )
}

/// Failures, collected so one run reports every one.
#[derive(Default)]
struct Wrong(Vec<String>);

impl Wrong {
    fn check(&mut self, ok: bool, what: impl Into<String>) {
        if !ok {
            let what = what.into();
            eprintln!("WRONG: {what}");
            self.0.push(what);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_d8_server_works_from_outside() {
    let Some(d8) = D8::from_env() else {
        eprintln!("FCP_D8_DOMAIN and FCP_D8_TOKEN not set; skipping");
        return;
    };
    let mut wrong = Wrong::default();

    // ---- what the suite needs, made once ----
    let (code, health) = d8.get("/health", None).await;
    assert_eq!(code, 200, "{health}");
    eprintln!("D8 runs {}", health["version"]);
    let tenant = d8.tenant().await;
    let (a_id, a_pw) = d8.user(&tenant, USER_A).await;
    let (_, b_pw) = d8.user(&tenant, USER_B).await;
    let (vm_id, _) = d8.user(&tenant, USER_VM).await;
    let mailbox = d8.mailbox(&tenant, &vm_id).await;
    let prompt = d8.prompt(&tenant).await;
    d8.flow(&tenant, &prompt).await;
    d8.room(&tenant, &a_id).await;

    // ---- two phones out here, over TLS ----
    let sips: SocketAddr = tokio::net::lookup_host((d8.domain.as_str(), 5061))
        .await
        .expect("the server's name resolves")
        .next()
        .expect("an address");
    let here = local_address_towards(sips);
    let roots = public_roots();
    let domain = d8.sip_domain();
    let phone = |name: &'static str, pw: String| {
        let (domain, roots, server_name) = (domain.clone(), roots.clone(), d8.domain.clone());
        async move {
            Phone::outside(name, &pw, &domain, sips, &server_name, &roots, here)
                .await
                .expect("a phone")
        }
    };
    let a = phone(USER_A.0, a_pw).await;
    let b = phone(USER_B.0, b_pw).await;
    assert_eq!(
        a.register().await.expect("REGISTER"),
        200,
        "smoke-a registers over TLS"
    );
    assert_eq!(
        b.register().await.expect("REGISTER"),
        200,
        "smoke-b registers over TLS"
    );

    // ---- a call, audio both ways through both NATs ----
    let (_, before) = d8.get("/cdrs?limit=200", Some(&tenant)).await;
    let records_before = D8::rows(&before).len();
    match a.call(USER_B.1).await {
        Ok(call) => match b.incoming(SOON).await {
            Some(incoming) => {
                let b_call = incoming.answer().await.expect("smoke-b answers");
                wrong.check(
                    call.answered(SOON).await.is_ok(),
                    "smoke-a never heard the answer",
                );
                call.media().play_tone(440.0, 5000);
                b_call.media().play_tone(880.0, 5000);
                wrong.check(
                    b_call.media().heard(440, SOON).await,
                    format!(
                        "smoke-b does not hear smoke-a ({})",
                        leg_report(b_call.media()).await
                    ),
                );
                wrong.check(
                    call.media().heard(880, SOON).await,
                    format!(
                        "smoke-a does not hear smoke-b ({})",
                        leg_report(call.media()).await
                    ),
                );
                wrong.check(call.hangup().await.ok() == Some(200), "the BYE was refused");
                wrong.check(b_call.ended(SOON).await, "smoke-b's leg did not end");
            }
            None => wrong.check(false, "smoke-b's phone did not ring"),
        },
        Err(e) => wrong.check(false, format!("smoke-a could not call smoke-b: {e}")),
    }

    // ---- a flow plays its prompt ----
    match a.call(FLOW_NUMBER).await {
        Ok(call) => {
            wrong.check(call.answered(SOON).await.is_ok(), "the flow never answered");
            // A phone sends from the answer, which is how the node finds
            // one behind NAT: a low hum, apart from the prompt's tone.
            call.media().play_tone(300.0, 20_000);
            wrong.check(
                call.media().heard(PROMPT_HZ, SOON).await,
                format!(
                    "the flow's prompt was not heard ({})",
                    leg_report(call.media()).await
                ),
            );
            let _ = call.hangup().await;
        }
        Err(e) => wrong.check(false, format!("the flow's number: {e}")),
    }

    // ---- voicemail takes a message ----
    let messages = format!("/voicemail/mailboxes/{mailbox}/messages");
    let (_, old) = d8.get(&messages, Some(&tenant)).await;
    let old: Vec<String> = D8::rows(&old)
        .iter()
        .filter_map(|m| m["id"].as_str().map(String::from))
        .collect();
    match a.call(USER_VM.1).await {
        Ok(call) => {
            wrong.check(
                call.answered(2 * SOON).await.is_ok(),
                "voicemail never answered",
            );
            // Past the greeting and the beep, a message.
            call.media().play_tone(660.0, 25_000);
            tokio::time::sleep(Duration::from_secs(25)).await;
            let _ = call.hangup().await;
            let mut left = None;
            for _ in 0..30 {
                let (code, now) = d8.get(&messages, Some(&tenant)).await;
                if code == 200 {
                    left = D8::rows(&now).into_iter().find(|m| {
                        m["id"]
                            .as_str()
                            .is_some_and(|id| !old.iter().any(|o| o == id))
                    });
                    if left.is_some() {
                        break;
                    }
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            match left {
                Some(m) => {
                    let id = m["id"].as_str().unwrap();
                    let (code, gone) = d8
                        .call(
                            reqwest::Method::DELETE,
                            &format!("/voicemail/messages/{id}"),
                            Some(&tenant),
                            None,
                        )
                        .await;
                    wrong.check(
                        code < 300,
                        format!("the message was not deleted: {code} {gone}"),
                    );
                }
                None => wrong.check(false, "voicemail kept no message"),
            }
        }
        Err(e) => wrong.check(false, format!("smoke-a could not call voicemail: {e}")),
    }

    // ---- a room carries audio between them ----
    match (a.call(ROOM).await, b.call(ROOM).await) {
        (Ok(in_a), Ok(in_b)) => {
            let joined = in_a.answered(SOON).await.is_ok() & in_b.answered(SOON).await.is_ok();
            wrong.check(joined, "the room did not answer both");
            if joined {
                // Both talk at once, past any announcement the room makes.
                in_a.media().play_tone(440.0, 25_000);
                in_b.media().play_tone(880.0, 25_000);
                wrong.check(
                    in_b.media().heard(440, 2 * SOON).await,
                    format!(
                        "in the room, smoke-b does not hear smoke-a ({})",
                        leg_report(in_b.media()).await
                    ),
                );
                wrong.check(
                    in_a.media().heard(880, 2 * SOON).await,
                    format!(
                        "in the room, smoke-a does not hear smoke-b ({})",
                        leg_report(in_a.media()).await
                    ),
                );
            }
            let _ = in_a.hangup().await;
            let _ = in_b.hangup().await;
        }
        (a_call, b_call) => wrong.check(
            false,
            format!(
                "the room: {:?} {:?}",
                a_call.err().map(|e| e.to_string()),
                b_call.err().map(|e| e.to_string())
            ),
        ),
    }

    // ---- the admin's API: a round of reads ----
    for path in [
        "/users",
        "/extensions",
        "/devices",
        "/phone-numbers",
        "/line-bindings",
        "/flows",
        "/prompts",
        "/conferences/meetings",
        "/voicemail/mailboxes",
        "/schedules",
        "/routing/rules",
        "/audit-log",
    ] {
        let (code, body) = d8.get(&format!("{path}?limit=5"), Some(&tenant)).await;
        wrong.check(code == 200, format!("GET {path}: {code} {body}"));
    }
    for path in ["/system/services", "/cluster/nodes", "/system/snmp/catalog"] {
        let (code, body) = d8.get(path, None).await;
        wrong.check(code == 200, format!("GET {path}: {code} {body}"));
    }
    let (code, regs) = d8.get("/registrations?limit=200", Some(&tenant)).await;
    let regs = regs.to_string();
    wrong.check(
        code == 200 && regs.contains(USER_A.0) && regs.contains(USER_B.0),
        format!("the registrations do not list both phones: {code} {regs}"),
    );
    let mut records = 0;
    for _ in 0..20 {
        let (_, now) = d8.get("/cdrs?limit=200", Some(&tenant)).await;
        records = D8::rows(&now).len();
        if records > records_before {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    wrong.check(
        records > records_before,
        format!("no record of the calls: {records_before} before, {records} after"),
    );

    // ---- an SNMP test trap reaches a listener on the VM ----
    match std::env::var("FCP_D8_VM") {
        Ok(vm) => {
            let check = snmp_trap(&d8, &vm, sips.ip()).await;
            wrong.check(
                check.is_ok(),
                format!("SNMP: {}", check.err().unwrap_or_default()),
            );
        }
        Err(_) => eprintln!("FCP_D8_VM not set: the SNMP leg is skipped"),
    }

    // ---- nothing left behind ----
    let _ = a.register_for(0).await;
    let _ = b.register_for(0).await;

    assert!(
        wrong.0.is_empty(),
        "{} things wrong on {}:\n\n{}",
        wrong.0.len(),
        d8.domain,
        wrong.0.join("\n\n")
    );
}

/// A v2c destination at a listener started on the VM over IAP SSH, a test
/// trap from the admin, the listener's packet carrying the destination's
/// community; the destination deleted after.
async fn snmp_trap(d8: &D8, vm: &str, address: IpAddr) -> Result<(), String> {
    let (name, zone) = vm.split_once(':').ok_or("FCP_D8_VM is <vm>:<zone>")?;
    let community = format!("smoke{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    // The VM holds its public address on the loopback: the admin's
    // container reaches a listener bound there.
    let listen = format!(
        "timeout 60 python3 -c \"import socket;s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM);\
         s.bind(('{address}',{TRAP_PORT}));d,a=s.recvfrom(65535);print(d.hex())\""
    );
    let listener = tokio::process::Command::new("gcloud")
        .args([
            "compute",
            "ssh",
            name,
            "--zone",
            zone,
            "--tunnel-through-iap",
            "--command",
        ])
        .arg(&listen)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("gcloud: {e}"))?;
    let (code, made) = d8
        .post(
            "/system/snmp/destinations",
            None,
            json!({
                "name": format!("d8-smoke-{community}"), "host": address.to_string(),
                "port": TRAP_PORT, "version": "v2c", "community": community,
            }),
        )
        .await;
    if code != 201 {
        return Err(format!("the destination: {code} {made}"));
    }
    let id = made["id"].as_str().unwrap_or_default().to_string();
    // SSH takes a while to connect: trap until the listener has one.
    let send = async {
        loop {
            tokio::time::sleep(Duration::from_secs(4)).await;
            let _ = d8
                .post(
                    &format!("/system/snmp/destinations/{id}/test"),
                    None,
                    json!({}),
                )
                .await;
        }
    };
    let heard = tokio::time::timeout(Duration::from_secs(70), async {
        tokio::select! {
            out = listener.wait_with_output() => out,
            _ = send => unreachable!(),
        }
    })
    .await;
    let (code, _) = d8
        .call(
            reqwest::Method::DELETE,
            &format!("/system/snmp/destinations/{id}"),
            None,
            None,
        )
        .await;
    if code >= 300 {
        return Err(format!("the destination was not deleted: {code}"));
    }
    let out = match heard {
        Ok(Ok(out)) => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        Ok(Err(e)) => return Err(format!("the listener: {e}")),
        Err(_) => return Err("no trap within 70 s".into()),
    };
    let want: String = community.bytes().map(|b| format!("{b:02x}")).collect();
    if out.contains(&want) {
        Ok(())
    } else {
        Err(format!("the listener heard {out:?}, without the community"))
    }
}
