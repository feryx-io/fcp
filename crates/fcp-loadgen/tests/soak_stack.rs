//! The soak against the compose stack built from this checkout
//! (`docs/DEEP_TESTING.md` D6): every service the compose file runs by
//! default, started from its own configuration against the test's
//! Postgres and Redis (`ComposeStack::start_local`), then
//! `fcp_loadgen::soak::run` with each service sampled as a process of
//! this user's.
//!
//! In CI it runs for `FCP_SOAK_SECONDS` (90 by default) as a check that
//! the soak itself works — the seeding, the three loads, the API traffic,
//! a sample of every service and store — since a minute is too short to
//! say anything levelled off. Given ten minutes or more, it also fails on
//! growth, which is how a soak is run on a workstation:
//!
//! ```text
//! FCP_SOAK_SECONDS=3600 FCP_SOAK_REPORT=soak.json cargo test -p fcp-loadgen --test soak_stack -- --nocapture
//! ```
//!
//! The weekly soak runs `fcp-soak` against the images instead
//! (`.github/workflows/soak.yml`). The compose file's ports are used as
//! they are, so this is the one test in its binary.

use fcp_loadgen::soak::admin::Admin;
use fcp_loadgen::soak::extras::Extras;
use fcp_loadgen::soak::stack::{MetricsSource, Process, StackProbe};
use fcp_loadgen::soak::{self, Room, SoakOptions};
use fcp_testkit::compose::ComposeStack;
use fcp_testkit::compose::DEFAULT_SERVICES;
use fcp_testkit::{cluster, TestDatabase};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A run this long is judged for growth.
const JUDGED_FROM: u64 = 600;

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn the_stack_holds_steady_under_load() {
    let Some(db) = TestDatabase::create().await else {
        eprintln!("FCP_TEST_DATABASE_URL not set; skipping the soak");
        return;
    };
    let Some(redis) = cluster::private_redis_url() else {
        eprintln!("FCP_TEST_REDIS_URL not set; skipping the soak");
        return;
    };
    let seconds: u64 = std::env::var("FCP_SOAK_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(90);
    let judged = seconds >= JUDGED_FROM;
    // One load at a time, to tell which one a growth belongs to:
    // `FCP_SOAK_CALLERS=0` leaves only the rooms, `FCP_SOAK_ROOMS=0` only
    // the calls.
    let callers: u32 = std::env::var("FCP_SOAK_CALLERS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(if judged { 10 } else { 4 });
    let with_rooms = std::env::var("FCP_SOAK_ROOMS").as_deref() != Ok("0");

    // The second soak's services (`docs/DEEP_TESTING_2.md` D6): the
    // registrar, and fcp-backup where restic is.
    let restic = restic();
    let mut names: Vec<&str> = DEFAULT_SERVICES.to_vec();
    names.push("fcp-registrar");
    if restic.is_some() {
        names.push("fcp-backup");
    } else {
        eprintln!("::notice::no restic (FCP_RESTIC, ~/.cache/fcp-restic/restic or on PATH): no fcp-backup");
    }
    let backup_files = tempfile::tempdir().unwrap();
    let stack = ComposeStack::load();
    let local = stack
        .start_local_services(&names, db.url(), &redis, |name, config, _| {
            if name == "fcp-conference" {
                conference_takes_any_codec(config);
            }
            if name == "fcp-backup" {
                *config = backup_config(config, restic.as_deref().unwrap(), backup_files.path());
            }
        })
        .await;
    let processes = local
        .services
        .iter()
        .map(|(name, service)| Process::Local {
            service: name.clone(),
            pid: service.pid().expect("a running service"),
        })
        .collect();
    let probe = StackProbe::new(
        processes,
        Some(db.url()),
        Some(&redis),
        vec![MetricsSource {
            service: "fcp-call-manager".into(),
            url: "http://127.0.0.1:8084/metrics".into(),
            token: Some(stack.dotenv("FCP_CALL_MANAGER_API_TOKEN")),
        }],
    )
    .await;

    let duration = Duration::from_secs(seconds);
    let options = SoakOptions {
        admin: Admin {
            base: "http://127.0.0.1:8080".into(),
            token: stack.dotenv("FCP_ADMIN_AUTH_TOKEN"),
        },
        sip: "127.0.0.1:5060".parse().unwrap(),
        realm: "fcp.local".into(),
        duration,
        warmup: (duration / 5).min(Duration::from_secs(30 * 60)),
        sample_interval: Duration::from_secs(if judged { 15 } else { 5 }),
        callers,
        cps: 0.5,
        call_secs: if judged { 20 } else { 8 },
        rooms: if with_rooms {
            vec![
                Room {
                    number: "8801".into(),
                    callers: 3,
                    call_secs: if judged { 30 } else { 10 },
                },
                Room {
                    number: "8802".into(),
                    callers: 2,
                    call_secs: if judged { 15 } else { 6 },
                },
            ]
        } else {
            Vec::new()
        },
        api_every: Duration::from_secs(if judged { 5 } else { 2 }),
        extras: Extras {
            setting_every: Some(Duration::from_secs(if judged { 300 } else { 20 })),
            snmp: true,
            wrong_passwords: vec!["127.0.0.2".into(), "127.0.0.3".into()],
            wrong_password_every: Duration::from_secs(if judged { 20 } else { 5 }),
            registrar: Some("127.0.0.1:5062".parse().unwrap()),
            voicemail_every: Some(Duration::from_secs(if judged { 180 } else { 30 })),
            backup: restic.is_some().then(|| {
                (
                    backup_files
                        .path()
                        .join("repo")
                        .to_string_lossy()
                        .into_owned(),
                    "*/15 * * * *".to_string(),
                )
            }),
            host: None,
            video_room: Some(fcp_loadgen::soak::stage::VideoRoom {
                number: "8803".into(),
                people: 3,
                stay: Duration::from_secs(if judged { 120 } else { 20 }),
            }),
            webinar: Some(fcp_loadgen::soak::stage::Webinar {
                number: "8804".into(),
                // `FCP_SOAK_ATTENDEES` for a busier webinar.
                attendees: std::env::var("FCP_SOAK_ATTENDEES")
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(4),
                stay: Duration::from_secs(if judged { 90 } else { 15 }),
            }),
        },
    };
    let report = match soak::run(options, probe).await {
        Ok(report) => report,
        Err(e) => local.fail(&format!("the soak did not run: {e:#}")).await,
    };
    println!("{}", report.summary());
    if let Ok(path) = std::env::var("FCP_SOAK_REPORT") {
        std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
        println!("report written to {path}");
    }

    // Every load answered and heard, and the API answered.
    for (name, load) in &report.loads {
        let m = &load.measurements;
        if !load.within_budget() || m.answered == 0 {
            local.fail(&format!("{name}: {}", load.summary())).await;
        }
    }
    if !report.extras.errors.is_empty() {
        local
            .fail(&format!(
                "the extra loads went wrong: {:#?}",
                report.extras.errors
            ))
            .await;
    }
    assert_eq!(report.api_failures, 0, "the API failed: {:?}", report.api);
    assert!(
        report
            .api
            .get("sign in")
            .is_some_and(|c| c.contains_key(&200)),
        "the API user signed in: {:?}",
        report.api
    );

    // Every extra load did its work and reached its sink.
    let e = &report.extras;
    assert!(e.settings_changed > 0, "a live setting was changed: {e:?}");
    assert!(
        e.traps_received > 0,
        "the SNMP manager was sent traps: {e:?}"
    );
    assert!(e.wrong_passwords_sent > 0, "{e:?}");
    assert!(
        e.registrar_registrations >= 3,
        "the registrar took its phones: {e:?}"
    );
    assert!(e.messages_left > 0, "messages were left: {e:?}");
    assert!(
        e.video_joins >= 3 && e.video_packets_received > 0,
        "the video room was used and forwarded: {e:?}"
    );
    assert!(e.attendees_joined >= 4, "the audience came: {e:?}");
    assert_eq!(
        e.attendees_heard_stage, e.attendees_joined,
        "every attendee heard the stage: {e:?}"
    );
    assert_eq!(e.questions_asked, e.attendees_joined, "{e:?}");
    assert_eq!(e.chat_posted, e.attendees_joined, "{e:?}");
    assert_eq!(
        e.emails_received, e.messages_left,
        "every message was mailed: {e:?}"
    );
    if restic.is_some() {
        assert!(e.backups_succeeded > 0, "a backup ran: {e:?}");
        assert_eq!(e.backups_failed, 0, "no backup failed: {e:?}");
    }
    assert!(
        report
            .api
            .get("set presence")
            .is_some_and(|c| c.contains_key(&200)),
        "presence was set: {:?}",
        report.api
    );

    // Every service and store was sampled.
    let last = report.samples.last().expect("samples");
    for (name, _) in &local.services {
        for what in ["rss_bytes", "fds", "threads"] {
            let v = last.series.get(&format!("process/{name}/{what}"));
            assert!(v.is_some_and(|v| *v > 0.0), "{name} {what}: {v:?}");
        }
    }
    assert!(
        last.series
            .get("process/fcp-call-manager/udp_sockets")
            .is_some_and(|v| *v > 0.0),
        "the call manager's UDP sockets were counted"
    );
    for series in ["postgres/connections", "redis/keys", "table/users/rows"] {
        assert!(last.series.contains_key(series), "{series} was sampled");
    }
    assert!(
        last.series
            .keys()
            .any(|k| k.starts_with("metric/fcp-call-manager/")),
        "the call manager's gauges were read with its token"
    );

    if judged {
        let leaks: Vec<String> = report.leaks().iter().map(|v| v.series.clone()).collect();
        assert!(leaks.is_empty(), "grew and kept growing: {leaks:?}");
        assert!(report.passed(), "{}", report.summary());
    }

    for (_, service) in local.services.into_iter().rev() {
        let log = service.stop().await;
        assert!(!log.contains("panicked"), "a service panicked:\n{log}");
    }
    db.drop_db().await;
}

/// restic, as fcp-backup's own tests find it.
fn restic() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("FCP_RESTIC") {
        return Some(p.into());
    }
    let cached = std::env::var("HOME")
        .map(|h| PathBuf::from(h).join(".cache/fcp-restic/restic"))
        .ok()
        .filter(|p| p.is_file());
    cached.or_else(|| {
        std::process::Command::new("restic")
            .arg("version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|_| "restic".into())
    })
}

/// pg_dump, from `FCP_TEST_PG_BIN` or on PATH.
fn pg_tool(name: &str) -> String {
    std::env::var("FCP_TEST_PG_BIN")
        .map(|d| Path::new(&d).join(name).to_string_lossy().into_owned())
        .unwrap_or_else(|_| name.to_string())
}

/// fcp-backup from a file alone: the compose project's settings name the
/// image's tools and volumes, which this host does not have. Its key ring
/// is the stack's, found beside the cache file the compose configuration
/// names (`<dir>/var-lib-fcp-backup/…` once localized).
fn backup_config(compose: &str, restic: &Path, files: &Path) -> String {
    let cache = compose
        .lines()
        .find_map(|l| l.trim().strip_prefix("cache_file = \""))
        .and_then(|v| v.strip_suffix('"'))
        .expect("the compose configuration's cache_file");
    let dir = Path::new(cache).parent().and_then(Path::parent).unwrap();
    let data = files.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("greeting.txt"), "soak").unwrap();
    let work = files.join("work");
    format!(
        r#"[service]
node_id = "backup-1"

[http]
bind_address = "127.0.0.1:8096"

[storage]
database_url = "set by FCP_BACKUP_DATABASE_URL"

[backup]
restic = "{restic}"
pg_dump = "{pg_dump}"
work_dir = "{work}"
poll_secs = 5
key_ring = "{dir}/var-lib-fcp/certs/master.key"

[backup.paths]
soak-data = "{data}"
fcp-certs = "{dir}/var-lib-fcp/certs"

[restore]
pg_restore = "{pg_restore}"

[logging]
level = "info"
format = "compact"
"#,
        restic = restic.display(),
        pg_dump = pg_tool("pg_dump"),
        pg_restore = pg_tool("pg_restore"),
        work = work.display(),
        dir = dir.display(),
        data = data.display(),
    )
}

/// A conference server built here has no native video codecs: its seed
/// lets it offer the raw test codec (as the conference tests do), and
/// skips the startup benchmark. The images have them, so this is local.
fn conference_takes_any_codec(config: &str) {
    let Some(at) = config.find("import_file = \"") else {
        return;
    };
    let rest = &config[at + "import_file = \"".len()..];
    let path = &rest[..rest.find('"').unwrap_or(rest.len())];
    let seed = std::fs::read_to_string(path).expect("the conference seed");
    let seed = seed.replacen(
        "[conference]\n",
        "[conference]\nvideo_native_codecs_only = false\nvideo_benchmark_seconds = 0\n",
        1,
    );
    std::fs::write(path, seed).expect("the conference seed");
}
