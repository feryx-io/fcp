//! Voicemail PIN policy (`docs/VOICEMAIL_PIN_AND_EMAIL.md` §2.1–2.2): how a
//! PIN may look, how many wrong PINs across calls lock a mailbox, and for how
//! long. A tenant's policy, else the platform's default.

use serde::{Deserialize, Serialize};

/// What a tenant (or the platform, by default) asks of a voicemail PIN.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct VoicemailPinPolicy {
    /// Wrong PINs, across calls, that lock the mailbox (3 to 50).
    #[serde(default = "default_max_failed_attempts")]
    pub max_failed_attempts: u32,
    /// How long a lock lasts: 0 until someone unlocks it, else 60 to 604800
    /// seconds.
    #[serde(default = "default_lockout_secs")]
    pub lockout_secs: u64,
    /// The shortest PIN (4 to 12 digits).
    #[serde(default = "default_min_length")]
    pub min_length: u32,
    /// The longest PIN (`min_length` to 16 digits).
    #[serde(default = "default_max_length")]
    pub max_length: u32,
    /// Refuse repeats, runs, repeated groups and the most guessed PINs.
    #[serde(default = "default_true")]
    pub reject_trivial: bool,
    /// Refuse the mailbox's own extension, or its reverse.
    #[serde(default = "default_true")]
    pub reject_extension: bool,
    /// Tries in one call before it is hung up (1 to 10).
    #[serde(default = "default_attempts_per_call")]
    pub attempts_per_call: u32,
}

fn default_max_failed_attempts() -> u32 {
    6
}
fn default_lockout_secs() -> u64 {
    1800
}
fn default_min_length() -> u32 {
    4
}
fn default_max_length() -> u32 {
    10
}
fn default_true() -> bool {
    true
}
fn default_attempts_per_call() -> u32 {
    3
}

impl Default for VoicemailPinPolicy {
    fn default() -> Self {
        Self {
            max_failed_attempts: default_max_failed_attempts(),
            lockout_secs: default_lockout_secs(),
            min_length: default_min_length(),
            max_length: default_max_length(),
            reject_trivial: true,
            reject_extension: true,
            attempts_per_call: default_attempts_per_call(),
        }
    }
}

/// The longest PIN any policy allows.
pub const MAX_PIN_DIGITS: u32 = 16;

impl VoicemailPinPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if !(3..=50).contains(&self.max_failed_attempts) {
            return Err("max_failed_attempts is 3 to 50".into());
        }
        if self.lockout_secs != 0 && !(60..=604_800).contains(&self.lockout_secs) {
            return Err("lockout_secs is 0 (until unlocked) or 60 to 604800 (a week)".into());
        }
        if !(4..=12).contains(&self.min_length) {
            return Err("min_length is 4 to 12".into());
        }
        if !(self.min_length..=MAX_PIN_DIGITS).contains(&self.max_length) {
            return Err(format!(
                "max_length is min_length ({}) to {MAX_PIN_DIGITS}",
                self.min_length
            ));
        }
        if !(1..=10).contains(&self.attempts_per_call) {
            return Err("attempts_per_call is 1 to 10".into());
        }
        Ok(())
    }

    /// Whether `pin` may be set for a mailbox at `extension`: the rule it
    /// breaks, if any.
    pub fn check(&self, pin: &str, extension: Option<&str>) -> Result<(), PinRule> {
        if pin.is_empty() || !pin.bytes().all(|b| b.is_ascii_digit()) {
            return Err(PinRule::Digits);
        }
        let len = pin.len() as u32;
        if len < self.min_length {
            return Err(PinRule::TooShort(self.min_length));
        }
        if len > self.max_length {
            return Err(PinRule::TooLong(self.max_length));
        }
        if self.reject_extension {
            if let Some(ext) = extension.map(str::trim).filter(|e| !e.is_empty()) {
                let reversed: String = ext.chars().rev().collect();
                if pin == ext || pin == reversed {
                    return Err(PinRule::Extension);
                }
            }
        }
        if self.reject_trivial && is_trivial(pin) {
            return Err(PinRule::Trivial);
        }
        Ok(())
    }
}

/// A mailbox's wrong PINs across calls, and its lock.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PinLock {
    pub failed_attempts: u32,
    /// Locked; with no `locked_until`, until someone unlocks it.
    pub locked: bool,
    pub locked_at: Option<std::time::SystemTime>,
    pub locked_until: Option<std::time::SystemTime>,
    /// The number that made the last wrong try.
    pub last_caller: Option<String>,
}

impl PinLock {
    /// Locked at `now`.
    pub fn is_locked(&self, now: std::time::SystemTime) -> bool {
        self.locked && self.locked_until.is_none_or(|until| now < until)
    }
}

/// Why a PIN may not be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinRule {
    Digits,
    TooShort(u32),
    TooLong(u32),
    Extension,
    Trivial,
}

impl PinRule {
    /// What a caller choosing a PIN at the phone is told: the system
    /// prompt's name and the words spoken when it has no recording.
    pub fn prompt(&self) -> (&'static str, String) {
        match self {
            Self::Digits | Self::TooShort(_) => (
                "vm_pin_too_short",
                match self {
                    Self::TooShort(n) => format!("That pin is too short. Use at least {n} digits."),
                    _ => "That pin is too short.".to_string(),
                },
            ),
            Self::TooLong(n) => (
                "vm_pin_too_long",
                format!("That pin is too long. Use at most {n} digits."),
            ),
            Self::Extension => (
                "vm_pin_is_extension",
                "A pin cannot be your extension.".to_string(),
            ),
            Self::Trivial => (
                "vm_pin_too_easy",
                "That pin is too easy to guess. Avoid repeated digits, runs like 1 2 3 4, \
                 and repeated groups."
                    .to_string(),
            ),
        }
    }
}

impl std::fmt::Display for PinRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Digits => write!(f, "a PIN is digits only"),
            Self::TooShort(n) => write!(f, "a PIN is at least {n} digits"),
            Self::TooLong(n) => write!(f, "a PIN is at most {n} digits"),
            Self::Extension => write!(f, "a PIN cannot be the mailbox's extension"),
            Self::Trivial => write!(
                f,
                "a PIN cannot be easy to guess (a repeat like 1111, a run like 1234, a repeated group like 1212, or a common PIN or year)"
            ),
        }
    }
}

/// PINs guessed first, beyond repeats, runs and repeated groups.
const COMMON: &[&str] = &[
    "2580", "0852", "1004", "6969", "1010", "2000", "1122", "1313", "4321",
];

/// A repeat (`0000`), a run up or down by one with wrap (`1234`, `8901`,
/// `9876`), a repeated group (`1212`, `123123`), a four-digit year from 1950
/// to 2010, or a common PIN.
pub fn is_trivial(pin: &str) -> bool {
    let d: Vec<u8> = pin.bytes().map(|b| b - b'0').collect();
    if d.len() < 2 {
        return true;
    }
    if d.iter().all(|&x| x == d[0]) {
        return true;
    }
    let run = |step: u8| d.windows(2).all(|w| w[1] == (w[0] + step) % 10);
    if run(1) || run(9) {
        return true;
    }
    for group in 2..=d.len() / 2 {
        if d.len().is_multiple_of(group) && d.chunks(group).all(|c| c == &d[..group]) {
            return true;
        }
    }
    if d.len() == 4 {
        if let Ok(year) = pin.parse::<u32>() {
            if (1950..=2010).contains(&year) {
                return true;
            }
        }
    }
    COMMON.contains(&pin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trivial_pins_are_known() {
        for pin in [
            "0000", "111111", "1234", "98765", "8901", "1212", "123123", "1987", "2580", "4321",
        ] {
            assert!(is_trivial(pin), "{pin}");
        }
        for pin in ["4829", "73915", "2468", "1357", "5039", "202611"] {
            assert!(!is_trivial(pin), "{pin}");
        }
    }

    #[test]
    fn the_policy_says_which_rule_a_pin_breaks() {
        let p = VoicemailPinPolicy::default();
        assert_eq!(p.check("48a9", None), Err(PinRule::Digits));
        assert_eq!(p.check("482", None), Err(PinRule::TooShort(4)));
        assert_eq!(p.check("48291736452", None), Err(PinRule::TooLong(10)));
        assert_eq!(p.check("1004", Some("1004")), Err(PinRule::Extension));
        assert_eq!(p.check("4001", Some("1004")), Err(PinRule::Extension));
        assert_eq!(p.check("1234", Some("2000")), Err(PinRule::Trivial));
        assert_eq!(p.check("4829", Some("1004")), Ok(()));
        // A lenient tenant may allow what the default refuses.
        let lenient = VoicemailPinPolicy {
            reject_trivial: false,
            reject_extension: false,
            ..Default::default()
        };
        assert_eq!(lenient.check("1234", Some("1234")), Ok(()));
    }

    #[test]
    fn a_policy_out_of_range_is_refused() {
        let ok = VoicemailPinPolicy::default();
        assert!(ok.validate().is_ok());
        for bad in [
            VoicemailPinPolicy {
                max_failed_attempts: 2,
                ..ok.clone()
            },
            VoicemailPinPolicy {
                lockout_secs: 30,
                ..ok.clone()
            },
            VoicemailPinPolicy {
                min_length: 3,
                ..ok.clone()
            },
            VoicemailPinPolicy {
                min_length: 8,
                max_length: 6,
                ..ok.clone()
            },
            VoicemailPinPolicy {
                max_length: 17,
                ..ok.clone()
            },
            VoicemailPinPolicy {
                attempts_per_call: 0,
                ..ok.clone()
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(VoicemailPinPolicy {
            lockout_secs: 0,
            ..ok
        }
        .validate()
        .is_ok());
    }
}
