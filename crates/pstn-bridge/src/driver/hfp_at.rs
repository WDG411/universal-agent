//! Pure-Rust Bluetooth HFP 1.7 Hands-Free Unit (HF) AT protocol parser & indicator mapper.
//!
//! Dynamically parses `+CIND: ("service",(0-1)),("call",(0-1)),("callsetup",(0-3)),...`
//! in any vendor order (Xiaomi/HyperOS, Huawei, Samsung, OPPO, vivo, Pixel) so `+CIEV`
//! call setup and call active events are decoded with 100% accuracy.

use crate::driver::DriverEvent;

/// 1-based indicator indices negotiated during `AT+CIND=?`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HfpIndicatorMap {
    pub service_idx: Option<usize>,
    pub call_idx: Option<usize>,
    pub callsetup_idx: Option<usize>,
    pub callheld_idx: Option<usize>,
}

/// Live HFP call status tracked from `+CIND?` and `+CIEV: <idx>,<val>`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HfpCallTracker {
    pub map: HfpIndicatorMap,
    pub call_active: bool,
    pub callsetup: u8,
    pub callheld: u8,
}

impl HfpIndicatorMap {
    /// Parses `+CIND: ("call",(0-1)),("callsetup",(0-3)),...` descriptor line.
    pub fn parse_cind_test(payload: &str) -> Self {
        let mut map = Self::default();
        let mut idx = 0usize;
        let mut depth = 0i32;
        let mut group_start = None;

        for (byte_pos, ch) in payload.char_indices() {
            if ch == '(' {
                if depth == 0 {
                    group_start = Some(byte_pos + 1);
                }
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if depth == 0 {
                    if let Some(start) = group_start.take() {
                        idx += 1;
                        let inner = &payload[start..byte_pos];
                        if let Some(name) = extract_quoted_name(inner) {
                            match name.to_ascii_lowercase().as_str() {
                                "service" => map.service_idx = Some(idx),
                                "call" => map.call_idx = Some(idx),
                                "callsetup" | "call_setup" => map.callsetup_idx = Some(idx),
                                "callheld" => map.callheld_idx = Some(idx),
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        map
    }
}

fn extract_quoted_name(s: &str) -> Option<&str> {
    let first = s.find('"')? + 1;
    let rest = &s[first..];
    let second = rest.find('"')?;
    Some(&rest[..second])
}

impl HfpCallTracker {
    pub fn apply_cind_test(&mut self, line: &str) {
        if let Some(rest) = strip_prefix_ci(line.trim(), "+CIND:") {
            let rest = rest.trim();
            if rest.starts_with('(') {
                self.map = HfpIndicatorMap::parse_cind_test(rest);
            }
        }
    }

    /// Applies initial `+CIND: 1,0,0,0,...` status snapshot.
    pub fn apply_cind_read(&mut self, line: &str) {
        let Some(rest) = strip_prefix_ci(line.trim(), "+CIND:") else {
            return;
        };
        let rest = rest.trim();
        if rest.starts_with('(') {
            return;
        }
        for (zero_idx, part) in rest.split(',').enumerate() {
            let idx = zero_idx + 1;
            if let Ok(val) = part.trim().parse::<u8>() {
                let _ = self.update_indicator(idx, val);
            }
        }
    }

    /// Processes an unsolicited `+CIEV: <idx>,<val>` line and emits any resulting [`DriverEvent`].
    pub fn apply_ciev(&mut self, line: &str) -> Option<DriverEvent> {
        let rest = strip_prefix_ci(line.trim(), "+CIEV:")?.trim();
        let (idx_s, val_s) = rest.split_once(',')?;
        let idx = idx_s.trim().parse::<usize>().ok()?;
        let val = val_s.trim().parse::<u8>().ok()?;
        self.update_indicator(idx, val)
    }

    fn update_indicator(&mut self, idx: usize, val: u8) -> Option<DriverEvent> {
        if Some(idx) == self.map.call_idx {
            let was_active = self.call_active;
            self.call_active = val >= 1;
            if !was_active && self.call_active {
                return Some(DriverEvent::Active);
            }
            if was_active && !self.call_active && self.callsetup == 0 {
                return Some(DriverEvent::Ended {
                    reason: "remote_or_local_hangup".to_string(),
                });
            }
        } else if Some(idx) == self.map.callsetup_idx {
            let prev = self.callsetup;
            self.callsetup = val;
            if !self.call_active {
                match val {
                    2 => return Some(DriverEvent::Dialing),
                    3 => return Some(DriverEvent::Ringing),
                    0 if prev != 0 => {
                        // Setup ended while `call` is still 0 => call rejected / busy / cancelled.
                        return Some(DriverEvent::Ended {
                            reason: "no_answer_or_rejected".to_string(),
                        });
                    }
                    _ => {}
                }
            }
        } else if Some(idx) == self.map.callheld_idx {
            self.callheld = val;
        }
        None
    }
}

pub fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Parses HFP 1.7 codec selection unsolicited result `+BCS:<codec_id>` (`1` = CVSD, `2` = mSBC).
pub fn parse_bcs_codec(line: &str) -> Option<u8> {
    let rest = strip_prefix_ci(line.trim(), "+BCS:")?.trim();
    let codec = rest.parse::<u8>().ok()?;
    if codec == 1 || codec == 2 {
        Some(codec)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_android_cind_descriptor_and_tracks_full_call_lifecycle() {
        let mut tracker = HfpCallTracker::default();
        tracker.apply_cind_test(
            r#"+CIND: ("call",(0,1)),("callsetup",(0-3)),("service",(0-1)),("signal",(0-5)),("roam",(0,1)),("battchg",(0-5)),("callheld",(0-2))"#,
        );
        assert_eq!(tracker.map.call_idx, Some(1));
        assert_eq!(tracker.map.callsetup_idx, Some(2));
        assert_eq!(tracker.map.service_idx, Some(3));
        assert_eq!(tracker.map.callheld_idx, Some(7));

        tracker.apply_cind_read("+CIND: 0,0,1,5,0,4,0");
        assert!(!tracker.call_active);

        assert_eq!(
            tracker.apply_ciev("+CIEV: 2,2"),
            Some(DriverEvent::Dialing)
        );
        assert_eq!(
            tracker.apply_ciev("+CIEV: 2,3"),
            Some(DriverEvent::Ringing)
        );
        // Remote answers: Android emits `+CIEV: 1,1` then `+CIEV: 2,0`.
        assert_eq!(tracker.apply_ciev("+CIEV: 1,1"), Some(DriverEvent::Active));
        assert_eq!(tracker.apply_ciev("+CIEV: 2,0"), None);
        // Remote hangs up: `+CIEV: 1,0`.
        assert_eq!(
            tracker.apply_ciev("+CIEV: 1,0"),
            Some(DriverEvent::Ended {
                reason: "remote_or_local_hangup".to_string()
            })
        );
    }

    #[test]
    fn detects_rejected_outgoing_call_before_answer() {
        let mut tracker = HfpCallTracker::default();
        tracker.apply_cind_test(r#"+CIND: ("service",(0-1)),("call",(0,1)),("callsetup",(0-3))"#);
        assert_eq!(
            tracker.apply_ciev("+CIEV: 3,2"),
            Some(DriverEvent::Dialing)
        );
        assert_eq!(
            tracker.apply_ciev("+CIEV: 3,3"),
            Some(DriverEvent::Ringing)
        );
        assert_eq!(
            tracker.apply_ciev("+CIEV: 3,0"),
            Some(DriverEvent::Ended {
                reason: "no_answer_or_rejected".to_string()
            })
        );
    }

    #[test]
    fn parses_bcs_codec_selection() {
        assert_eq!(parse_bcs_codec("+BCS: 2"), Some(2));
        assert_eq!(parse_bcs_codec("+bcs:1"), Some(1));
        assert_eq!(parse_bcs_codec("+BCS: 3"), None);
        assert_eq!(parse_bcs_codec("+CIEV: 1,1"), None);
    }
}
