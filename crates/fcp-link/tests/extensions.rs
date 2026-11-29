//! Extensions rung where their location is served
//! (`docs/LOCATION_DIAL_PLANS.md` L4): a location's dial plan names the
//! site whose stack serves its phones, synced with the rest of the dial
//! plan; a site's call to an extension it does not serve goes up its link,
//! and the cloud's SBC sends one served by another site down that site's
//! link, or to the cloud's call manager for one the cloud serves. With the
//! serving site's call manager gone, its extensions answer 480. Gated on
//! `FCP_TEST_DATABASE_URL`; skipped with a notice when unset.

mod common;

use common::{cloud_with_site_opts, CloudOptions};
use fcp_core::dial_plan::DialPlanStore;
use fcp_core::storage::{CredentialStore, ExtensionStore, SiteLocationStore};
use fcp_testkit::media::allocate_rtp_range;
use fcp_testkit::smoke::{free_port, http_request, loopback, toml_path};
use fcp_testkit::{bins, Phone, Service, TestDatabase};
use std::net::SocketAddr;
use std::time::Duration;

const REALM: &str = "fcp.local";
const PASSWORD: &str = "Phone-at-a-site-2026!";
const SOON: Duration = Duration::from_secs(10);

/// Register until the registrar answers 200, or give up.
async fn registers(what: &str, phone: &Phone) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let code = phone.register().await.unwrap();
        if code == 200 {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what}: the registrar kept answering {code}"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// A call manager's TOML: the cloud's, or the site's.
#[allow(clippy::too_many_arguments)]
fn call_manager_toml(
    node_id: &str,
    sip: u16,
    http: u16,
    db: &str,
    dir: &str,
    rtp_start: u16,
    tls_ca: Option<&str>,
) -> String {
    let tls_ca = match tls_ca {
        Some(path) => format!("tls_ca_path = \"{path}\"\n"),
        None => String::new(),
    };
    format!(
        r#"[service]
node_id = "{node_id}"

[sip]
udp_bind = "127.0.0.1:{sip}"
tcp_bind = "127.0.0.1:{sip}"
local_ip = "127.0.0.1"
{tls_ca}
[registrar]
auth_enabled = true
realm = "{REALM}"

[storage]
database_url = "{db}"

[cdr]
spool_dir = "{dir}/{node_id}-cdr-spool"

[http]
bind_address = "127.0.0.1:{http}"

[calls]
call_timeout_seconds = 8

[b2bua.forking]
timeout = 8

[media]
rtp_port_start = {rtp_start}
rtp_port_end = {rtp_end}
prompts_dir = "{dir}/{node_id}-prompts"
tts_cache_dir = "{dir}/{node_id}-tts-cache"
recording_dir = "{dir}/{node_id}-recordings"

[trunk_routing]
refresh_secs = 1

# The cloud SBC stands in front of this node and names the site a call
# came from; the site's phones and the test's carrier are on the loopback.
[e911]
trusted_edges = ["127.0.0.0/8"]

[logging]
level = "info"
format = "compact"
"#,
        rtp_end = rtp_start + 60,
    )
}

/// The SBC's `/admin/sites`: the sites bound there.
async fn bound_sites(sbc_http: u16) -> Vec<serde_json::Value> {
    let (code, text) = http_request("GET", &loopback(sbc_http, "/admin/sites"), &[], None)
        .await
        .unwrap();
    assert_eq!(code, 200, "{text}");
    serde_json::from_str::<Vec<serde_json::Value>>(&text).unwrap()
}

/// Wait until the SBC lists `site_id` as bound (or, with `bound` false,
/// no longer does); what went wrong otherwise.
async fn site_bound_at(
    sbc_http: u16,
    site_id: &str,
    bound: bool,
    within: Duration,
) -> Result<(), String> {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        let sites = bound_sites(sbc_http).await;
        let is_bound = sites.iter().any(|s| s["site_id"] == site_id);
        if is_bound == bound {
            if bound {
                let site = sites.iter().find(|s| s["site_id"] == site_id).unwrap();
                if site["via_flow"] != true {
                    return Err(format!(
                        "the site is not reached down the connection it opened: {site}"
                    ));
                }
            }
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "the SBC {} the site after {within:?}: {sites:?}",
                if bound { "never bound" } else { "still lists" }
            ));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Every service, stopped together with their logs shown when something
/// went wrong.
struct Nodes(Vec<(&'static str, Service)>);

impl Nodes {
    async fn fail(self, what: &str) -> ! {
        let mut logs = String::new();
        for (name, service) in self.0 {
            logs.push_str(&format!("\n===== {name} =====\n"));
            logs.push_str(&service.kill().await);
        }
        panic!("{what}\n{logs}");
    }

    fn take(&mut self, name: &str) -> Option<Service> {
        let at = self.0.iter().position(|(n, _)| *n == name)?;
        Some(self.0.remove(at).1)
    }
}

macro_rules! check {
    ($nodes:expr, $cond:expr, $($arg:tt)+) => {
        if !$cond {
            $nodes.fail(&format!($($arg)+)).await;
        }
    };
}

async fn pg(url: &str) -> fcp_storage_postgres::PostgresStorage {
    fcp_storage_postgres::PostgresStorage::new(fcp_storage_postgres::PostgresConfig {
        connection_string: url.to_string(),
        read_replica_url: None,
        max_replica_lag: Duration::from_secs(5),
        max_connections: 4,
        connection_timeout: Duration::from_secs(30),
        encryption: None,
    })
    .await
    .expect("a database")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn extensions_ring_where_their_location_is_served() {
    let Some(a_db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the extensions test");
        return;
    };
    let b_db = TestDatabase::create()
        .await
        .expect("a second site database");
    let (sbc_sip, sbc_tls, sbc_http) = (free_port(), free_port(), free_port());
    let (cloud_sip, cloud_http) = (free_port(), free_port());
    let (a_sip, a_http) = (free_port(), free_port());
    let (b_sip, b_http) = (free_port(), free_port());
    let cloud = cloud_with_site_opts(CloudOptions {
        site_database_url: Some(a_db.url()),
        sip_host: Some(format!("127.0.0.1:{sbc_tls}")),
        ..Default::default()
    })
    .await
    .expect("the database was there a moment ago");
    let (b_site, b_link) = cloud.another_site("acme-branch", b_db.url()).await;
    let dir = toml_path(cloud.dir.path());
    let tenant: fcp_core::TenantId = cloud.tenant_id.parse().unwrap();
    let storage = pg(cloud.db.url()).await;

    // Head office is the cloud's; the plant is site A's, the branch site B's.
    let mut places = Vec::new();
    for (name, served) in [
        ("Head office", "cloud".to_string()),
        ("Plant", cloud.site_id.clone()),
        ("Branch", b_site.clone()),
    ] {
        let loc = fcp_core::SiteLocation::new(name.to_string(), tenant);
        storage.put_location(loc.clone()).await.unwrap();
        let (code, plan) = cloud
            .admin_call(
                "PUT",
                &format!("/api/v1/locations/{}/dial-plan", loc.id),
                true,
                Some(&serde_json::json!({ "served_by": served }).to_string()),
            )
            .await;
        assert_eq!(code, 200, "{plan}");
        places.push(loc.id);
    }
    let (hq, plant, branch) = (places[0], places[1], places[2]);
    let (code, refused) = cloud
        .admin_call(
            "PUT",
            &format!("/api/v1/locations/{hq}/dial-plan"),
            true,
            Some(&serde_json::json!({ "served_by": "site-nobody" }).to_string()),
        )
        .await;
    assert_eq!(code, 400, "a site of nobody's serves nothing: {refused}");

    // Carol at head office (1003), Alice at the plant (1001), Bob at the
    // branch (1002).
    for (name, ext, at) in [
        ("carol", "1003", hq),
        ("alice", "1001", plant),
        ("bob", "1002", branch),
    ] {
        let (code, made) = cloud
            .admin_call(
                "POST",
                "/api/v1/users",
                true,
                Some(
                    &serde_json::json!({
                        "username": name,
                        "password": PASSWORD,
                        "display_name": name,
                        "extension": ext,
                        "tenant_id": cloud.tenant_id,
                    })
                    .to_string(),
                ),
            )
            .await;
        assert_eq!(code, 201, "{made}");
        let mut row = storage
            .get_extension_by_number(&tenant, ext)
            .await
            .unwrap()
            .expect("the user's extension");
        row.location_id = Some(at);
        storage.put_extension(row).await.unwrap();
    }
    assert!(storage
        .get_user_in_tenant("bob", &tenant)
        .await
        .unwrap()
        .is_some());

    let cloud_cm = Service::start_with(
        "fcp-call-manager (cloud)",
        bins::path("fcp-call-manager", "fcp-call-manager"),
        // The cloud's edge holds the sites' links: what a site serves is
        // sent there.
        &format!(
            "{}\n[b2bua]\ncloud_edge_uri = \"sip:127.0.0.1:{sbc_sip}\"\n",
            call_manager_toml(
                "cloud-cm",
                cloud_sip,
                cloud_http,
                cloud.db.url(),
                &dir,
                allocate_rtp_range(60),
                None,
            )
        ),
        &loopback(cloud_http, "/health"),
        &[],
    )
    .await;
    let sbc_cert = cloud.ca.node("fcp-sbc");
    let sbc_rtp = allocate_rtp_range(60);
    let sbc_config = format!(
        r#"[service]
node_id = "cloud-sbc"
drain_wait_secs = 0

[core]
external_domain = "{REALM}"
tls_bind = "127.0.0.1:{sbc_tls}"
tls_cert = "{cert}"
tls_key = "{key}"

[core.storage]
enabled = true
database_url = "{db}"

[core.nat]
rtp_port_start = {sbc_rtp}
rtp_port_end = {sbc_rtp_end}

[[core.trunks]]
name = "call-manager"
enabled = true
direction = "Bidirectional"
hosts = ["127.0.0.1:{cloud_sip}"]
inbound_sources = ["127.0.0.1/32"]
priority = 1
weight = 100
register = false
max_concurrent_calls = 0

# The cloud's call manager names the tenant and caller of what it sends
# for a site to answer.
[core.e911]
trusted_edges = ["127.0.0.0/8"]
"#,
        cert = toml_path(&sbc_cert.cert_path),
        key = toml_path(&sbc_cert.key_path),
        db = cloud.db.url(),
        sbc_rtp_end = sbc_rtp + 60,
    );
    let sbc_bind = format!("127.0.0.1:{sbc_sip}");
    let sbc_health = format!("127.0.0.1:{sbc_http}");
    let sbc = Service::start_with(
        "fcp-sbc",
        bins::path("fcp-sbc", "fcp-sbc"),
        &sbc_config,
        &loopback(sbc_http, "/health"),
        &[
            ("FCP_SBC_BIND", sbc_bind.as_str()),
            ("FCP_SBC_HEALTH_BIND", sbc_health.as_str()),
        ],
    )
    .await;
    let ca = toml_path(&cloud.ca.ca_path);
    let a_cm = Service::start_with(
        "fcp-call-manager (site A)",
        bins::path("fcp-call-manager", "fcp-call-manager"),
        &call_manager_toml(
            "site-a-cm",
            a_sip,
            a_http,
            a_db.url(),
            &dir,
            allocate_rtp_range(60),
            Some(&ca),
        ),
        &loopback(a_http, "/health"),
        &[],
    )
    .await;
    let b_cm = Service::start_with(
        "fcp-call-manager (site B)",
        bins::path("fcp-call-manager", "fcp-call-manager"),
        &call_manager_toml(
            "site-b-cm",
            b_sip,
            b_http,
            b_db.url(),
            &dir,
            allocate_rtp_range(60),
            Some(&ca),
        ),
        &loopback(b_http, "/health"),
        &[],
    )
    .await;
    let mut nodes = Nodes(vec![
        ("site B's call manager", b_cm),
        ("site A's call manager", a_cm),
        ("the SBC", sbc),
        ("the cloud's call manager", cloud_cm),
        ("site B's link", b_link),
    ]);
    for site in [&cloud.site_id, &b_site] {
        if let Err(e) = site_bound_at(sbc_http, site, true, Duration::from_secs(90)).await {
            nodes.fail(&e).await;
        }
    }

    // The plans reached both sites: each knows who serves the branch.
    for url in [a_db.url(), b_db.url()] {
        let site_store = pg(url).await;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            let plans = site_store
                .list_location_dial_plans(&tenant)
                .await
                .unwrap_or_default();
            let at_branch = plans.iter().find(|(l, _)| *l == branch);
            if at_branch.is_some_and(|(_, p)| {
                p.served_by.map(|s| match s {
                    fcp_core::dial_plan::ServedBy::Site(site) => site.to_string(),
                    fcp_core::dial_plan::ServedBy::Cloud => "cloud".into(),
                }) == Some(b_site.clone())
            }) {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                nodes
                    .fail(&format!("the dial plans never reached a site: {plans:?}"))
                    .await;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    let at = |port: u16| -> SocketAddr { format!("127.0.0.1:{port}").parse().unwrap() };
    let alice = Phone::new("alice", PASSWORD, REALM, at(a_sip))
        .await
        .unwrap();
    let bob = Phone::new("bob", PASSWORD, REALM, at(b_sip)).await.unwrap();
    let carol = Phone::new("carol", PASSWORD, REALM, at(cloud_sip))
        .await
        .unwrap();
    registers("alice at site A", &alice).await;
    registers("bob at site B", &bob).await;
    registers("carol at the cloud", &carol).await;

    // Site A to site B: up A's link, down B's.
    let call = alice.call("1002").await.unwrap();
    let Some(ringing) = bob.incoming(SOON).await else {
        nodes
            .fail("Bob at site B never rang for Alice's 1002")
            .await;
    };
    let bob_leg = ringing.answer().await.unwrap();
    if let Err(e) = call.answered(SOON).await {
        nodes
            .fail(&format!("Alice's call to Bob was not answered: {e}"))
            .await;
    }
    // Each link's leg is latched (its media address learnt from its first
    // packet), so both speak at once, as phones sending from the answer do.
    call.media().play_tone(880.0, 4000);
    bob_leg.media().play_tone(440.0, 4000);
    check!(
        nodes,
        bob_leg.media().heard(880, SOON).await,
        "Bob hears Alice across both links (received {} packets)",
        bob_leg.media().packets_received()
    );
    check!(
        nodes,
        call.media().heard(440, SOON).await,
        "Alice hears Bob across both links (received {} packets)",
        call.media().packets_received()
    );
    call.hangup().await.unwrap();
    check!(
        nodes,
        bob_leg.ended(SOON).await,
        "Alice's hangup reaches Bob"
    );

    // Site B to head office: up B's link, to the cloud's call manager.
    let call = bob.call("1003").await.unwrap();
    let Some(ringing) = carol.incoming(SOON).await else {
        nodes
            .fail("Carol at head office never rang for Bob's 1003")
            .await;
    };
    let carol_leg = ringing.answer().await.unwrap();
    if let Err(e) = call.answered(SOON).await {
        nodes
            .fail(&format!("Bob's call to Carol was not answered: {e}"))
            .await;
    }
    call.hangup().await.unwrap();
    check!(
        nodes,
        carol_leg.ended(SOON).await,
        "Bob's hangup reaches Carol"
    );

    // Head office to site A: the cloud's call manager sends it to the edge,
    // which sends it down A's link.
    let call = carol.call("1001").await.unwrap();
    let Some(ringing) = alice.incoming(SOON).await else {
        nodes
            .fail("Alice at site A never rang for Carol's 1001")
            .await;
    };
    let alice_leg = ringing.answer().await.unwrap();
    if let Err(e) = call.answered(SOON).await {
        nodes
            .fail(&format!("Carol's call to Alice was not answered: {e}"))
            .await;
    }
    call.media().play_tone(880.0, 4000);
    alice_leg.media().play_tone(440.0, 4000);
    check!(
        nodes,
        alice_leg.media().heard(880, SOON).await,
        "Alice hears Carol from the cloud (received {} packets)",
        alice_leg.media().packets_received()
    );
    check!(
        nodes,
        call.media().heard(440, SOON).await,
        "Carol hears Alice at the site (received {} packets)",
        call.media().packets_received()
    );
    call.hangup().await.unwrap();
    check!(
        nodes,
        alice_leg.ended(SOON).await,
        "Carol's hangup reaches Alice"
    );

    // Site B's call manager gone: its extensions answer 480.
    let b_cm = nodes.take("site B's call manager").unwrap();
    drop(b_cm.kill().await);
    if let Err(e) = site_bound_at(sbc_http, &b_site, false, Duration::from_secs(60)).await {
        nodes.fail(&e).await;
    }
    let call = alice.call("1002").await.unwrap();
    let failed = call.failed(SOON).await;
    check!(
        nodes,
        failed == Some(480),
        "Bob's extension with site B down: {failed:?}"
    );

    for (_, service) in nodes.0 {
        drop(service.kill().await);
    }
    cloud.finish().await;
}
