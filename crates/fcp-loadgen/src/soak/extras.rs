//! The loads the second soak adds (`docs/DEEP_TESTING_2.md` D6): the
//! features that arrived after the first soak, each kept busy for the
//! whole run beside the calls and rooms.
//!
//! - a live setting changed every few minutes, which every binary takes;
//! - an SNMP destination with a manager listening, sent every call's
//!   events;
//! - wrong passwords from a few sources of their own, which the call
//!   manager blocks and escalates;
//! - phones registering with the standalone registrar;
//! - messages left in a mailbox that asks for email, mailed to a sink
//!   and deleted once sent;
//! - backups to a directory on a schedule.
//!
//! Each records what it did in the soak's [`ApiCounts`] — a 5xx or no
//! answer fails the run as the API traffic's do — and what reached its
//! sink is counted in [`ExtrasReport`].

use super::admin::{Admin, ApiCounts};
use anyhow::{Context, Result};
use fcp_testkit::snmp::StandInManager;
use fcp_testkit::{Phone, SmtpSink};
use serde::Serialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;
use tracing::warn;

/// The live setting flipped: read by every binary, harmless to change.
const LIVE_SETTING: &str = "snmp_agent.contact";
const SNMP_COMMUNITY: &str = "soak-noc";
/// The mailbox's owner never registers, so every call to them is a
/// message.
pub const MAILBOX_OWNER: &str = "vmowner";
pub const MAILBOX_EXTENSION: &str = "2999";
/// Calls the mailbox.
pub const MAILBOX_CALLER: &str = "vmcaller";
/// Register with the standalone registrar.
pub const REGISTRAR_USERS: [&str; 3] = ["reg1", "reg2", "reg3"];

/// What the extra loads do; each is off when unset.
#[derive(Debug, Clone, Default)]
pub struct Extras {
    /// Change [`LIVE_SETTING`] this often.
    pub setting_every: Option<Duration>,
    /// Make an SNMP destination sent every call event.
    pub snmp: bool,
    /// Wrong passwords from these local addresses (`127.0.0.2`), each
    /// this often.
    pub wrong_passwords: Vec<String>,
    pub wrong_password_every: Duration,
    /// Register [`REGISTRAR_USERS`] with this registrar, refreshed each
    /// minute.
    pub registrar: Option<SocketAddr>,
    /// Leave a message this often.
    pub voicemail_every: Option<Duration>,
    /// Back up to this directory, on this cron schedule; and once at the
    /// start, so a short run sees one.
    pub backup: Option<(String, String)>,
    /// The address the stack reaches this process at, when its admin and
    /// events server are on a container network: the SNMP manager and the
    /// mail sink listen on every interface and are named by it.
    pub host: Option<std::net::IpAddr>,
    /// A video room that forwards, kept busy (D6b).
    pub video_room: Option<super::stage::VideoRoom>,
    /// A webinar with an audience that asks and chats (D6b).
    pub webinar: Option<super::stage::Webinar>,
}

/// What reached the sinks.
#[derive(Debug, Default, Clone, Serialize)]
pub struct ExtrasReport {
    pub settings_changed: u64,
    pub traps_received: u64,
    pub wrong_passwords_sent: u64,
    /// Wrong passwords that went unanswered: the source was blocked.
    pub wrong_passwords_unanswered: u64,
    pub registrar_registrations: u64,
    pub messages_left: u64,
    pub emails_received: u64,
    pub backups_succeeded: u64,
    pub backups_failed: u64,
    /// Stays in the video room, and the packets each was forwarded.
    pub video_joins: u64,
    pub video_packets_received: u64,
    /// Visits to the webinar, those that heard the stage, and what they
    /// asked and posted.
    pub attendees_joined: u64,
    pub attendees_heard_stage: u64,
    pub questions_asked: u64,
    pub chat_posted: u64,
    /// The first few things that went wrong, for the report: the test has
    /// no log of its own.
    pub errors: Vec<String>,
}

impl ExtrasReport {
    /// What the extra loads did not get, each a reason the run fails: a
    /// message never mailed, a backup that failed, a visit to the webinar
    /// that never heard its stage (D6c: three 24-hour runs passed while
    /// every message went unrecorded, as nothing judged the sinks).
    pub fn shortfalls(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.emails_received < self.messages_left {
            out.push(format!(
                "{} of {} messages mailed",
                self.emails_received, self.messages_left
            ));
        }
        if self.backups_failed > 0 {
            out.push(format!("{} backups failed", self.backups_failed));
        }
        if self.attendees_heard_stage < self.attendees_joined {
            out.push(format!(
                "{} of {} webinar visits heard the stage",
                self.attendees_heard_stage, self.attendees_joined
            ));
        }
        out
    }

    pub(crate) fn error(&mut self, what: String) {
        warn!(%what, "an extra load");
        if self.errors.len() < 20 {
            self.errors.push(what);
        }
    }
}

/// The extra loads, running.
pub struct Running {
    tasks: Vec<JoinHandle<ExtrasReport>>,
    manager: Option<StandInManager>,
    sink: Option<SmtpSink>,
    backup_destination: Option<String>,
}

fn note(counts: &ApiCounts, op: &str, result: Result<(u16, Value)>) -> Option<Value> {
    match result {
        Ok((code, body)) => {
            counts.record(op, code);
            if code >= 500 {
                warn!(op, code, %body, "the API failed");
            }
            (code < 300).then_some(body)
        }
        Err(e) => {
            counts.record(op, 0);
            warn!(op, error = %e, "the API did not answer");
            None
        }
    }
}

/// Wait `period`; false once `stop` is set.
async fn every(stop: &AtomicBool, period: Duration) -> bool {
    let step = Duration::from_millis(250);
    let mut waited = Duration::ZERO;
    while waited < period {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        tokio::time::sleep(step).await;
        waited += step;
    }
    !stop.load(Ordering::Relaxed)
}

/// Make what the loads need, then start them.
pub async fn start(
    extras: &Extras,
    admin: &Admin,
    tenant: &str,
    sip: SocketAddr,
    realm: &str,
    password: &str,
    counts: &Arc<ApiCounts>,
    stop: &Arc<AtomicBool>,
) -> Result<Running> {
    let mut tasks = Vec::new();
    let t = Some(tenant);
    let admin = Arc::new(Admin {
        base: admin.base.clone(),
        token: admin.token.clone(),
    });

    // A live setting, flipped.
    if let Some(period) = extras.setting_every {
        let (admin, counts, stop) = (admin.clone(), counts.clone(), stop.clone());
        tasks.push(tokio::spawn(async move {
            let mut report = ExtrasReport::default();
            let mut round = 0u64;
            while every(&stop, period).await {
                let body = json!({ "changes": [{
                    "layer": "platform", "key": LIVE_SETTING,
                    "value": format!("soak round {round}"),
                }]});
                if note(
                    &counts,
                    "change a live setting",
                    admin
                        .call("PUT", "/api/v1/system/settings", None, None, Some(&body))
                        .await,
                )
                .is_some()
                {
                    report.settings_changed += 1;
                }
                round += 1;
            }
            report
        }));
    }

    // An SNMP destination sent every call event, and its manager.
    let manager = if extras.snmp {
        let manager = StandInManager::start_on(extras.host, &[SNMP_COMMUNITY], Vec::new()).await;
        let body = json!({
            "name": "Soak NOC",
            "host": manager.addr().ip().to_string(),
            "port": manager.addr().port(),
            "version": "v2c",
            "community": SNMP_COMMUNITY,
            "notify": "trap",
            "filter": { "include": ["call.*", "registration.*"] },
        });
        admin
            .want(
                "POST",
                "/api/v1/system/snmp/destinations",
                None,
                Some(&body),
                &[201, 409],
            )
            .await
            .context("the soak's SNMP destination")?;
        Some(manager)
    } else {
        None
    };

    // Wrong passwords from sources of their own, under names that are
    // nobody's: the loads' own accounts and address stay untouched.
    for (n, source) in extras.wrong_passwords.iter().enumerate() {
        let phone = Phone::bound_to(
            &format!("{source}:0"),
            &format!("nosuch{n}"),
            "not-the-password",
            realm,
            sip,
        )
        .await
        .with_context(|| format!("a phone on {source}"))?;
        let (stop, period) = (stop.clone(), extras.wrong_password_every);
        tasks.push(tokio::spawn(async move {
            let mut report = ExtrasReport::default();
            while every(&stop, period).await {
                report.wrong_passwords_sent += 1;
                match tokio::time::timeout(Duration::from_secs(10), phone.register()).await {
                    Ok(Ok(code)) if code < 300 => {
                        report.error(format!("a wrong password was taken ({code})"))
                    }
                    Ok(Ok(_)) => {}
                    _ => report.wrong_passwords_unanswered += 1,
                }
            }
            report
        }));
    }

    // Phones that keep a registration with the standalone registrar.
    if let Some(registrar) = extras.registrar {
        for user in REGISTRAR_USERS {
            let phone = Phone::new(user, password, realm, registrar)
                .await
                .context("a registrar phone")?;
            let (counts, stop) = (counts.clone(), stop.clone());
            tasks.push(tokio::spawn(async move {
                let mut report = ExtrasReport::default();
                loop {
                    let code =
                        tokio::time::timeout(Duration::from_secs(10), phone.register_for(120))
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or(0);
                    counts.record("register with the registrar", code);
                    if code == 200 {
                        report.registrar_registrations += 1;
                    }
                    if !every(&stop, Duration::from_secs(60)).await {
                        break;
                    }
                }
                report
            }));
        }
    }

    // A mailbox that mails its messages to a sink and deletes them once
    // sent, and a caller leaving messages.
    let sink = if let Some(period) = extras.voicemail_every {
        let sink = SmtpSink::start_on(extras.host).await;
        admin
            .want(
                "PUT",
                "/api/v1/system/email/relay",
                None,
                Some(
                    &json!({ "host": sink.host(), "port": sink.port(), "security": "none",
                               "username": "", "password": "",
                               "from_address": "voicemail@soak.example" }),
                ),
                &[200],
            )
            .await
            .context("the platform's relay")?;
        let owner = admin
            .want(
                "GET",
                &format!("/api/v1/users/{MAILBOX_OWNER}"),
                t,
                None,
                &[200],
            )
            .await?;
        let owner_id = owner["id"].as_str().context("the owner's id")?;
        let made = admin
            .call(
                "POST",
                "/api/v1/voicemail/mailboxes",
                t,
                None,
                Some(&json!({ "tenant_id": tenant, "user_id": owner_id, "pin": "48291" })),
            )
            .await?;
        let mailbox = match made {
            (201, body) => body["id"].as_str().context("a mailbox id")?.to_string(),
            (code, body) => {
                // Made by an earlier run against the same database.
                let listed = admin
                    .want("GET", "/api/v1/voicemail/mailboxes", t, None, &[200])
                    .await?;
                let list = listed["data"].as_array().cloned().unwrap_or_default();
                list.iter()
                    .find(|m| m["user_id"] == owner_id)
                    .and_then(|m| m["id"].as_str())
                    .map(str::to_string)
                    .with_context(|| format!("a mailbox for {MAILBOX_OWNER}: {code} {body}"))?
            }
        };
        admin
            .want(
                "PUT",
                &format!("/api/v1/voicemail/mailboxes/{mailbox}"),
                t,
                Some(&json!({ "email_notification": true,
                               "email_address": "vmowner@soak.example",
                               "attach_audio": true, "delete_after_email": true })),
                &[200],
            )
            .await
            .context("the mailbox's email")?;
        let caller = Phone::new(MAILBOX_CALLER, password, realm, sip)
            .await
            .context("the mailbox's caller")?;
        let (counts, stop) = (counts.clone(), stop.clone());
        tasks.push(tokio::spawn(async move {
            let mut report = ExtrasReport::default();
            let target = MAILBOX_EXTENSION;
            while every(&stop, period).await {
                let left = async {
                    // Registered, as a phone placing calls is.
                    let code = caller.register_for(600).await?;
                    anyhow::ensure!(code == 200, "the caller's REGISTER: {code}");
                    let call = caller.call(target).await?;
                    // Spoken from the answer for twelve seconds, past the
                    // greeting and the beep: the stack's TTS server says
                    // the greeting in full, and a caller gone before the
                    // beep leaves nothing (D6c). Whether it was recorded
                    // is judged by its email.
                    call.answered(Duration::from_secs(40)).await?;
                    call.media().play_tone(440.0, 12_000);
                    tokio::time::sleep(Duration::from_millis(12_200)).await;
                    call.hangup().await
                };
                match tokio::time::timeout(Duration::from_secs(60), left).await {
                    Ok(Ok(code)) => {
                        counts.record("leave a message", code);
                        report.messages_left += u64::from(code == 200);
                    }
                    Ok(Err(e)) => {
                        report.error(format!("a message was not left: {e:#}"));
                        counts.record("leave a message", 0);
                    }
                    Err(_) => {
                        report.error("a message was not left within a minute".into());
                        counts.record("leave a message", 0);
                    }
                }
            }
            report
        }));
        Some(sink)
    } else {
        None
    };

    // Backups to a directory on a schedule, and one now.
    let backup_destination = if let Some((path, cron)) = &extras.backup {
        let made = admin
            .want(
                "POST",
                "/api/v1/system/backups/destinations",
                None,
                Some(&json!({
                    "name": "Soak",
                    "target": { "type": "directory", "path": path },
                    "keep": { "daily": 2, "weekly": 0, "monthly": 0 },
                    "schedule": { "cron": cron },
                    "enabled": true,
                })),
                &[201],
            )
            .await
            .context("the soak's backup destination")?;
        let id = made["id"].as_str().context("a destination id")?.to_string();
        note(
            counts,
            "back up now",
            admin
                .call(
                    "POST",
                    &format!("/api/v1/system/backups/destinations/{id}/run"),
                    None,
                    None,
                    None,
                )
                .await,
        );
        Some(id)
    } else {
        None
    };

    // The rooms with a stage (D6b).
    if let Some(room) = &extras.video_room {
        tasks.extend(
            super::stage::start_video_room(
                room, &admin, tenant, sip, realm, password, counts, stop,
            )
            .await?,
        );
    }
    if let Some(webinar) = &extras.webinar {
        tasks.extend(
            super::stage::start_webinar(
                webinar, &admin, tenant, sip, realm, password, counts, stop,
            )
            .await?,
        );
    }

    Ok(Running {
        tasks,
        manager,
        sink,
        backup_destination,
    })
}

impl Running {
    /// Wait for the loads to see `stop`, then count what arrived. Mail and
    /// traps still on their way are given `settle`.
    pub async fn finish(self, admin: &Admin, settle: Duration) -> ExtrasReport {
        let mut report = ExtrasReport::default();
        for task in self.tasks {
            if let Ok(r) = task.await {
                report.settings_changed += r.settings_changed;
                report.wrong_passwords_sent += r.wrong_passwords_sent;
                report.wrong_passwords_unanswered += r.wrong_passwords_unanswered;
                report.registrar_registrations += r.registrar_registrations;
                report.messages_left += r.messages_left;
                report.video_joins += r.video_joins;
                report.video_packets_received += r.video_packets_received;
                report.attendees_joined += r.attendees_joined;
                report.attendees_heard_stage += r.attendees_heard_stage;
                report.questions_asked += r.questions_asked;
                report.chat_posted += r.chat_posted;
                report.errors.extend(r.errors);
            }
        }
        let deadline = tokio::time::Instant::now() + settle;
        loop {
            let emails = self.sink.as_ref().map_or(0, |s| s.received().len() as u64);
            let mail_due = report.messages_left > 0 && emails < report.messages_left;
            let backups = match &self.backup_destination {
                Some(id) => backup_counts(admin, id).await,
                None => (0, 0, false),
            };
            report.emails_received = emails;
            report.backups_succeeded = backups.0;
            report.backups_failed = backups.1;
            if (!mail_due && !backups.2) || tokio::time::Instant::now() > deadline {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        report.traps_received = self.manager.as_ref().map_or(0, |m| m.taken().len() as u64);
        report
    }
}

/// A destination's runs: succeeded, failed, and whether one is still on
/// its way.
async fn backup_counts(admin: &Admin, destination: &str) -> (u64, u64, bool) {
    let Ok((200, runs)) = admin
        .call(
            "GET",
            &format!("/api/v1/system/backups/runs?destination_id={destination}&limit=200"),
            None,
            None,
            None,
        )
        .await
    else {
        return (0, 0, false);
    };
    let list = runs["data"]
        .as_array()
        .or_else(|| runs.as_array())
        .cloned()
        .unwrap_or_default();
    let mine = list
        .iter()
        .filter(|r| r["destination_id"] == destination && r["kind"] == "backup");
    let (mut ok, mut failed, mut pending) = (0, 0, false);
    for run in mine {
        match run["state"].as_str() {
            Some("succeeded") => ok += 1,
            Some("failed") => failed += 1,
            _ => pending = true,
        }
    }
    (ok, failed, pending)
}
