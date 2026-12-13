//! The spoken feedback a participant hears after a keypad command ("muted",
//! "unmuted", "locked", "unlocked", "the conference is ending"), at the
//! rate of the room they are in: rooms made after a change of
//! `conference.sample_rate` mix at the new rate while the rooms open keep
//! theirs (`docs/LIVE_SETTINGS.md` L5), so each rate is loaded once, when
//! first wanted.

use dashmap::DashMap;
use std::sync::Arc;

/// One clip's PCM at one rate.
pub type Clip = Option<Arc<Vec<i16>>>;

/// The five clips at one rate.
#[derive(Clone, Default)]
pub struct FeedbackSet {
    pub muted: Clip,
    pub unmuted: Clip,
    pub locked: Clip,
    pub unlocked: Clip,
    pub ending: Clip,
}

/// The clips' files, and what each was loaded as, by rate.
#[derive(Default)]
pub struct FeedbackClips {
    muted: Option<String>,
    unmuted: Option<String>,
    locked: Option<String>,
    unlocked: Option<String>,
    ending: Option<String>,
    by_rate: DashMap<u32, FeedbackSet>,
}

impl FeedbackClips {
    /// Name a clip's file by its prompt's name (`conf_muted`, …). Other
    /// names are ignored.
    pub fn set_path(&mut self, prompt: &str, path: String) {
        let slot = match prompt {
            "conf_muted" => &mut self.muted,
            "conf_unmuted" => &mut self.unmuted,
            "conf_locked" => &mut self.locked,
            "conf_unlocked" => &mut self.unlocked,
            "conf_ending" => &mut self.ending,
            _ => return,
        };
        *slot = Some(path);
        self.by_rate.clear();
    }

    /// The clips at `rate`, loaded and kept the first time that rate is
    /// asked for. A file that cannot be read is no clip.
    pub fn at(&self, rate: u32) -> FeedbackSet {
        if let Some(set) = self.by_rate.get(&rate) {
            return set.clone();
        }
        let player = forge_conference::AudioFeedbackPlayer::new(rate);
        let load = |path: &Option<String>| -> Clip {
            path.as_ref()
                .and_then(|p| player.load_audio_file(p))
                .map(Arc::new)
        };
        let set = FeedbackSet {
            muted: load(&self.muted),
            unmuted: load(&self.unmuted),
            locked: load(&self.locked),
            unlocked: load(&self.unlocked),
            ending: load(&self.ending),
        };
        self.by_rate.insert(rate, set.clone());
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(path: &std::path::Path, rate: u32, samples: usize) {
        let mut w = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..samples {
            w.write_sample(((i % 50) as i16) * 100).unwrap();
        }
        w.finalize().unwrap();
    }

    #[test]
    fn each_rate_gets_the_clip_at_its_own_rate() {
        let dir = std::env::temp_dir().join(format!("fcp-feedback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("muted.wav");
        tone(&path, 8000, 8000); // one second
        let mut clips = FeedbackClips::default();
        clips.set_path("conf_muted", path.display().to_string());
        clips.set_path("conf_other", "ignored".into());
        let at8 = clips.at(8000).muted.expect("loaded at 8 kHz");
        let at16 = clips.at(16000).muted.expect("loaded at 16 kHz");
        assert!((at8.len() as i64 - 8000).abs() < 50, "{}", at8.len());
        assert!((at16.len() as i64 - 16000).abs() < 100, "{}", at16.len());
        assert!(clips.at(8000).unmuted.is_none(), "an unnamed clip is none");
        assert!(
            Arc::ptr_eq(&at8, &clips.at(8000).muted.unwrap()),
            "kept per rate"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
