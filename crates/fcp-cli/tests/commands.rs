//! Every `fcp-cli` command, and every TUI tab, against a live admin
//! (docs/DEEP_TESTING_2.md D1, Q2).
//!
//! The CLI was 3.9% covered: nothing started it. Here an admin and a call
//! manager run on a database of their own, with two phones registered and
//! a call up, so the commands that read calls and registrations have
//! something to read. Each command runs as the built binary would for an
//! operator, with `--output json`, and what it changed is read back
//! through the API, not from the command's own output. Then the TUI is
//! driven without a terminal (`fcp_cli::tui::driver`): every tab opened by
//! its number key and drawn, and a user made through its form.
//!
//! Disagreements are collected and the test fails once, listing them all.

use fcp_cli::tui::driver::{Driver, KeyCode};
use fcp_cli::ResolvedContext;
use fcp_testkit::media::allocate_rtp_range;
use fcp_testkit::smoke::{self, free_port, loopback};
use fcp_testkit::{Phone, Seed, Service, TestDatabase};
use serde_json::Value;
use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const CLI: &str = env!("CARGO_BIN_EXE_fcp-cli");
const TOKEN: &str = "cli-test-static-token-0123456789abcdef";
const NODE_TOKEN: &str = "cli-test-node-token-0123456789abcdef";
const REALM: &str = "cli.local";
const SOON: Duration = Duration::from_secs(5);

/// A call manager on the admin's database.
async fn call_manager(db: &TestDatabase, dir: &Path) -> (Service, u16, SocketAddr) {
    let sip_port = free_port();
    let http = free_port();
    let rtp_start = allocate_rtp_range(40);
    let config = format!(
        r#"
[service]
node_id = "cli-node"

[sip]
udp_bind = "127.0.0.1:{sip_port}"
tcp_bind = "127.0.0.1:{sip_port}"
local_ip = "127.0.0.1"

[registrar]
auth_enabled = true
realm = "{REALM}"

[storage]
database_url = "{db}"

[cdr]
spool_dir = "{dir}/cdr-spool"

[http]
bind_address = "127.0.0.1:{http}"
api_token = "{NODE_TOKEN}"

[b2bua.media_anchoring]
mode = "Always"

[media]
rtp_port_start = {rtp_start}
rtp_port_end = {rtp_end}
prompts_dir = "{dir}/node-prompts"
tts_cache_dir = "{dir}/tts-cache"
recording_dir = "{dir}/recordings"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        dir = smoke::toml_path(dir),
        rtp_end = rtp_start + 40,
    );
    let service = Service::start(
        "call-manager",
        fcp_testkit::bins::path("fcp-call-manager", "fcp-call-manager"),
        &config,
        &loopback(http, "/health"),
    )
    .await;
    (service, http, SocketAddr::from(([127, 0, 0, 1], sip_port)))
}

/// One run of the CLI.
struct Ran {
    ok: bool,
    stdout: String,
    stderr: String,
}

impl Ran {
    fn json(&self) -> Option<Value> {
        serde_json::from_str(&self.stdout).ok()
    }
}

struct Cli<'a> {
    url: &'a str,
    home: &'a Path,
}

impl Cli<'_> {
    fn run(&self, args: &[&str]) -> Ran {
        let out = Command::new(CLI)
            .args(["--output", "json", "--no-color"])
            .args(args)
            .env("FCP_URL", self.url)
            .env("FCP_TOKEN", TOKEN)
            .env_remove("FCP_CONTEXT")
            // The CLI's own configuration (contexts, settings) in a
            // directory of the test's, never the developer's.
            .env("HOME", self.home)
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap_or_else(|e| panic!("fcp-cli did not run: {e}"));
        Ran {
            ok: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    /// Run with FCP_URL and FCP_TOKEN unset, so the context decides.
    fn run_in_context(&self, args: &[&str]) -> Ran {
        let out = Command::new(CLI)
            .args(["--output", "json", "--no-color"])
            .args(args)
            .env_remove("FCP_URL")
            .env_remove("FCP_TOKEN")
            .env_remove("FCP_CONTEXT")
            .env("HOME", self.home)
            .env("XDG_CONFIG_HOME", self.home.join("config"))
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap_or_else(|e| panic!("fcp-cli did not run: {e}"));
        Ran {
            ok: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
}

/// The admin API, read directly to check what a command did.
struct Api {
    base: String,
    http: reqwest::Client,
}

impl Api {
    async fn get(&self, path: &str) -> (u16, Value) {
        let res = self
            .http
            .get(format!("{}/api/v1{path}", self.base))
            .bearer_auth(TOKEN)
            .send()
            .await
            .expect("the admin answers");
        let status = res.status().as_u16();
        (status, res.json().await.unwrap_or(Value::Null))
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let res = self
            .http
            .post(format!("{}/api/v1{path}", self.base))
            .bearer_auth(TOKEN)
            .json(&body)
            .send()
            .await
            .expect("the admin answers");
        let status = res.status().as_u16();
        (status, res.json().await.unwrap_or(Value::Null))
    }
}

/// Signs `username` in and returns its access token.
async fn sign_in(base: &str, username: &str, password: &str) -> String {
    let res: Value = reqwest::Client::new()
        .post(format!("{base}/api/v1/auth/login"))
        .json(&serde_json::json!({"username": username, "password": password}))
        .send()
        .await
        .expect("the admin answers")
        .json()
        .await
        .expect("JSON");
    res["token"]
        .as_str()
        .unwrap_or_else(|| panic!("{username} did not sign in: {res}"))
        .to_string()
}

/// Failures, collected.
#[derive(Default)]
struct Wrong(Vec<String>);

impl Wrong {
    /// A command that should succeed.
    fn ran(&mut self, what: &str, ran: &Ran) -> bool {
        if !ran.ok {
            self.0.push(format!(
                "`{what}` failed\n  stdout: {}\n  stderr: {}",
                ran.stdout.trim(),
                ran.stderr.trim()
            ));
        }
        ran.ok
    }

    fn check(&mut self, ok: bool, what: impl Into<String>) {
        if !ok {
            self.0.push(what.into());
        }
    }
}

/// The first array in a JSON answer: the value itself, or its `data`.
fn rows(v: &Value) -> Vec<Value> {
    v.as_array()
        .or_else(|| v["data"].as_array())
        .cloned()
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_command_and_every_tab_against_a_live_admin() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let dir = smoke::temp_dir();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let seed = Seed::new(db.url(), REALM).await;
    let alice = seed.user("alice", "alice-pw", "1001").await;
    let bob = seed.user("bob", "bob-pw", "1002").await;
    let (node, node_http, node_sip) = call_manager(&db, dir.path()).await;
    let http = free_port();
    let config = format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "cli-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{TOKEN}"

[storage]
database_url = "{db}"

[call_manager]
url = "http://127.0.0.1:{node_http}"
auth_token = "{NODE_TOKEN}"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        dir = smoke::toml_path(dir.path()),
    );
    let admin = Service::start(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &config,
        &loopback(http, "/api/v1/health"),
    )
    .await;
    let url = format!("http://127.0.0.1:{http}");
    let api = Api {
        base: url.clone(),
        http: reqwest::Client::new(),
    };
    let cli = Cli {
        url: &url,
        home: &home,
    };
    let mut wrong = Wrong::default();

    let alice_phone = Phone::new(&alice.username, &alice.password, REALM, node_sip)
        .await
        .expect("Alice's phone");
    let bob_phone = Phone::new(&bob.username, &bob.password, REALM, node_sip)
        .await
        .expect("Bob's phone");
    assert_eq!(alice_phone.register().await.unwrap(), 200);
    assert_eq!(bob_phone.register().await.unwrap(), 200);

    let (_, tenants) = api.get("/tenants").await;
    let tenant = rows(&tenants)
        .first()
        .and_then(|t| t["id"].as_str().map(String::from))
        .expect("a tenant");

    // ---- system ----
    for args in [["system", "health"], ["system", "status"]] {
        let r = cli.run(&args);
        wrong.ran(&args.join(" "), &r);
    }

    // ---- users ----
    let r = cli.run(&[
        "user",
        "add",
        "carol",
        "--password",
        "Carol-pw-1",
        "--display-name",
        "Carol",
        "--role",
        "end_user",
        "--email",
        "carol@example.com",
        "--extension",
        "1003",
        "--job-title",
        "Engineer",
    ]);
    if wrong.ran("user add carol", &r) {
        let (status, carol) = api.get("/users/carol").await;
        wrong.check(
            status == 200
                && carol["email"] == "carol@example.com"
                && carol["extension"] == "1003"
                && carol["job_title"] == "Engineer",
            format!("user add: carol reads {status} {carol}"),
        );
    }
    let r = cli.run(&["user", "list"]);
    if wrong.ran("user list", &r) {
        let names: Vec<String> = r
            .json()
            .map(|v| rows(&v))
            .unwrap_or_default()
            .iter()
            .filter_map(|u| u["username"].as_str().map(String::from))
            .collect();
        wrong.check(
            ["alice", "bob", "carol"]
                .iter()
                .all(|n| names.iter().any(|m| m == n)),
            format!("user list: {names:?}"),
        );
    }
    let r = cli.run(&["user", "show", "carol"]);
    if wrong.ran("user show carol", &r) {
        wrong.check(
            r.json().is_some_and(|v| v["username"] == "carol"),
            format!("user show: {}", r.stdout.trim()),
        );
    }
    let r = cli.run(&[
        "user",
        "modify",
        "carol",
        "--display-name",
        "Carol C",
        "--email",
        "cc@example.com",
    ]);
    if wrong.ran("user modify", &r) {
        let (_, carol) = api.get("/users/carol").await;
        wrong.check(
            carol["display_name"] == "Carol C" && carol["email"] == "cc@example.com",
            format!("user modify: carol reads {carol}"),
        );
    }
    let r = cli.run(&["user", "update", "carol", "--role", "read_only"]);
    if wrong.ran("user update --role", &r) {
        let (_, carol) = api.get("/users/carol").await;
        wrong.check(
            carol["role"] == "read_only",
            format!("user update: carol's role reads {}", carol["role"]),
        );
    }
    let r = cli.run(&["user", "password", "carol", "--new-password", "Carol-pw-2"]);
    if wrong.ran("user password", &r) {
        let (status, _) = api
            .post(
                "/auth/login",
                serde_json::json!({"username": "carol", "password": "Carol-pw-2"}),
            )
            .await;
        wrong.check(
            status == 200,
            format!("user password: signing in with the new password answered {status}"),
        );
    }
    let r = cli.run(&["user", "list-permissions", "carol"]);
    wrong.ran("user list-permissions", &r);
    let r = cli.run(&["user", "create", "dave", "--role", "end_user"]);
    if wrong.ran("user create dave", &r) {
        let (status, _) = api.get("/users/dave").await;
        wrong.check(status == 200, format!("user create: dave reads {status}"));
    }
    let r = cli.run(&["user", "delete", "dave", "--yes"]);
    if wrong.ran("user delete dave", &r) {
        let (_, dave) = api.get("/users/dave").await;
        wrong.check(
            dave.is_null() || dave["account_status"] == "deprovisioned",
            format!("user delete: dave reads {dave}"),
        );
    }

    // ---- registrations ----
    let aor = format!("alice@{REALM}");
    let r = cli.run(&["registration", "list", &aor]);
    if wrong.ran("registration list", &r) {
        wrong.check(
            r.stdout.contains("alice"),
            format!(
                "registration list: no binding for Alice: {}",
                r.stdout.trim()
            ),
        );
    }

    // ---- calls ----
    let call = alice_phone.call("1002").await.expect("Alice calls");
    let ringing = bob_phone.incoming(SOON).await.expect("Bob's phone rings");
    let answered = ringing.answer().await.expect("Bob answers");
    call.answered(SOON).await.expect("answered");
    // The admin lists calls cluster-wide from the events server, which
    // this test does not run, so the list is only run; the call's id is
    // the node's, and `show` and `hangup` go to the node holding it.
    let r = cli.run(&["call", "list"]);
    wrong.ran("call list", &r);
    let calls: Value = reqwest::Client::new()
        .get(loopback(node_http, "/calls"))
        .bearer_auth(NODE_TOKEN)
        .send()
        .await
        .expect("the node lists its calls")
        .json()
        .await
        .expect("JSON");
    let call_id = calls["calls"][0]["call_id"]
        .as_str()
        .or_else(|| calls[0]["call_id"].as_str())
        .map(String::from);
    wrong.check(call_id.is_some(), format!("the node has no call: {calls}"));
    if let Some(id) = &call_id {
        let r = cli.run(&["call", "show", id]);
        wrong.ran("call show", &r);
    }
    for args in [
        ["debug", "summary"],
        ["debug", "dialogs"],
        ["debug", "subscriptions"],
        ["debug", "rate-limits"],
        ["debug", "calls"],
    ] {
        let r = cli.run(&args);
        if wrong.ran(&args.join(" "), &r) {
            wrong.check(
                r.json().is_some(),
                format!("{}: not JSON: {}", args.join(" "), r.stdout.trim()),
            );
        }
    }

    // ---- the TUI, every tab, while the call is up ----
    let context = ResolvedContext {
        name: "test".into(),
        url: url.clone(),
        token: Some(TOKEN.into()),
        events_url: None,
    };
    let mut tui = Driver::new(context).await.expect("the TUI starts");
    let expect: &[(&str, &str)] = &[
        ("Users", "alice"),
        ("Tenants", "e2e"),
        ("Registrations", "alice"),
    ];
    for (i, title) in Driver::tabs().iter().enumerate() {
        let key = char::from_digit(i as u32 + 1, 10).expect("nine tabs at most");
        tui.press(KeyCode::Char(key)).await.expect("a key");
        let screen = tui.screen(160, 48);
        wrong.check(
            tui.tab() == *title,
            format!("key {key} opened {} not {title}", tui.tab()),
        );
        if let Some(e) = tui.error() {
            wrong.0.push(format!("TUI {title}: {e}"));
        }
        if let Some((_, text)) = expect.iter().find(|(t, _)| t == title) {
            wrong.check(
                screen.contains(text),
                format!("TUI {title}: `{text}` is not on the screen:\n{screen}"),
            );
        }
    }
    // A user made through the Users tab's form.
    tui.press(KeyCode::Char('3')).await.unwrap();
    tui.press(KeyCode::Char('a')).await.unwrap();
    tui.type_text("erin").await.unwrap();
    tui.press(KeyCode::Tab).await.unwrap();
    tui.type_text("Erin").await.unwrap();
    tui.press(KeyCode::Tab).await.unwrap();
    tui.type_text("Erin-pw-1").await.unwrap();
    tui.press(KeyCode::Enter).await.unwrap();
    let (status, erin) = api.get("/users/erin").await;
    let said = tui.error().map(String::from);
    let screen = tui.screen(160, 48);
    wrong.check(
        status == 200 && erin["display_name"] == "Erin",
        format!(
            "TUI: the add form made no user ({status} {erin}); the app says {:?}\n{}",
            said, screen
        ),
    );
    wrong.check(!tui.quit_asked(), "TUI: typing into a form quit the app");
    // A save the API refuses is shown in the form, not dropped silently.
    tui.press(KeyCode::Char('a')).await.unwrap();
    tui.type_text("frank").await.unwrap();
    tui.press(KeyCode::Tab).await.unwrap();
    tui.press(KeyCode::Tab).await.unwrap();
    tui.type_text("weak").await.unwrap();
    tui.press(KeyCode::Enter).await.unwrap();
    let screen = tui.screen(160, 60);
    wrong.check(
        screen.contains("Failed to create user"),
        format!("TUI: a refused save said nothing:\n{screen}"),
    );
    tui.press(KeyCode::Esc).await.unwrap();

    if let Some(id) = &call_id {
        let r = cli.run(&["call", "hangup", id, "--yes"]);
        if wrong.ran("call hangup", &r) {
            wrong.check(
                call.ended(SOON).await && answered.ended(SOON).await,
                "call hangup: the phones' call did not end",
            );
        }
    }
    if call_id.is_none() {
        call.hangup().await.ok();
    }

    let r = cli.run(&["registration", "delete", &aor, "--yes"]);
    if wrong.ran("registration delete", &r) {
        let (_, left) = api.get(&format!("/registrations/{aor}")).await;
        wrong.check(
            rows(&left).is_empty(),
            format!("registration delete: Alice still has {left}"),
        );
    }

    // ---- phone numbers ----
    let r = cli.run(&[
        "phone",
        "add",
        "+15550001111",
        "--tenant-id",
        &tenant,
        "--cnam",
        "FCP Test",
    ]);
    let number_id = if wrong.ran("phone add", &r) {
        r.json().and_then(|v| v["id"].as_str().map(String::from))
    } else {
        None
    };
    wrong.check(
        number_id.is_some() || !r.ok,
        format!("phone add: no id in {}", r.stdout.trim()),
    );
    let r = cli.run(&["phone", "list"]);
    if wrong.ran("phone list", &r) {
        wrong.check(
            r.stdout.contains("+15550001111"),
            format!("phone list: {}", r.stdout.trim()),
        );
    }
    if let Some(id) = &number_id {
        let r = cli.run(&["phone", "show", id]);
        wrong.ran("phone show", &r);
        let r = cli.run(&[
            "phone",
            "update",
            id,
            "--cnam",
            "FCP Two",
            "--e911-street",
            "1 Main St",
            "--e911-city",
            "Springfield",
            "--e911-state",
            "IL",
            "--e911-postal-code",
            "62701",
            "--e911-callback",
            "+15550001111",
        ]);
        if wrong.ran("phone update", &r) {
            let (_, n) = api.get(&format!("/phone-numbers/{id}")).await;
            wrong.check(
                n["cnam"] == "FCP Two",
                format!("phone update: the number reads {n}"),
            );
        }
        let r = cli.run(&["phone", "activate", id]);
        if wrong.ran("phone activate", &r) {
            let (_, n) = api.get(&format!("/phone-numbers/{id}")).await;
            wrong.check(
                n["state"] == "active",
                format!("phone activate: the number reads {n}"),
            );
        }
        let r = cli.run(&["phone", "delete", id, "--force"]);
        if wrong.ran("phone delete", &r) {
            let (status, _) = api.get(&format!("/phone-numbers/{id}")).await;
            wrong.check(
                status == 404,
                format!("phone delete: the number reads {status}"),
            );
        }
    }

    // ---- devices ----
    let r = cli.run(&[
        "device",
        "add",
        "Desk 1",
        "--device-type",
        "desk_phone",
        "--tenant-id",
        &tenant,
        "--mac-address",
        "00:11:22:33:44:55",
        "--model",
        "VVX 250",
    ]);
    let device_id = if wrong.ran("device add", &r) {
        r.json().and_then(|v| v["id"].as_str().map(String::from))
    } else {
        None
    };
    let r = cli.run(&["device", "list"]);
    if wrong.ran("device list", &r) {
        wrong.check(
            r.stdout.contains("Desk 1"),
            format!("device list: {}", r.stdout.trim()),
        );
    }
    if let Some(id) = &device_id {
        let r = cli.run(&["device", "show", id]);
        wrong.ran("device show", &r);
        let r = cli.run(&[
            "device",
            "update",
            id,
            "--name",
            "Desk 2",
            "--location",
            "Lab",
        ]);
        if wrong.ran("device update", &r) {
            let (_, d) = api.get(&format!("/devices/{id}")).await;
            wrong.check(
                d["name"] == "Desk 2",
                format!("device update: the device reads {d}"),
            );
        }
        let r = cli.run(&["device", "delete", id, "--force"]);
        if wrong.ran("device delete", &r) {
            let (status, _) = api.get(&format!("/devices/{id}")).await;
            wrong.check(
                status == 404,
                format!("device delete: the device reads {status}"),
            );
        }
    } else {
        wrong
            .0
            .push(format!("device add: no id in {}", r.stdout.trim()));
    }

    // ---- contexts and settings, in the test's own directory ----
    let r = cli.run_in_context(&["context", "add", "lab", &url]);
    wrong.ran("context add", &r);
    for args in [
        vec!["context", "list"],
        vec!["context", "use", "lab"],
        vec!["context", "current"],
        vec!["context", "show", "lab"],
    ] {
        let r = cli.run_in_context(&args);
        wrong.ran(&args.join(" "), &r);
    }
    let r = cli.run_in_context(&["context", "current"]);
    wrong.check(
        r.stdout.contains("lab"),
        format!(
            "context use lab: the current context is {}",
            r.stdout.trim()
        ),
    );
    let r = cli.run_in_context(&["config", "show"]);
    wrong.ran("config show", &r);
    let r = cli.run_in_context(&["config", "set", "deployment.mode", "enterprise"]);
    if wrong.ran("config set", &r) {
        let r = cli.run_in_context(&["config", "get", "deployment.mode"]);
        if wrong.ran("config get", &r) {
            wrong.check(
                r.stdout.contains("enterprise"),
                format!("config get: {}", r.stdout.trim()),
            );
        }
    }
    let r = cli.run_in_context(&["context", "delete", "lab"]);
    wrong.ran("context delete", &r);

    admin.stop().await;
    node.stop().await;
    db.drop_db().await;
    assert!(
        wrong.0.is_empty(),
        "{} disagreements:\n\n{}",
        wrong.0.len(),
        wrong.0.join("\n\n")
    );
}

/// The TUI by role (docs/DEEP_TESTING_2.md D7c, Q8): it used to act as a
/// super administrator whoever signed in, offering every tab and action
/// and leaving the API to refuse. Now it asks `/auth/access`. For each
/// role, the tabs it offers are exactly those whose list the API lets
/// that token read, and an action the role may not take is refused in
/// the TUI without reaching the API.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_tui_offers_each_role_only_what_it_may_do() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping");
        return;
    };
    let dir = smoke::temp_dir();
    let _seed = Seed::new(db.url(), REALM).await;
    let http = free_port();
    let config = format!(
        r#"prompts_dir = "{dir}/prompts"

[service]
node_id = "cli-roles-admin"

[api]
bind_address = "127.0.0.1:{http}"
auth_enabled = true
auth_token = "{TOKEN}"

[storage]
database_url = "{db}"

[logging]
level = "info"
format = "compact"
"#,
        db = db.url(),
        dir = smoke::toml_path(dir.path()),
    );
    let admin = Service::start(
        "admin",
        fcp_testkit::bins::path("fcp-admin", "fcp-admin"),
        &config,
        &loopback(http, "/api/v1/health"),
    )
    .await;
    let url = format!("http://127.0.0.1:{http}");
    let api = Api {
        base: url.clone(),
        http: reqwest::Client::new(),
    };
    const PASSWORD: &str = "Str0ng-Passw0rd!";
    let mut tokens = vec![("the static token".to_string(), TOKEN.to_string())];
    for (name, role) in [
        ("ta", "tenant_admin"),
        ("rho", "read_only"),
        ("pat", "end_user"),
    ] {
        let (status, made) = api
            .post(
                "/users",
                serde_json::json!({
                    "username": name, "password": PASSWORD, "role": role,
                    "email": format!("{name}@cli.test"),
                }),
            )
            .await;
        assert!(status < 300, "make {name}: {status} {made}");
        tokens.push((role.to_string(), sign_in(&url, name, PASSWORD).await));
    }

    // Each tab and the list it reads, in the order of its number key.
    let lists: &[(&str, &[&str])] = &[
        ("Dashboard", &[]),
        ("Tenants", &["/tenants"]),
        ("Users", &["/users"]),
        ("Phone Numbers", &["/phone-numbers"]),
        ("Devices", &["/devices"]),
        ("Line Bindings", &["/line-bindings", "/devices"]),
        ("Calls", &["/calls"]),
        ("Registrations", &["/registrations"]),
        ("Debug", &["/debug/summary"]),
    ];
    assert_eq!(
        Driver::tabs(),
        lists.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
        "the test's tabs are the TUI's"
    );
    let mut wrong = Wrong::default();
    let http_client = reqwest::Client::new();
    for (who, token) in &tokens {
        let tui = Driver::new(ResolvedContext {
            name: "roles".into(),
            url: url.clone(),
            token: Some(token.clone()),
            events_url: None,
        })
        .await
        .expect("the TUI starts");
        if let Some(e) = tui.error() {
            wrong.0.push(format!("{who}: the TUI says {e}"));
        }
        let offered = tui.offered_tabs();
        // What the API says: a list it refuses (401/403) is a tab hidden;
        // anything else (a 502 with no call manager is still allowed).
        let mut allowed = vec![];
        for (tab, paths) in lists {
            let mut ok = true;
            for path in *paths {
                let status = http_client
                    .get(format!("{url}/api/v1{path}"))
                    .bearer_auth(token)
                    .send()
                    .await
                    .expect("the admin answers")
                    .status()
                    .as_u16();
                ok &= status != 401 && status != 403;
            }
            if ok {
                allowed.push(*tab);
            }
        }
        wrong.check(
            offered == allowed,
            format!("{who}: the TUI offers {offered:?}, the API allows {allowed:?}"),
        );
        eprintln!("{who}: {offered:?}");
    }

    // The read-only user sees Users but may not add one: refused in the
    // TUI, before any form, and nothing made.
    let (_, rho) = &tokens[2];
    let mut tui = Driver::new(ResolvedContext {
        name: "roles".into(),
        url: url.clone(),
        token: Some(rho.clone()),
        events_url: None,
    })
    .await
    .expect("the TUI starts");
    assert!(
        tui.offered_tabs().contains(&"Users"),
        "read-only sees Users"
    );
    tui.press(KeyCode::Char('3')).await.unwrap();
    assert_eq!(tui.tab(), "Users");
    tui.press(KeyCode::Char('a')).await.unwrap();
    let said = tui.error().map(String::from).unwrap_or_default();
    wrong.check(
        said.contains("Permission denied"),
        format!("read-only pressed `a` in Users and the TUI said {said:?}"),
    );
    wrong.check(
        !tui.screen(160, 48).contains("Add New User"),
        "read-only was shown the add form",
    );

    admin.stop().await;
    db.drop_db().await;
    assert!(
        wrong.0.is_empty(),
        "{} disagreements:\n\n{}",
        wrong.0.len(),
        wrong.0.join("\n\n")
    );
}
