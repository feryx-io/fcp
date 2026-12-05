//! The configuration, declared in `fcp-settings` with every setting's marks
//! (`docs/CONFIGURATION_IN_DATABASE.md` §2.1, `docs/SETTINGS.md`).
//!
//! The checks that need the media stack — where video runs, what a room is
//! recorded to — stay here, run before the rest.

use anyhow::Result;

pub use fcp_settings::conference::*;

/// Validate configuration for logical consistency: the video device and the
/// recording's format, codec, size and bitrate here, then everything else
/// ([`fcp_settings::conference::validate_config`]). Called at startup to
/// fail fast on misconfigured values.
pub fn validate_config(config: &ConferenceServerConfig) -> Result<()> {
    // Where video runs.
    match forge_video::frame::MediaDevice::parse(&config.conference.video_device) {
        Some(forge_video::frame::MediaDevice::Host) => {}
        Some(forge_video::frame::MediaDevice::Gpu { backend, .. })
            if ["cuda", "vaapi", "qsv"].contains(&backend.as_str()) => {}
        _ => anyhow::bail!(
            "conference.video_device '{}' is not `host` or a device like `cuda:0`",
            config.conference.video_device
        ),
    }
    // What a room is recorded to.
    let Some(choice) = crate::recording::FormatChoice::parse(&config.conference.recording_format)
    else {
        anyhow::bail!(
            "conference.recording_format '{}' is not one of auto, wav, webm, mp4",
            config.conference.recording_format
        );
    };
    let codec = crate::recording::parse_video_codec(&config.conference.recording_video_codec);
    match codec {
        Ok(None) => {}
        Ok(Some(codec)) => {
            if let Some(container) = choice.container() {
                if !crate::recording::container_carries(container, codec) {
                    anyhow::bail!(
                        "conference.recording_video_codec '{}' is not a codec {} carries ({})",
                        config.conference.recording_video_codec,
                        container.as_str(),
                        crate::recording::codecs_of(container)
                            .iter()
                            .map(|c| crate::recording::codec_config_name(*c))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
            }
        }
        Err(other) => anyhow::bail!(
            "conference.recording_video_codec '{other}' is not one of auto, h264, hevc, av1, vp8, vp9"
        ),
    }
    if let Some(res) = &config.conference.recording_resolution {
        if forge_video::frame::Resolution::parse(res).is_none() {
            anyhow::bail!(
                "conference.recording_resolution '{res}' is not a size like 720p or 1280x720"
            );
        }
    }
    if config.conference.recording_audio_bitrate < 6_000
        || config.conference.recording_audio_bitrate > 510_000
    {
        anyhow::bail!(
            "conference.recording_audio_bitrate must be between 6000 and 510000 bits per second"
        );
    }

    fcp_settings::conference::validate_config(config)
}
