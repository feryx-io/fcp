//! The shipped site, live (`docs/SITE_SETUP.md`, hybrid phase 7): the
//! site stack under `deploy/docker-compose/site`, brought up by
//! `docker compose` from the nightly's images beside the cloud stack on
//! the same host, enrolled to it with a token the workflow took from the
//! cloud's admin API. This test starts nothing: it expects both stacks on
//! their compose files' ports and is gated on `FCP_LIVE_SITE`, the id of
//! the site the workflow made for the tenant `live`. Then: the cloud's
//! site record says enrolled with the link up and the site's call manager
//! on it; a user made in the cloud reaches the site's database down the
//! link and registers at the site's call manager; the site's link trunk
//! is bound at the cloud's SBC; the site's own admin refuses to make a
//! user, naming the cloud; and the site is no further behind the cloud
//! than nothing. Skipped, with a notice, when `FCP_LIVE_SITE` is unset.
//!
//! The upgrade leg (`docs/DEEP_TESTING_2.md` D4) runs that test on a
//! release's cloud and site, upgrades both in place, and runs the second
//! with `FCP_LIVE_SITE_STAGE=upgraded`: the site set up before the upgrade
//! carries on. Its link is up again with the site's call manager on this
//! release, the user made before still registers, one made after reaches
//! the site, a call between them at the site is heard and its record
//! reaches the cloud, and the site is in step.

use fcp_testkit::compose::ComposeStack;
use fcp_testkit::smoke::{http_request, loopback, trust_ca};
use fcp_testkit::Phone;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

const REALM: &str = "fcp.local";
const TENANT: &str = "live";
/// One the admin API's password policy accepts.
const PASSWORD: &str = "Carol-lives-2026!";
/// The site's call manager, as `site/configs/fcp-call-manager.toml` names it.
const SITE_CALL_MANAGER_NODE: &str = "site-cm-01";
/// How long the site may take: a snapshot, a trunk refresh, a heartbeat.
const A_WHILE: Duration = Duration::from_secs(90);

struct Admin {
    port: u16,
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
        let url = loopback(self.port, path);
        let (code, text) = http_request(method, &url, &headers, body)
            .await
            .unwrap_or_else(|e| panic!("{method} {url}: {e}"));
        (
            code,
            serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)),
        )
    }
}

/// Poll until `check` holds of what `path` returns, or fail with the last answer.
async fn until<F: Fn(&serde_json::Value) -> bool>(
    what: &str,
    admin: &Admin,
    path: &str,
    tenant: Option<&str>,
    check: F,
) -> serde_json::Value {
    let deadline = tokio::time::Instant::now() + A_WHILE;
    loop {
        let (code, body) = admin.call("GET", path, tenant, None).await;
        if code == 200 && check(&body) {
            return body;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what}: last {code} {body}"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Whether this run is after the upgrade leg's upgrade.
fn upgraded() -> bool {
    match std::env::var("FCP_LIVE_SITE_STAGE").as_deref() {
        Ok("upgraded") => true,
        Ok(other) => panic!("FCP_LIVE_SITE_STAGE is {other:?}; it is `upgraded` or unset"),
        Err(_) => false,
    }
}

/// The live tenant's id at the cloud.
async fn live_tenant(cloud_admin: &Admin) -> String {
    let (code, listed) = cloud_admin.call("GET", "/api/v1/tenants", None, None).await;
    assert_eq!(code, 200, "{listed}");
    listed
        .as_array()
        .cloned()
        .or_else(|| listed["data"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .find(|t| t["name"] == TENANT)
        .and_then(|t| t["id"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| panic!("the cloud has the tenant {TENANT}: {listed}"))
}

/// Register at the site until it answers 200: the user's row comes down
/// the link.
async fn register_at_site(
    who: &Phone,
    name: &str,
    cloud_admin: &Admin,
    site_path: &str,
    tenant: &str,
) {
    let deadline = tokio::time::Instant::now() + A_WHILE;
    loop {
        let code = who.register().await.expect("REGISTER at the site");
        if code == 200 {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            let (_, status) = cloud_admin.call("GET", site_path, Some(tenant), None).await;
            panic!("{name} never registered at the site (last {code}); the site: {status}");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// A user made in the cloud with an extension that rings them.
async fn cloud_user(cloud_admin: &Admin, tenant: &str, username: &str, extension: &str) -> String {
    let (code, made) = cloud_admin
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
    let id = made["id"].as_str().expect("a user id").to_string();
    extension_for(cloud_admin, tenant, &id, extension).await;
    id
}

async fn extension_for(cloud_admin: &Admin, tenant: &str, user_id: &str, extension: &str) {
    let (code, ext) = cloud_admin
        .call(
            "POST",
            "/api/v1/extensions",
            Some(tenant),
            Some(
                &serde_json::json!({
                    "number": extension,
                    "target": { "type": "user", "id": user_id },
                    "tenant_id": tenant,
                })
                .to_string(),
            ),
        )
        .await;
    assert_eq!(code, 201, "{ext}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_shipped_site_is_enrolled_and_in_step() {
    let Ok(site_id) = std::env::var("FCP_LIVE_SITE") else {
        eprintln!("FCP_LIVE_SITE not set; skipping the live site test");
        return;
    };
    if upgraded() {
        eprintln!("FCP_LIVE_SITE_STAGE is `upgraded`; the test after the upgrade runs instead");
        return;
    }
    let cloud = ComposeStack::load();
    let site = ComposeStack::load_site();
    if let Ok(ca) = std::env::var("FCP_LIVE_CA") {
        trust_ca(Path::new(&ca));
    }
    let cloud_admin = Admin {
        port: 8080,
        token: cloud.dotenv("FCP_ADMIN_AUTH_TOKEN"),
    };
    let site_admin = Admin {
        port: 18080,
        token: site.dotenv("FCP_ADMIN_AUTH_TOKEN"),
    };
    let sbc_token = cloud.dotenv("FCP_SBC_HEALTH_API_TOKEN");

    // Every service of the site answers the health check its compose
    // file gave it.
    for name in ["fcp-admin", "fcp-call-manager", "fcp-link"] {
        let url = &site.service(name).health_url;
        let (code, body) = http_request("GET", url, &[], None)
            .await
            .unwrap_or_else(|e| panic!("{name} {url}: {e}"));
        assert_eq!(code, 200, "{name} {url}: {body}");
    }

    // The live tenant, and its site as the cloud sees it: enrolled, the
    // link up, the site's call manager on it with its release.
    let (code, listed) = cloud_admin.call("GET", "/api/v1/tenants", None, None).await;
    assert_eq!(code, 200, "{listed}");
    let tenant = listed
        .as_array()
        .cloned()
        .or_else(|| listed["data"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .find(|t| t["name"] == TENANT)
        .and_then(|t| t["id"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| panic!("the cloud has the tenant {TENANT}: {listed}"));
    let site_path = format!("/api/v1/sites/{site_id}");
    let record = until(
        "the site enrolled with its link up and its call manager on it",
        &cloud_admin,
        &site_path,
        Some(&tenant),
        |s| {
            s["status"] == "enrolled"
                && s["link_up"] == true
                && s["nodes"]
                    .as_array()
                    .is_some_and(|n| n.iter().any(|n| n["node_id"] == SITE_CALL_MANAGER_NODE))
        },
    )
    .await;
    let cm_release = record["nodes"]
        .as_array()
        .and_then(|n| n.iter().find(|n| n["node_id"] == SITE_CALL_MANAGER_NODE))
        .and_then(|n| n["version"].as_str())
        .unwrap_or_default()
        .to_string();
    assert!(
        !cm_release.is_empty(),
        "the site's call manager's release: {record}"
    );
    assert!(
        record["trunk_id"].as_str().is_some_and(|t| !t.is_empty()),
        "the site got a link trunk when it enrolled: {record}"
    );

    // A user made in the cloud reaches the site: she registers at the
    // site's call manager with the password the cloud sealed and the
    // link brought down.
    let (code, made) = cloud_admin
        .call(
            "POST",
            "/api/v1/users",
            Some(&tenant),
            Some(
                &serde_json::json!({
                    "username": "carol",
                    "password": PASSWORD,
                    "display_name": "carol",
                    "tenant_id": tenant,
                })
                .to_string(),
            ),
        )
        .await;
    assert_eq!(code, 201, "{made}");
    let site_sip: SocketAddr = "127.0.0.1:5090".parse().unwrap();
    let carol = Phone::new("carol", PASSWORD, REALM, site_sip)
        .await
        .expect("phone binds");
    let deadline = tokio::time::Instant::now() + A_WHILE;
    loop {
        let code = carol.register().await.expect("REGISTER at the site");
        if code == 200 {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            let (_, status) = cloud_admin
                .call("GET", &site_path, Some(&tenant), None)
                .await;
            panic!("carol never registered at the site (last {code}); the site: {status}");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    // The site's link trunk is bound at the cloud's SBC: calls for the
    // site go down that flow.
    let bearer = format!("Bearer {sbc_token}");
    let deadline = tokio::time::Instant::now() + A_WHILE;
    loop {
        let (code, text) = http_request(
            "GET",
            &loopback(8094, "/admin/sites"),
            &[("Authorization", &bearer)],
            None,
        )
        .await
        .expect("the SBC's sites");
        assert_eq!(code, 200, "{text}");
        let bound: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap_or_default();
        if bound.iter().any(|s| s["site_id"] == site_id.as_str()) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the site never bound at the SBC: {text}"
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    // The site's own admin has her too, and refuses to make another:
    // users are the cloud's, and it says where.
    let (code, users) = site_admin
        .call("GET", "/api/v1/users", Some(&tenant), None)
        .await;
    assert_eq!(code, 200, "{users}");
    let has_carol = users
        .as_array()
        .cloned()
        .or_else(|| users["data"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .any(|u| u["username"] == "carol");
    assert!(has_carol, "carol at the site's admin: {users}");
    let (code, refused) = site_admin
        .call(
            "POST",
            "/api/v1/users",
            Some(&tenant),
            Some(
                &serde_json::json!({
                    "username": "dave",
                    "password": PASSWORD,
                    "display_name": "dave",
                    "tenant_id": tenant,
                })
                .to_string(),
            ),
        )
        .await;
    assert_eq!(code, 403, "{refused}");
    assert!(
        refused.to_string().contains("managed by the cloud"),
        "{refused}"
    );

    // And the site is in step: nothing behind, no sync error.
    let record = until(
        "the site caught up with the cloud",
        &cloud_admin,
        &site_path,
        Some(&tenant),
        |s| s["sync_behind"] == 0 && s["sync_error"].is_null(),
    )
    .await;
    println!(
        "live site {site_id}: enrolled, link up, {SITE_CALL_MANAGER_NODE} on release {cm_release}, carol registered, bound at the SBC, sync cursor {}",
        record["sync_cursor"]
    );
}

/// The site's call records as the cloud holds them: those its call
/// manager wrote, shipped up the link.
async fn site_call_records(cloud_admin: &Admin, tenant: &str) -> usize {
    let (code, cdrs) = cloud_admin
        .call("GET", "/api/v1/cdrs?limit=200", Some(tenant), None)
        .await;
    assert_eq!(code, 200, "{cdrs}");
    cdrs["data"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|r| r["kind"] == "call" && r["node_id"] == SITE_CALL_MANAGER_NODE)
                .count()
        })
        .unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_site_set_up_before_the_upgrade_carries_on() {
    if !upgraded() {
        eprintln!("FCP_LIVE_SITE_STAGE is not `upgraded`; skipping the site after an upgrade");
        return;
    }
    let site_id = std::env::var("FCP_LIVE_SITE").expect("FCP_LIVE_SITE names the upgraded site");
    let cloud = ComposeStack::load();
    let site = ComposeStack::load_site();
    if let Ok(ca) = std::env::var("FCP_LIVE_CA") {
        trust_ca(Path::new(&ca));
    }
    let cloud_admin = Admin {
        port: 8080,
        token: cloud.dotenv("FCP_ADMIN_AUTH_TOKEN"),
    };
    let site_admin = Admin {
        port: 18080,
        token: site.dotenv("FCP_ADMIN_AUTH_TOKEN"),
    };

    // Every service of the upgraded site is up.
    for name in ["fcp-admin", "fcp-call-manager", "fcp-link"] {
        let url = &site.service(name).health_url;
        let (code, body) = http_request("GET", url, &[], None)
            .await
            .unwrap_or_else(|e| panic!("{name} {url}: {e}"));
        assert_eq!(code, 200, "{name} {url}: {body}");
    }

    // The link came back on its own, with the certificate it enrolled
    // with before the upgrade, and the site's call manager is on it with
    // this release (not on a run given other images: a dispatch naming
    // `image_tag`).
    let tenant = live_tenant(&cloud_admin).await;
    let site_path = format!("/api/v1/sites/{site_id}");
    let any_version = std::env::var("FCP_LIVE_VERSION").as_deref() == Ok("any");
    let record = until(
        "the site's link up again with its call manager on this release",
        &cloud_admin,
        &site_path,
        Some(&tenant),
        |s| {
            s["status"] == "enrolled"
                && s["link_up"] == true
                && s["nodes"].as_array().is_some_and(|n| {
                    n.iter().any(|n| {
                        n["node_id"] == SITE_CALL_MANAGER_NODE
                            && (any_version || n["version"] == env!("CARGO_PKG_VERSION"))
                    })
                })
        },
    )
    .await;

    // Carol, made before the upgrade, still registers at the site with
    // the password the cloud sealed then.
    let site_sip: SocketAddr = "127.0.0.1:5090".parse().unwrap();
    let carol = Phone::new("carol", PASSWORD, REALM, site_sip)
        .await
        .expect("phone binds");
    register_at_site(&carol, "carol", &cloud_admin, &site_path, &tenant).await;

    // The sync goes on: an extension for Carol and a new user, Erin, made
    // in the cloud after the upgrade, reach the site.
    let (code, users) = cloud_admin
        .call("GET", "/api/v1/users?q=carol", Some(&tenant), None)
        .await;
    assert_eq!(code, 200, "{users}");
    let carol_id = users["data"]
        .as_array()
        .and_then(|l| l.iter().find(|u| u["username"] == "carol"))
        .and_then(|u| u["id"].as_str())
        .unwrap_or_else(|| panic!("carol at the cloud: {users}"))
        .to_string();
    extension_for(&cloud_admin, &tenant, &carol_id, "2001").await;
    cloud_user(&cloud_admin, &tenant, "erin", "2002").await;
    let erin = Phone::new("erin", PASSWORD, REALM, site_sip)
        .await
        .expect("phone binds");
    register_at_site(&erin, "erin", &cloud_admin, &site_path, &tenant).await;

    // Carol calls Erin at the site; a tone crosses the site's media path.
    let before = site_call_records(&cloud_admin, &tenant).await;
    until(
        "both extensions at the site's admin",
        &site_admin,
        "/api/v1/extensions?limit=200",
        Some(&tenant),
        |e| {
            let numbers: Vec<&str> = e["data"]
                .as_array()
                .map(|l| l.iter().filter_map(|x| x["number"].as_str()).collect())
                .unwrap_or_default();
            numbers.contains(&"2001") && numbers.contains(&"2002")
        },
    )
    .await;
    let call = carol.call("2002").await.expect("INVITE sent");
    let Some(incoming) = erin.incoming(A_WHILE).await else {
        panic!(
            "Erin's phone did not ring for 2002 at the site (Carol's call: {:?})",
            call.failed(Duration::from_secs(1)).await
        );
    };
    let erin_call = incoming.answer().await.expect("Erin answers");
    call.answered(A_WHILE)
        .await
        .expect("Carol hears the answer");
    call.media().play_tone(440.0, 4000);
    assert!(
        erin_call.media().heard(440, A_WHILE).await,
        "Erin hears Carol's tone through the upgraded site"
    );
    assert_eq!(call.hangup().await.expect("BYE"), 200);
    assert!(erin_call.ended(A_WHILE).await);

    // The call's record is shipped up the link to the cloud.
    let deadline = tokio::time::Instant::now() + A_WHILE;
    loop {
        let now = site_call_records(&cloud_admin, &tenant).await;
        if now > before {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the site's call record never reached the cloud ({before} before)"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    // The upgraded site's admin still refuses what the cloud owns.
    let (code, refused) = site_admin
        .call(
            "POST",
            "/api/v1/users",
            Some(&tenant),
            Some(
                &serde_json::json!({
                    "username": "frank",
                    "password": PASSWORD,
                    "display_name": "frank",
                    "tenant_id": tenant,
                })
                .to_string(),
            ),
        )
        .await;
    assert_eq!(code, 403, "{refused}");

    // And it is in step.
    let caught_up = until(
        "the upgraded site caught up with the cloud",
        &cloud_admin,
        &site_path,
        Some(&tenant),
        |s| s["sync_behind"] == 0 && s["sync_error"].is_null(),
    )
    .await;
    println!(
        "upgraded site {site_id}: link up, {SITE_CALL_MANAGER_NODE} on {}, carol and erin registered, a call heard and shipped up, sync cursor {} (was {} at the link's return)",
        env!("CARGO_PKG_VERSION"),
        caught_up["sync_cursor"],
        record["sync_cursor"]
    );
}
