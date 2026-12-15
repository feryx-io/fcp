//! A notification's varbinds, laid out as the catalog says
//! (`docs/SNMP.md` §2.3): the objects every trap carries, an alarm's, then
//! the trap's own.

use std::time::SystemTime;

use crate::catalog::{self, Severity, Trap, COMMON_OBJECTS, GENERIC_OBJECTS};
use crate::message::{Value, Varbind};
use crate::sender::Notification;

/// Where a trap comes from: the node it is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    pub node_id: String,
    pub service_kind: String,
    pub host: String,
    pub region: String,
    pub site_id: String,
}

/// An alarm's part: its severity, its instance and its cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlarmPart {
    pub severity: Severity,
    /// `<trap>/<what>`: a raise and its clear name the same instance.
    pub alarm_id: String,
    pub cause: String,
}

/// What one notification says, before it is laid out.
#[derive(Debug, Clone)]
pub struct Content<'a> {
    pub origin: &'a Origin,
    pub seq: u32,
    pub at: SystemTime,
    pub tenant_id: Option<String>,
    pub text: String,
    /// An alarm's part; required for a raise or clear.
    pub alarm: Option<AlarmPart>,
    /// The trap's own objects, by name; any it carries and are not given
    /// are sent empty (zero for a number).
    pub own: Vec<(&'static str, Value)>,
}

/// RFC 2579's DateAndTime in UTC: year, month, day, hour, minutes,
/// seconds, deci-seconds, then `+0:0`.
pub fn date_and_time(at: SystemTime) -> Vec<u8> {
    let secs = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let whole = secs.floor() as i64;
    let deci = (((secs - whole as f64) * 10.0).floor() as u8).min(9);
    let days = whole.div_euclid(86_400);
    let rem = whole.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let year = u16::try_from(y.clamp(0, 65_535)).unwrap_or(0);
    vec![
        (year >> 8) as u8,
        year as u8,
        m,
        d,
        (rem / 3600) as u8,
        (rem % 3600 / 60) as u8,
        (rem % 60) as u8,
        deci,
        b'+',
        0,
        0,
    ]
}

/// Howard Hinnant's days-from-civil, reversed.
fn civil_from_days(z: i64) -> (i64, u8, u8) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Text cut to `max` bytes on a character boundary.
pub fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

fn empty_for(name: &str) -> Value {
    match catalog::object(name).map(|o| o.syntax) {
        Some(catalog::Syntax::Unsigned32) => Value::Gauge32(0),
        Some(catalog::Syntax::Counter64) => Value::Counter64(0),
        Some(catalog::Syntax::Severity) => Value::Integer(Severity::Indeterminate as i64),
        _ => Value::OctetString(Vec::new()),
    }
}

fn common(content: &Content<'_>) -> Vec<(&'static str, Value)> {
    let o = content.origin;
    vec![
        ("fcpTrapSeq", Value::Gauge32(content.seq)),
        ("fcpTrapTime", Value::OctetString(date_and_time(content.at))),
        ("fcpNodeId", Value::text(cut(&o.node_id, 255))),
        ("fcpServiceKind", Value::text(cut(&o.service_kind, 255))),
        ("fcpHost", Value::text(cut(&o.host, 255))),
        ("fcpRegion", Value::text(cut(&o.region, 255))),
        ("fcpSiteId", Value::text(cut(&o.site_id, 255))),
        (
            "fcpTenantId",
            Value::text(cut(content.tenant_id.as_deref().unwrap_or(""), 255)),
        ),
        ("fcpText", Value::text(cut(&content.text, 255))),
    ]
}

fn lay_out(names: &[&'static str], given: Vec<(&'static str, Value)>) -> Vec<Varbind> {
    names
        .iter()
        .map(|name| {
            let value = given
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| empty_for(name));
            Varbind {
                oid: catalog::object_oid(name).expect("an object in the catalog"),
                value,
            }
        })
        .collect()
}

/// The notification for `trap`, its objects in the catalog's order.
pub fn typed(trap: &Trap, content: Content<'_>) -> Notification {
    let mut given = common(&content);
    if trap.is_alarm() {
        let alarm = content.alarm.clone().unwrap_or(AlarmPart {
            severity: trap.severity,
            alarm_id: trap.name.to_string(),
            cause: trap.cause.to_string(),
        });
        given.push(("fcpSeverity", Value::Integer(alarm.severity as i64)));
        given.push(("fcpAlarmId", Value::text(cut(&alarm.alarm_id, 255))));
        given.push(("fcpProbableCause", Value::text(cut(&alarm.cause, 255))));
    }
    let own: Vec<(&'static str, Value)> = content
        .own
        .into_iter()
        .map(|(n, v)| match v {
            Value::OctetString(b) if b.len() > 255 => {
                (n, Value::text(cut(&String::from_utf8_lossy(&b), 255)))
            }
            v => (n, v),
        })
        .collect();
    given.extend(own);
    Notification {
        trap_oid: trap.oid(),
        varbinds: lay_out(&trap.all_objects(), given),
    }
}

/// The generic notification for an event.
pub fn generic(
    content: Content<'_>,
    severity: Severity,
    event_type: &str,
    event_id: &str,
    details_json: &str,
) -> Notification {
    let mut given = common(&content);
    given.push(("fcpSeverity", Value::Integer(severity as i64)));
    given.push(("fcpEventType", Value::text(cut(event_type, 255))));
    given.push(("fcpEventId", Value::text(cut(event_id, 255))));
    given.push((
        "fcpEventDetails",
        Value::text(cut(details_json, catalog::DETAILS_MAX)),
    ));
    let mut names: Vec<&'static str> = COMMON_OBJECTS.to_vec();
    names.extend_from_slice(GENERIC_OBJECTS);
    Notification {
        trap_oid: catalog::generic_oid(),
        varbinds: lay_out(&names, given),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn date_and_time_is_utc_with_deciseconds() {
        // 2026-12-15T12:34:56.7Z
        let at = SystemTime::UNIX_EPOCH + Duration::from_millis(1_797_338_096_700);
        assert_eq!(
            date_and_time(at),
            vec![0x07, 0xEA, 12, 15, 12, 34, 56, 7, b'+', 0, 0]
        );
        let leap = SystemTime::UNIX_EPOCH + Duration::from_secs(951_782_400); // 2000-02-29
        assert_eq!(&date_and_time(leap)[..4], &[0x07, 0xD0, 2, 29]);
    }

    #[test]
    fn a_typed_alarm_carries_every_object_in_order() {
        let origin = Origin {
            node_id: "cm-1".into(),
            service_kind: "call-manager".into(),
            ..Default::default()
        };
        let trap = catalog::trap("fcpTrunkDown").unwrap();
        let n = typed(
            trap,
            Content {
                origin: &origin,
                seq: 7,
                at: SystemTime::now(),
                tenant_id: None,
                text: "Trunk t-1 is down".into(),
                alarm: None,
                own: vec![("fcpTrunkName", Value::text("carrier"))],
            },
        );
        let names: Vec<_> = trap.all_objects();
        assert_eq!(n.varbinds.len(), names.len());
        for (v, name) in n.varbinds.iter().zip(&names) {
            assert_eq!(v.oid, catalog::object_oid(name).unwrap());
        }
        let at = |name: &str| {
            n.varbinds
                .iter()
                .find(|v| v.oid == catalog::object_oid(name).unwrap())
                .unwrap()
                .value
                .clone()
        };
        assert_eq!(at("fcpSeverity"), Value::Integer(4));
        assert_eq!(at("fcpAlarmId"), Value::text("fcpTrunkDown"));
        assert_eq!(at("fcpTrunkName"), Value::text("carrier"));
        assert_eq!(at("fcpTrunkId"), Value::text(""));
        assert_eq!(at("fcpTrapSeq"), Value::Gauge32(7));
    }

    #[test]
    fn text_is_cut_on_a_character() {
        assert_eq!(cut("héllo", 2), "h");
        assert_eq!(cut("abc", 10), "abc");
    }
}
