//! Max-Forwards across the B2BUA (RFC 3261 §8.1.1.6, §16.6 step 3).
//!
//! A B2BUA starts a new request on each leg, so nothing counts hops for it:
//! every B-leg used to leave with `Max-Forwards: 70` whatever the A-leg
//! arrived with, and a routing loop between nodes (a call manager sending
//! to the SBC that sends it back) never ended. Each B-leg now carries one
//! fewer than its A-leg had, never more than `[b2bua] max_forwards`, and an
//! INVITE that arrives with none left is answered 483 Too Many Hops
//! (`docs/SETTINGS_AUDIT.md` §2.2).

/// The Max-Forwards a request arrived with; `None` when it has none or it
/// does not parse.
pub fn arrived_with(request: &sip_core::Request) -> Option<u32> {
    request
        .headers()
        .get("Max-Forwards")
        .and_then(|v| v.trim().parse().ok())
}

/// Whether a request has no hops left to be carried on.
pub fn exhausted(request: &sip_core::Request) -> bool {
    arrived_with(request) == Some(0)
}

/// What a B-leg carries for an A-leg that arrived with `arrived`: one fewer,
/// at most `configured`.
pub fn onward(arrived: Option<u32>, configured: u8) -> u32 {
    let configured = u32::from(configured);
    match arrived {
        Some(n) => n.saturating_sub(1).min(configured),
        None => configured,
    }
}

/// A filter that sets the request's Max-Forwards to `value` and then runs
/// `then` (a trunk's header rules, which may not raise it).
pub fn filter(value: u32, then: Option<sip_uac::RequestFilter>) -> sip_uac::RequestFilter {
    sip_uac::RequestFilter::new(move |request| {
        let _ = request
            .headers_mut()
            .set_or_push("Max-Forwards", value.to_string());
        if let Some(then) = &then {
            then.apply(request);
            // A header rule cannot hand hops back.
            if arrived_with(request).is_none_or(|n| n > value) {
                let _ = request
                    .headers_mut()
                    .set_or_push("Max-Forwards", value.to_string());
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite(max_forwards: Option<&str>) -> sip_core::Request {
        let mut headers = sip_core::Headers::new();
        headers
            .push("Via", "SIP/2.0/UDP 10.0.0.1;branch=z9hG4bKx")
            .unwrap();
        if let Some(v) = max_forwards {
            headers.push("Max-Forwards", v).unwrap();
        }
        sip_core::Request::new(
            sip_core::RequestLine::new(
                sip_core::Method::Invite,
                sip_core::SipUri::parse("sip:1002@pbx.local").unwrap(),
            ),
            headers,
            bytes::Bytes::new(),
        )
        .unwrap()
    }

    #[test]
    fn a_b_leg_carries_one_hop_fewer_and_never_more_than_configured() {
        assert_eq!(onward(Some(70), 70), 69);
        assert_eq!(onward(Some(5), 70), 4);
        assert_eq!(onward(Some(1), 70), 0);
        assert_eq!(onward(Some(200), 70), 70);
        assert_eq!(onward(None, 70), 70);
        assert_eq!(onward(Some(30), 20), 20);
    }

    #[test]
    fn none_left_is_exhausted() {
        assert!(exhausted(&invite(Some("0"))));
        assert!(!exhausted(&invite(Some("1"))));
        assert!(!exhausted(&invite(None)));
        assert!(!exhausted(&invite(Some("junk"))));
    }

    #[test]
    fn the_filter_sets_it_and_a_rule_cannot_raise_it() {
        let mut request = invite(Some("70"));
        filter(12, None).apply(&mut request);
        assert_eq!(arrived_with(&request), Some(12));

        let raise = sip_uac::RequestFilter::new(|r| {
            let _ = r.headers_mut().set_or_push("Max-Forwards", "70");
        });
        let mut request = invite(None);
        filter(12, Some(raise)).apply(&mut request);
        assert_eq!(arrived_with(&request), Some(12));

        let lower = sip_uac::RequestFilter::new(|r| {
            let _ = r.headers_mut().set_or_push("Max-Forwards", "3");
        });
        let mut request = invite(None);
        filter(12, Some(lower)).apply(&mut request);
        assert_eq!(arrived_with(&request), Some(3));
    }
}
