//! The soak's rooms with a stage (`docs/DEEP_TESTING_2.md` D6b): a video
//! room that forwards each person's own stream, and a webinar with an
//! audience that asks questions and chats.
//!
//! Each person joins, stays a while and leaves, over and over, staggered
//! so the room is never empty and never all new. What they see and hear is
//! checked as they go: a viewer that is forwarded no video, or an attendee
//! that does not hear the stage, is an error in the report.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use fcp_testkit::video::{VideoCodec, VideoMode};
use fcp_testkit::{Phone, PhoneEvent};
use serde_json::json;
use tokio::task::JoinHandle;

use super::admin::{Admin, ApiCounts};
use super::extras::ExtrasReport;

/// The people in the video room: `vid1…`.
pub const VIDEO_PREFIX: &str = "vid";
/// The webinar's host, and its attendees `wbatt1…`.
pub const WEBINAR_HOST: &str = "wbhost";
pub const ATTENDEE_PREFIX: &str = "wbatt";
const HOST_PIN: &str = "9999";
/// The tone the host plays and the audience listens for.
const STAGE_TONE: u32 = 440;

/// A video room that forwards (`video_mode = auto`).
#[derive(Debug, Clone)]
pub struct VideoRoom {
    pub number: String,
    pub people: u32,
    /// How long each stays before leaving and joining again.
    pub stay: Duration,
}

/// A webinar: a host on the stage for the whole run, and attendees.
#[derive(Debug, Clone)]
pub struct Webinar {
    pub number: String,
    pub attendees: u32,
    pub stay: Duration,
}

/// Wait `period`; false once `stop` is set.
async fn wait(stop: &AtomicBool, period: Duration) -> bool {
    let step = Duration::from_millis(100);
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

async fn dtmf(call: &fcp_testkit::Call, digits: &str) {
    for d in digits.chars() {
        call.media().send_dtmf(d);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Make the video room's meeting, then start its people.
pub async fn start_video_room(
    room: &VideoRoom,
    admin: &Admin,
    tenant: &str,
    sip: SocketAddr,
    realm: &str,
    password: &str,
    counts: &Arc<ApiCounts>,
    stop: &Arc<AtomicBool>,
) -> Result<Vec<JoinHandle<ExtrasReport>>> {
    admin
        .want(
            "POST",
            "/api/v1/conferences/meetings",
            Some(tenant),
            Some(&json!({
                "room_number": room.number,
                "name": format!("Soak video {}", room.number),
                "video_enabled": true,
                "video_codecs": ["VP8"],
                "video_mode": "auto",
            })),
            &[201, 409],
        )
        .await
        .context("the video room")?;
    let mut tasks = Vec::new();
    for i in 1..=room.people {
        let phone = Phone::new(&format!("{VIDEO_PREFIX}{i}"), password, realm, sip)
            .await
            .context("a video room phone")?;
        phone.enable_video(VideoMode::Plain);
        phone.set_video_codec(VideoCodec::Vp8);
        let (counts, stop, room) = (counts.clone(), stop.clone(), room.clone());
        // Staggered: one joins every stay / people.
        let offset = room.stay * (i - 1) / room.people.max(1);
        tasks.push(tokio::spawn(async move {
            let mut report = ExtrasReport::default();
            if !wait(&stop, offset).await {
                return report;
            }
            while !stop.load(Ordering::Relaxed) {
                match video_visit(&phone, &room, &stop).await {
                    Ok(received) => {
                        counts.record("join the video room", 200);
                        report.video_joins += 1;
                        report.video_packets_received += received;
                    }
                    Err(e) => {
                        counts.record("join the video room", 0);
                        report.error(format!("{} in the video room: {e:#}", phone.username));
                        // Not straight back in: a broken room is not hammered.
                        if !wait(&stop, Duration::from_secs(5)).await {
                            break;
                        }
                    }
                }
            }
            report
        }));
    }
    Ok(tasks)
}

/// One stay in the video room, sending fifteen frames a second; what it
/// was forwarded.
async fn video_visit(phone: &Phone, room: &VideoRoom, stop: &AtomicBool) -> Result<u64> {
    let code = phone.register_for(600).await?;
    anyhow::ensure!(code == 200, "REGISTER: {code}");
    let call = phone
        .call_with_headers(&room.number, &[("Recv-Info", "fcp-content, fcp-view")])
        .await?;
    call.answered(Duration::from_secs(20)).await?;
    let video = call.video().context("the room answered without video")?;
    let before = video.received();
    let until = tokio::time::Instant::now() + room.stay;
    while tokio::time::Instant::now() < until && !stop.load(Ordering::Relaxed) {
        video.send_frames(1, 30).await?;
        tokio::time::sleep(Duration::from_millis(66)).await;
    }
    let received = video.received() - before;
    let stayed_long_enough = room.stay >= Duration::from_secs(5);
    call.hangup().await?;
    // Alone in the room for a moment is no fault; a whole stay with
    // others in it and nothing forwarded is.
    anyhow::ensure!(
        received > 0 || !stayed_long_enough || room.people < 2,
        "forwarded no video in {:?}",
        room.stay
    );
    Ok(received)
}

/// Make the webinar's meeting, put its host on the stage and take it
/// live, then start the audience.
pub async fn start_webinar(
    webinar: &Webinar,
    admin: &Admin,
    tenant: &str,
    sip: SocketAddr,
    realm: &str,
    password: &str,
    counts: &Arc<ApiCounts>,
    stop: &Arc<AtomicBool>,
) -> Result<Vec<JoinHandle<ExtrasReport>>> {
    admin
        .want(
            "POST",
            "/api/v1/conferences/meetings",
            Some(tenant),
            Some(&json!({
                "room_number": webinar.number,
                "name": format!("Soak webinar {}", webinar.number),
                "kind": "webinar",
                "host_pin": HOST_PIN,
                "qa": "open",
                "chat": "everyone",
            })),
            &[201, 409],
        )
        .await
        .context("the webinar")?;
    let infos = format!(
        "{}, {}",
        fcp_core::QA_INFO_PACKAGE,
        fcp_core::CHAT_INFO_PACKAGE
    );
    let mut tasks = Vec::new();

    // The host: on the stage for the whole run, live by *95, playing the
    // tone the audience listens for.
    let host = Phone::new(WEBINAR_HOST, password, realm, sip)
        .await
        .context("the webinar's host")?;
    let code = host.register_for(3600).await?;
    anyhow::ensure!(code == 200, "the host's REGISTER: {code}");
    let host_call = host
        .call_with_headers(&webinar.number, &[("Recv-Info", infos.as_str())])
        .await?;
    host_call
        .answered(Duration::from_secs(20))
        .await
        .context("the host was not admitted")?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    dtmf(&host_call, &format!("{HOST_PIN}#")).await;
    // Live before anyone comes: an attendee before then waits in the
    // lobby, and on a slow machine past the time it listens for the stage
    // (CI, #634). The room tells the host by `fcp-qa` when it is live.
    let mut live = false;
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        dtmf(&host_call, "*95").await;
        if told_live(&host, host_call.call_id(), Duration::from_secs(10)).await {
            live = true;
            break;
        }
    }
    anyhow::ensure!(live, "the webinar was not taken live by *95");
    {
        let stop = stop.clone();
        tasks.push(tokio::spawn(async move {
            let mut report = ExtrasReport::default();
            while wait(&stop, Duration::from_secs(2)).await {
                host_call.media().play_tone(STAGE_TONE as f32, 1000);
            }
            if let Err(e) = host_call.hangup().await {
                report.error(format!("the host's hangup: {e:#}"));
            }
            report
        }));
    }

    for i in 1..=webinar.attendees {
        let phone = Phone::new(&format!("{ATTENDEE_PREFIX}{i}"), password, realm, sip)
            .await
            .context("an attendee")?;
        let (counts, stop, webinar, infos) =
            (counts.clone(), stop.clone(), webinar.clone(), infos.clone());
        let offset = webinar.stay * (i - 1) / webinar.attendees.max(1);
        tasks.push(tokio::spawn(async move {
            let mut report = ExtrasReport::default();
            if !wait(&stop, offset + Duration::from_secs(2)).await {
                return report;
            }
            let mut visit = 0u64;
            while !stop.load(Ordering::Relaxed) {
                visit += 1;
                if let Err(e) =
                    attend(&phone, &webinar, &infos, visit, &counts, &stop, &mut report).await
                {
                    counts.record("attend the webinar", 0);
                    report.error(format!("{} at the webinar: {e:#}", phone.username));
                    if !wait(&stop, Duration::from_secs(5)).await {
                        break;
                    }
                }
            }
            report
        }));
    }
    Ok(tasks)
}

/// Whether `phone` is told within `within`, in `call_id`, that the
/// webinar is live.
async fn told_live(phone: &Phone, call_id: &str, within: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            return false;
        }
        let told = phone
            .expect(left, |e| {
                matches!(e, PhoneEvent::Info { call_id: c, package: Some(p), .. }
                    if c == call_id && p == fcp_core::QA_INFO_PACKAGE)
            })
            .await;
        let Some(PhoneEvent::Info { body, .. }) = told else {
            return false;
        };
        if let Ok(fcp_core::qa::QaMessage::Webinar { phase, .. }) =
            fcp_core::qa::QaMessage::parse(body.as_bytes())
        {
            if phase == fcp_core::webinar::WebinarPhase::Live {
                return true;
            }
        }
    }
}

/// One visit to the webinar: in with `#`, the stage heard, a question
/// asked and a chat message posted, a stay, out.
async fn attend(
    phone: &Phone,
    webinar: &Webinar,
    infos: &str,
    visit: u64,
    counts: &ApiCounts,
    stop: &AtomicBool,
    report: &mut ExtrasReport,
) -> Result<()> {
    let code = phone.register_for(600).await?;
    anyhow::ensure!(code == 200, "REGISTER: {code}");
    let call = phone
        .call_with_headers(&webinar.number, &[("Recv-Info", infos)])
        .await?;
    call.answered(Duration::from_secs(20)).await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    dtmf(&call, "#").await;

    // Listened for in slices, so that the run's end is seen: at the stop
    // the host leaves and the sitting ends, and a visit that came in
    // just then waits in a new sitting's lobby with nothing to hear. It
    // is not counted (CI, #634: a visit 50 ms after the stage left).
    let joined = std::time::Instant::now();
    let mut heard = false;
    while joined.elapsed() < Duration::from_secs(12) {
        if call.media().heard(STAGE_TONE, Duration::from_secs(1)).await {
            heard = true;
            break;
        }
        if stop.load(Ordering::Relaxed) {
            call.hangup().await?;
            return Ok(());
        }
    }
    counts.record("attend the webinar", 200);
    report.attendees_joined += 1;
    if heard {
        report.attendees_heard_stage += 1;
    } else {
        // Say whether it came late or never, and whether anything at all
        // was arriving.
        let late = call
            .media()
            .heard(STAGE_TONE, Duration::from_secs(30))
            .await;
        report.error(format!(
            "{} (visit {visit}) did not hear the stage within 12 s: {} ({} packets received)",
            phone.username,
            if late {
                format!("heard it {} s after joining", joined.elapsed().as_secs())
            } else {
                "not in 42 s".to_string()
            },
            call.media().packets_received(),
        ));
    }

    let ask = json!({ "op": "ask", "text": format!("{} asks, visit {visit}", phone.username) });
    let code = info(
        &call,
        fcp_core::QA_INFO_PACKAGE,
        fcp_core::QA_INFO_TYPE,
        &ask,
    )
    .await;
    counts.record("ask a question", code);
    if code == 200 {
        report.questions_asked += 1;
    } else {
        report.error(format!("{}'s question: {code}", phone.username));
    }
    let post = json!({ "op": "post", "text": format!("hello from {}", phone.username) });
    let code = info(
        &call,
        fcp_core::CHAT_INFO_PACKAGE,
        fcp_core::CHAT_INFO_TYPE,
        &post,
    )
    .await;
    counts.record("post to chat", code);
    if code == 200 {
        report.chat_posted += 1;
    } else {
        report.error(format!("{}'s chat: {code}", phone.username));
    }

    let until = tokio::time::Instant::now() + webinar.stay;
    while tokio::time::Instant::now() < until && wait(stop, Duration::from_millis(500)).await {}
    call.hangup().await?;
    Ok(())
}

async fn info(
    call: &fcp_testkit::Call,
    package: &str,
    kind: &str,
    body: &serde_json::Value,
) -> u16 {
    call.send_in_call(
        sip_core::Method::Info,
        &[("Info-Package", package), ("Content-Type", kind)],
        body.to_string().as_bytes(),
    )
    .await
    .unwrap_or(0)
}
