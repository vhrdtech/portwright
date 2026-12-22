//! The device under test of [Scene::SensorNode]: a battery radio node that sleeps and wakes once a second to measure
//! and send. Each phase of a wake starts with a line on its console (the plug UART, `uart[0]`), so its current follows
//! its log: what `pw trace` puts on one time axis (CLI-38). Every third wake gets no acknowledgement at first and
//! sends again, which costs about twice the charge of a plain wake.

use std::borrow::Cow;

use super::{Scene, SceneState};

/// Lines the node prints at boot, each with its time after power-on in µs.
const BOOT_LOG: [(u64, &str); 2] = [
    (2_000, "node: sensor-node 1.3.0, reset: power-on\r\n"),
    (40_000, "node: sleeping, wake every 1 s\r\n"),
];

/// The first wake after power-on, and the time between two wakes.
const FIRST_WAKE_US: u64 = 1_000_000;
const PERIOD_US: u64 = 1_000_000;

/// Lines of a plain wake and of one that sends again: wake, sensor, tx, (no ack,) ack, sleep.
const PLAIN_LINES: usize = 5;
const RETRY_LINES: usize = 6;

/// Lines of three wakes in a row: the pattern repeats with them.
const ROUND_LINES: usize = 2 * PLAIN_LINES + RETRY_LINES;

/// The phases of a wake, in ms after it starts: measuring, sending, waiting for the acknowledgement, and the same
/// again for a retry.
const MEASURE_END_MS: u64 = 20;
const TX_START_MS: u64 = 21;
const TX_END_MS: u64 = 36;
const ACK_WAIT_END_MS: u64 = 61;
const RETRY_TX_END_MS: u64 = 77;
const RETRY_ACK_WAIT_END_MS: u64 = 102;

/// Current while booting, measuring, sending, listening and asleep, A.
const INRUSH_A: f64 = 0.18;
const RUN_A: f64 = 0.0065;
const MEASURE_A: f64 = 0.0042;
const TX_A: f64 = 0.031;
const RX_A: f64 = 0.0115;
const SLEEP_A: f64 = 0.000_35;

/// Wake `k` (from 0) gets no acknowledgement at first and sends again.
fn retries(k: u64) -> bool {
    k % 3 == 2
}

/// Current of the node `t_us` after power-on, without noise.
pub(super) fn current_a(t_us: u64) -> f64 {
    if t_us < 2_000 {
        return INRUSH_A;
    }
    if t_us < BOOT_LOG[1].0 {
        return RUN_A;
    }
    let Some(since) = t_us.checked_sub(FIRST_WAKE_US) else {
        return SLEEP_A;
    };
    let k = since / PERIOD_US;
    let ms = (since % PERIOD_US) / 1_000;
    let retry = retries(k);
    let ack_at = if retry {
        RETRY_ACK_WAIT_END_MS
    } else {
        ACK_WAIT_END_MS
    };
    match ms {
        _ if ms < TX_START_MS => MEASURE_A,
        _ if ms < TX_END_MS => TX_A,
        _ if ms < ACK_WAIT_END_MS => RX_A,
        // the retry sends again, then listens again
        _ if retry && ms < RETRY_TX_END_MS => TX_A,
        _ if retry && ms < RETRY_ACK_WAIT_END_MS => RX_A,
        // the millisecond between the acknowledgement and the sleep line
        _ if ms <= ack_at => MEASURE_A,
        _ => SLEEP_A,
    }
}

/// Line `j` of wake `k`: its time after the wake starts in ms, and its text.
fn wake_line(k: u64, j: usize) -> (u64, Cow<'static, str>) {
    let ack_at = if retries(k) {
        RETRY_ACK_WAIT_END_MS
    } else {
        ACK_WAIT_END_MS
    };
    let celsius = 21.8 + 0.1 * (k % 4) as f64;
    match (j, retries(k)) {
        (0, _) => (0, format!("wake #{}\r\n", k + 1).into()),
        (1, _) => (MEASURE_END_MS, format!("sensor: {celsius:.1} C\r\n").into()),
        (2, _) => (TX_START_MS, "radio: tx 16 bytes\r\n".into()),
        (3, true) => (ACK_WAIT_END_MS, "radio: no ack, retry 1\r\n".into()),
        (3, false) | (4, true) => (ack_at, "radio: ack, rssi -61 dBm\r\n".into()),
        _ => (ack_at + 1, "sleep\r\n".into()),
    }
}

/// Line `i` of the node's log since power-on: its time after power-on in µs, and its text.
fn log_line(i: usize) -> (u64, Cow<'static, str>) {
    if let Some((at_us, text)) = BOOT_LOG.get(i) {
        return (*at_us, Cow::Borrowed(*text));
    }
    let j = i - BOOT_LOG.len();
    let round = (j / ROUND_LINES) as u64;
    let r = j % ROUND_LINES;
    let (in_round, line) = if r < PLAIN_LINES {
        (0, r)
    } else if r < 2 * PLAIN_LINES {
        (1, r - PLAIN_LINES)
    } else {
        (2, r - 2 * PLAIN_LINES)
    };
    let k = round * 3 + in_round;
    let (at_ms, text) = wake_line(k, line);
    (FIRST_WAKE_US + k * PERIOD_US + at_ms * 1_000, text)
}

impl SceneState {
    /// The node's log lines due by now, from line `log_sent` on; nothing in another scene or while it is off.
    pub(crate) fn node_log_due(&self) -> Vec<Cow<'static, str>> {
        let Some(since) = self.powered_since_us else {
            return Vec::new();
        };
        if self.scene != Scene::SensorNode {
            return Vec::new();
        }
        let t_us = self.now_us - since;
        (self.log_sent..)
            .map(log_line)
            .take_while(|(at_us, _)| *at_us <= t_us)
            .map(|(_, text)| text)
            .collect()
    }

    /// The node prints while it is powered, without end.
    pub(crate) fn node_log_pending(&self) -> bool {
        self.scene == Scene::SensorNode && self.powered_since_us.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_lines_follow_the_wakes() {
        let lines: Vec<_> = (0..2 + ROUND_LINES + 1).map(log_line).collect();
        assert_eq!(lines[2], (1_000_000, "wake #1\r\n".into()));
        assert_eq!(lines[4], (1_021_000, "radio: tx 16 bytes\r\n".into()));
        assert_eq!(lines[6], (1_062_000, "sleep\r\n".into()));
        assert_eq!(lines[12], (3_000_000, "wake #3\r\n".into()));
        assert_eq!(lines[15], (3_061_000, "radio: no ack, retry 1\r\n".into()));
        assert_eq!(
            lines[16],
            (3_102_000, "radio: ack, rssi -61 dBm\r\n".into())
        );
        assert_eq!(lines[17], (3_103_000, "sleep\r\n".into()));
        assert_eq!(lines[18], (4_000_000, "wake #4\r\n".into()));
        for pair in lines.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{pair:?} out of order");
        }
    }

    #[test]
    fn current_follows_the_log() {
        // a plain wake: measure, send, listen, sleep
        assert_eq!(current_a(1_010_000), MEASURE_A);
        assert_eq!(current_a(1_025_000), TX_A);
        assert_eq!(current_a(1_050_000), RX_A);
        assert_eq!(current_a(1_070_000), SLEEP_A);
        // the third wake sends again after its first wait
        assert_eq!(current_a(3_065_000), TX_A);
        assert_eq!(current_a(3_090_000), RX_A);
        assert_eq!(current_a(3_110_000), SLEEP_A);
    }

    #[test]
    fn a_retry_costs_about_twice_the_charge() {
        let charge = |k: u64| -> f64 {
            let start = FIRST_WAKE_US + k * PERIOD_US;
            (start..start + PERIOD_US)
                .step_by(1_000)
                .map(|t| current_a(t) * 1e-3)
                .sum()
        };
        let plain = charge(0);
        let retry = charge(2);
        assert!(
            (1.6..2.2).contains(&(retry / plain)),
            "{plain} C, {retry} C"
        );
    }
}
