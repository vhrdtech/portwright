//! The ADC of the base sequence over a supply and a VBUS that are functions of time, judged by the guard and, beside it,
//! by the rule before it: the highest code of an update, converted with the supply averaged over the meter's window.

use super::*;
use crate::power::{REVERSE_MARGIN_DEFAULT_MV, Sample, Switch, volt};
extern crate std;

use portwright_api::{GuardTrip, VbusMode, VbusState};
use std::{vec, vec::Vec};

const CAL: u16 = 1_654;
/// The base sequence: its length, and when PA3, PA5 and VREFINT are converted, us from its start.
const SEQUENCE_US: u32 = 714;
const PA3_US: (u32, u32) = (0, 92);
const PA5_US: (u32, u32) = (92, 184);
const VREFINT_US: (u32, u32) = (541, 714);
/// Sequences in one update, and the newest of them in a meter window of 10 ms.
const PER_UPDATE: usize = 20;
const WINDOW: usize = 14;
const MARGIN_MV: u32 = REVERSE_MARGIN_DEFAULT_MV as u32;

/// A quantity in V over the time in us.
type Volts<'a> = &'a dyn Fn(f64) -> f64;

/// What the 32 conversions of an input within `span` give on average, 1/16 LSB.
fn code_x16(pin: impl Fn(f64) -> f64, supply: Volts, start_us: u32, span: (u32, u32)) -> u32 {
    let sum: f64 = (0..32)
        .map(|n| {
            let at = f64::from(span.0) + f64::from(span.1 - span.0) * (f64::from(n) + 0.5) / 32.0;
            let t = f64::from(start_us) + at;
            (pin(t) / supply(t) * 4095.0).clamp(0.0, 4095.0)
        })
        .sum();
    (sum / 2.0) as u32
}

/// The sequence that starts at `start_us`.
fn round(receptacle: Volts, plug: Volts, supply: Volts, start_us: u32) -> Round {
    let divided = |volts: f64| volts * 1.62 / 11.62;
    Round {
        receptacle_x16: code_x16(|t| divided(receptacle(t)), supply, start_us, PA3_US),
        plug_x16: code_x16(|t| divided(plug(t)), supply, start_us, PA5_US),
        vref_x16: code_x16(
            |_| 3.0 * f64::from(CAL) / 4095.0,
            supply,
            start_us,
            VREFINT_US,
        ),
    }
}

/// `updates` ADC updates from `start_us` on, with the same VBUS on both sides.
fn updates(vbus: Volts, supply: Volts, start_us: u32, updates: usize) -> Vec<Vec<Round>> {
    let mut starts = (0..).map(|n| start_us + n * SEQUENCE_US);
    (0..updates)
        .map(|_| {
            let starts = starts.by_ref().take(PER_UPDATE);
            starts.map(|at| round(vbus, vbus, supply, at)).collect()
        })
        .collect()
}

/// The receptacle's peak of an update by the rule before: one supply for all its sequences.
fn averaged_mv(rounds: &[Round]) -> u16 {
    let newest = &rounds[rounds.len().saturating_sub(WINDOW)..];
    let vref = newest.iter().map(|r| r.vref_x16).sum::<u32>() / newest.len() as u32;
    let vdda_mv = CAL_MV * u32::from(CAL) * 16 / vref;
    let peak = rounds.iter().map(|r| r.receptacle_x16).max();
    divider_input_mv(peak.expect("an update has sequences"), vdda_mv)
}

fn judge(guard: &mut VbusGuard, rounds: &[Round]) -> Worst {
    guard.update(rounds.iter().copied(), MARGIN_MV, SEQUENCE_US)
}

fn sample(guard: &VbusGuard, worst: Worst) -> Option<Sample> {
    assert_eq!(worst.plug_above, None, "both sides have the same VBUS");
    Some(Sample {
        vbus_mv: i32::from(guard.nominal_mv(worst.receptacle)),
        current_ma: 0,
    })
}

/// The state of a switch that went on at 4.75 V with the limit `max_mv`, after `all`.
fn state_after(all: &[Vec<Round>], max_mv: i32) -> VbusState {
    let mut guard = VbusGuard::new(CAL);
    let steady = round(&|_| 4.75, &|_| 4.75, &|_| 3.3, 0);
    let worst = judge(&mut guard, &[steady; PER_UPDATE]);
    let mut switch = Switch::new(true);
    let max_voltage = volt(max_mv);
    switch
        .set_mode(VbusMode::ForceOn { max_voltage }, sample(&guard, worst))
        .expect("4.75 V is under the limit");
    for rounds in all {
        let worst = judge(&mut guard, rounds);
        switch.on_sample(sample(&guard, worst), false);
    }
    switch.state()
}

/// The supply that falls from 3.3 V at `at_us` to `low_v` within `fall_us`, stays for `stay_us` and is back after
/// `rise_us`.
fn dip(at_us: f64, low_v: f64, fall_us: f64, stay_us: f64, rise_us: f64) -> impl Fn(f64) -> f64 {
    move |t| {
        let t = t - at_us;
        let depth = if t < fall_us {
            t / fall_us
        } else if t < fall_us + stay_us {
            1.0
        } else {
            1.0 - (t - fall_us - stay_us) / rise_us
        };
        3.3 - (3.3 - low_v) * depth.clamp(0.0, 1.0)
    }
}

/// Every place of an event in the sequences of an update, in steps of 51 us.
fn phases() -> impl Iterator<Item = f64> {
    (0..PER_UPDATE as u32 * SEQUENCE_US)
        .step_by(51)
        .map(|us| f64::from(us) + 1_000.0)
}

const TRIPPED: VbusState = VbusState::Tripped(GuardTrip::OverVoltage);

#[test]
fn a_dip_of_the_supply_does_not_trip() {
    // (fall, stay, rise) in us: the converter of the board stops and starts again with a ramp of 1 ms, a longer one of a
    // few sequences, a slow one, and a step down that stays
    for (fall, stay, rise) in [
        (100.0, 700.0, 350.0),
        (1_500.0, 700.0, 700.0),
        (20_000.0, 5_000.0, 20_000.0),
        (1.0, 30_000.0, 1_000.0),
    ] {
        let mut before = [0, 0];
        for at in phases() {
            let all = updates(&|_| 4.75, &dip(at, 2.2, fall, stay, rise), 0, 6);
            for (max_mv, before) in [5_500, 7_000].into_iter().zip(&mut before) {
                assert_eq!(
                    state_after(&all, max_mv),
                    VbusState::On,
                    "{fall} {stay} {rise} us at {at} us, limit {max_mv} mV"
                );
                if all.iter().any(|r| i32::from(averaged_mv(r)) > max_mv) {
                    *before += 1;
                }
            }
        }
        // the dips are the ones of the fault: the average tripped on them
        assert!(before[0] > 0, "{fall} us: the rule before did not trip");
    }
}

#[test]
fn a_dip_reads_as_the_measured_false_trips() {
    // 1 Jan 2027, B153A: trips with limits of 5.5 V and 7 V, never with 20 V. The dip is over before the newest
    // sequences, which the average is made of.
    let all = updates(&|_| 4.75, &dip(1_000.0, 2.2, 100.0, 700.0, 350.0), 0, 1);
    let mv = averaged_mv(&all[0]);
    assert!((7_000..7_300).contains(&mv), "{mv} mV");
}

/// How many sequences after a step of VBUS from 4.75 V to `to_v` at `at_us` the guard sees more than `max_mv`, judged
/// sequence by sequence, and the same of the supply averaged over the window before it.
fn sequences_to_trip(
    to_v: f64,
    max_mv: u16,
    at_us: f64,
    supply: Volts,
) -> (Option<usize>, Option<usize>) {
    let step = |t: f64| if t < at_us { 4.75 } else { to_v };
    let rounds = updates(&step, supply, 0, 4).concat();
    let first = (at_us / f64::from(SEQUENCE_US)) as usize;
    let mut guard = VbusGuard::new(CAL);
    let now = rounds.iter().position(|round| {
        let worst = judge(&mut guard, core::slice::from_ref(round));
        guard.nominal_mv(worst.receptacle) > max_mv
    });
    let before = (WINDOW..=rounds.len())
        .map(|end| &rounds[end - WINDOW..end])
        .position(|window| averaged_mv(window) > max_mv)
        .map(|n| n + WINDOW - 1);
    (
        now.map(|n| n.checked_sub(first).expect("not before the step")),
        before.and_then(|n| n.checked_sub(first)),
    )
}

#[test]
fn a_rise_trips_in_the_same_sequence_as_before() {
    for supply_v in [3.3, 2.6, 2.2] {
        for at in phases().map(|at| at + 10_000.0) {
            for (to_v, max_mv) in [(5.6, 5_500), (9.0, 5_500), (7.1, 7_000)] {
                let (now, before) = sequences_to_trip(to_v, max_mv, at, &|_| supply_v);
                assert_eq!(now, before, "{to_v} V at {at} us, supply {supply_v} V");
                assert!(now.is_some_and(|n| n <= 1), "the next PA3 reading");
            }
        }
    }
}

#[test]
fn a_rise_during_a_dip_trips() {
    for (fall, stay, rise) in [(100.0, 700.0, 350.0), (1_500.0, 700.0, 700.0)] {
        for offset in (-1_000..4_000).step_by(51) {
            let supply = dip(14_000.0, 2.2, fall, stay, rise);
            let at = 14_000.0 + f64::from(offset);
            // 9 V from a source that renegotiated: at once, whatever the supply does
            let (now, _) = sequences_to_trip(9.0, 5_500, at, &supply);
            assert!(now.is_some_and(|n| n <= 1), "9 V at {offset} us: {now:?}");
            // just above the limit: with the first sequence of a steady supply, all within one update
            let (now, _) = sequences_to_trip(5.6, 5_500, at, &supply);
            let moving = ((fall + stay + rise) / f64::from(SEQUENCE_US)) as usize + 3;
            assert!(
                now.is_some_and(|n| n <= moving),
                "5.6 V at {offset} us: {now:?}"
            );
            // and the switch goes off
            let step = |t: f64| if t < at { 4.75 } else { 5.6 };
            assert_eq!(state_after(&updates(&step, &supply, 0, 3), 5_500), TRIPPED);
        }
    }
}

/// A steady `vbus` at 3.3 V with VREFINT off by `noise_x16`.
fn noisy(vbus: f64, noise_x16: i32) -> Round {
    let clean = round(&|_| vbus, &|_| vbus, &|_| 3.3, 0);
    Round {
        vref_x16: clean.vref_x16.saturating_add_signed(noise_x16),
        ..clean
    }
}

#[test]
fn noise_of_vrefint_moves_the_limit_by_millivolts() {
    // 4 sigma of one oversampled reading, 1 LSB, either way in every sequence or from one to the next
    for noise in [[16, 16], [-16, -16], [-16, 16]] {
        let rounds = |vbus| [noise[0], noise[1]].map(|n| noisy(vbus, n)).repeat(10);
        assert_eq!(state_after(&[rounds(5.49)], 5_500), VbusState::On);
        assert_eq!(state_after(&[rounds(5.51)], 5_500), TRIPPED);
        // the 22 V cut: 15 mV
        let above = |vbus| judge(&mut VbusGuard::new(CAL), &rounds(vbus)).above_rating;
        assert!(!above(21.98));
        assert!(above(22.03));
    }
}

#[test]
fn an_implausible_vrefint_never_skips_the_guard() {
    for bad in [0, 1, 1_000, 65_520] {
        let with_bad = |vbus: f64| Round {
            vref_x16: bad,
            ..round(&|_| vbus, &|_| vbus, &|_| 3.3, 0)
        };
        // one bad reading between good ones: the good neighbour counts
        let one = |vbus| {
            let good = noisy(vbus, 0);
            vec![good, good, with_bad(vbus), good]
        };
        assert_eq!(state_after(&[one(5.45)], 5_500), VbusState::On);
        assert_eq!(state_after(&[one(5.55)], 5_500), TRIPPED);
        // none at all: judged as if the supply were 3.6 V, 9 % high
        let all = |vbus| vec![with_bad(vbus); PER_UPDATE];
        assert_eq!(state_after(&[all(5.0)], 5_500), VbusState::On);
        assert_eq!(state_after(&[all(5.1)], 5_500), TRIPPED);
        let mut guard = VbusGuard::new(CAL);
        let worst = judge(&mut guard, &all(22.1));
        assert!(worst.vref_implausible);
        assert!(worst.above_rating);
        let worst = judge(&mut guard, &[noisy(5.0, 0)]);
        assert!(!worst.vref_implausible, "told once per update");
    }
}

#[test]
fn a_blank_factory_reading_is_replaced() {
    for cal in [0, 1_594, 1_701, u16::MAX] {
        let guard = VbusGuard::new(cal);
        assert_eq!(guard.cal_x16, u32::from(CAL_TYPICAL) * 16);
    }
    assert_eq!(VbusGuard::new(1_640).cal_x16, 1_640 * 16);
}

#[test]
fn full_scale_is_over_every_limit() {
    // a supply of 2.2 V puts full scale at 15.8 V: 22.5 V reads as that, and must not pass for it
    for supply in [3.3, 2.2] {
        let over = |_: f64| 24.0;
        let rounds: Vec<_> = (0..5)
            .map(|n| round(&over, &over, &|_| supply, n * SEQUENCE_US))
            .collect();
        let mut guard = VbusGuard::new(CAL);
        let worst = judge(&mut guard, &rounds);
        assert!(worst.above_rating, "supply {supply} V");
        let mv = guard.nominal_mv(worst.receptacle);
        assert!((23_600..23_700).contains(&mv), "{mv} mV, as at 3.3 V");
    }
}

/// The sequence, counted from the first, in which the 22 V cut comes.
fn rating_cut(vbus: f64, supply: Volts) -> Option<usize> {
    let rounds = updates(&|_| vbus, supply, 0, 3).concat();
    let mut guard = VbusGuard::new(CAL);
    rounds
        .iter()
        .position(|round| judge(&mut guard, core::slice::from_ref(round)).above_rating)
}

#[test]
fn the_22_v_cut_keeps_its_time_while_the_supply_moves() {
    assert_eq!(rating_cut(22.2, &|_| 3.3), Some(4), "five in a row");
    assert_eq!(rating_cut(21.8, &|_| 3.3), None);
    // the supply moves by 3 % in the third sequence: that one is unclear, and the run goes on
    let step = |t: f64| if t < 1_700.0 { 3.3 } else { 3.2 };
    assert_eq!(rating_cut(22.2, &step), Some(4));
    // it moves in the fifth: one later
    let step = |t: f64| if t < 3_100.0 { 3.3 } else { 3.2 };
    assert_eq!(rating_cut(22.2, &step), Some(5));
    // 20 V with the supply 10 % low for three updates, which the average takes for 22 V
    for at in phases() {
        assert_eq!(
            rating_cut(20.0, &dip(at, 2.97, 100.0, 9_000.0, 350.0)),
            None
        );
    }
}

/// Whether plug `plug_v` beside a receptacle at `receptacle_v` is a reverse power within three updates.
fn reverse(receptacle_v: f64, plug_v: f64, supply: Volts) -> bool {
    let rounds: Vec<_> = (0..60)
        .map(|n| round(&|_| receptacle_v, &|_| plug_v, supply, n * SEQUENCE_US))
        .collect();
    let mut guard = VbusGuard::new(CAL);
    let mut updates = rounds.chunks(PER_UPDATE);
    updates.any(|rounds| {
        let above = judge(&mut guard, rounds).plug_above;
        above.is_some_and(|above| {
            let volts = |reading| f64::from(guard.nominal_mv(reading)) / 1_000.0;
            let (plug, receptacle) = (volts(above.plug), volts(above.receptacle));
            // both read low while the supply moves, never high, and the names still show why it was cut
            assert!(plug < plug_v + 0.05, "{plug} V");
            assert!(plug - receptacle > 0.99, "{plug} V over {receptacle} V");
            true
        })
    })
}

#[test]
fn a_dip_does_not_shrink_the_reverse_margin() {
    // 0.8 V is under the margin of 1 V; at 2.2 V the code of 1 V by the average would be 0.67 V
    for at in phases() {
        let supply = dip(at, 2.2, 100.0, 6_000.0, 350.0);
        assert!(!reverse(4.0, 4.8, &supply), "0.8 V at {at} us");
        assert!(reverse(4.0, 5.2, &supply), "1.2 V at {at} us");
    }
}

#[test]
fn plug_above_the_receptacle_by_the_margin() {
    let above = |plug, receptacle| reverse(receptacle, plug, &|_| 3.3);
    assert!(!above(5.0, 5.0));
    assert!(!above(5.9, 5.0), "within the margin");
    assert!(above(6.1, 5.0));
    assert!(above(9.0, 5.0), "a 9 V source on the plug");
    assert!(above(5.0, 0.0), "no computer");
    assert!(!above(5.0, 20.0), "the usual direction");
}

#[test]
fn the_supply_before_lost_sequences_does_not_count() {
    let low = round(&|_| 4.75, &|_| 4.75, &|_| 2.2, 0);
    let over = round(&|_| 5.6, &|_| 5.6, &|_| 3.3, 0);
    let mut guard = VbusGuard::new(CAL);
    judge(&mut guard, &[low]);
    guard.lost_rounds();
    let worst = judge(&mut guard, &[over]);
    assert!(guard.nominal_mv(worst.receptacle) > 5_500);
}

/// Rev A's sequences: start of PA3, start of VREFINT and the length, us. Base, with H0, with H0 and the SBU pins.
const REV_A: [(u32, u32, u32); 3] = [(0, 449, 622), (92, 541, 714), (276, 725, 898)];

/// 30 ms of rev A's sequences, which have no plug VBUS.
fn rev_a_rounds(
    (pa3_us, vrefint_us, sequence_us): (u32, u32, u32),
    vbus: Volts,
    supply: Volts,
) -> Vec<Round> {
    let starts = (0..30_000).step_by(sequence_us as usize);
    starts
        .map(|start_us| Round {
            receptacle_x16: code_x16(
                |t| vbus(t) * 1.62 / 11.62,
                supply,
                start_us,
                (pa3_us, pa3_us + 92),
            ),
            plug_x16: 0,
            vref_x16: code_x16(
                |_| 3.0 * f64::from(CAL) / 4095.0,
                supply,
                start_us,
                (vrefint_us, sequence_us),
            ),
        })
        .collect()
}

#[test]
fn a_dip_does_not_trip_on_rev_a_and_a_rise_does() {
    for sequence in REV_A {
        // with the SBU pins the gap between two VREFINT is 0.73 ms: it hides the bottom of the short dip, 0.7 ms
        let short = (sequence.2 < 898).then_some((100.0, 700.0, 350.0));
        for (fall, stay, rise) in short.into_iter().chain([(1_500.0, 700.0, 700.0)]) {
            for at in phases() {
                let supply = dip(at, 2.2, fall, stay, rise);
                let worst = |vbus: Volts| {
                    let rounds = rev_a_rounds(sequence, vbus, &supply);
                    let mut guard = VbusGuard::new(CAL);
                    let worst = guard.update(rounds.into_iter(), MARGIN_MV, sequence.2);
                    assert!(!worst.above_rating);
                    assert_eq!(worst.plug_above, None, "no plug VBUS to judge");
                    guard.nominal_mv(worst.receptacle)
                };
                let mv = worst(&|_| 4.75);
                assert!(mv < 5_500, "{mv} mV, {sequence:?}, dip at {at} us");
                let mv = worst(&|t| if t < at + 500.0 { 4.75 } else { 5.6 });
                assert!(mv > 5_500, "{mv} mV, {sequence:?}, dip at {at} us");
            }
        }
    }
}
