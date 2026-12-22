use super::*;
use crate::vio::{DAC_MAX_MV, DAC_MIN_MV};

/// The board around a [`Sequence`]: an expander that takes [`Board::expander_ms`], an ADC that updates every 15 ms and
/// a VIO that follows the DAC, 1 ms per [`Board::run`] turn.
struct Board {
    seq: Sequence,
    now_ms: u32,
    drive: Drive,
    expander: Option<bool>,
    expander_ms: u32,
    asked_ms: u32,
    reading: Option<Reading>,
    adc: bool,
    /// VIO as the ADC reads it while the DAC is on, `None`: at its level.
    forced_mv: Option<u16>,
    /// When the DAC went on.
    dac_ms: Option<u32>,
}

const VDDA_MV: u16 = 3300;

impl Board {
    fn at(now_ms: u32) -> Self {
        let mut seq = Sequence::new(now_ms);
        let drive = seq.step(Inputs {
            now_ms,
            discharge: Some(true),
            reading: None,
        });
        Self {
            seq,
            now_ms,
            drive,
            expander: Some(true),
            expander_ms: 2,
            asked_ms: now_ms,
            reading: None,
            adc: true,
            forced_mv: None,
            dac_ms: None,
        }
    }

    fn set(&mut self, level_mv: Option<u16>) {
        self.seq.set(level_mv, self.now_ms);
        self.step();
    }

    fn step(&mut self) {
        let before = self.drive;
        self.drive = self.seq.step(Inputs {
            now_ms: self.now_ms,
            discharge: self.expander,
            reading: self.reading,
        });
        if self.drive.discharge != before.discharge {
            self.asked_ms = self.now_ms;
        }
        if self.drive.dac.is_some() {
            assert_eq!(self.expander, Some(false), "DAC up into the discharge");
            self.dac_ms.get_or_insert(self.now_ms);
        } else {
            self.dac_ms = None;
        }
    }

    fn vio_mv(&self) -> u16 {
        let Some(code) = self.drive.dac else { return 0 };
        let nominal = u32::from(code.bits()) * u32::from(VDDA_MV) * 115 / 409_500;
        self.forced_mv.unwrap_or(nominal as u16)
    }

    fn run(&mut self, ms: u32) {
        for _ in 0..ms {
            self.now_ms = self.now_ms.wrapping_add(1);
            if self.expander.is_some()
                && self.now_ms.wrapping_sub(self.asked_ms) >= self.expander_ms
            {
                self.expander = Some(self.drive.discharge);
            }
            if !self.drive.sample {
                self.reading = None;
            } else if self.adc && self.now_ms.is_multiple_of(15) {
                self.reading = Some(Reading {
                    vio_mv: self.vio_mv(),
                    vdda_mv: VDDA_MV,
                    t_ms: self.now_ms,
                });
            }
            self.step();
        }
    }

    /// A board with VIO at `level_mv`.
    fn on(level_mv: u16) -> Self {
        let mut b = Self::at(1000);
        b.set(Some(level_mv));
        b.run(100);
        assert_eq!(b.seq.status(), Status::On(level_mv));
        b
    }

    fn assert_off(&self, status: Status) {
        assert_eq!(self.seq.status(), status);
        let d = self.drive;
        assert_eq!((d.dac, d.discharge, d.sample), (None, true, false));
    }
}

#[test]
fn starts_off_and_discharged() {
    let mut b = Board::at(0);
    b.run(500);
    b.assert_off(Status::Off);
    assert_eq!(b.drive.again_ms, None);
}

#[test]
fn a_start_brings_the_level_up() {
    let mut b = Board::at(0);
    b.seq.start(1800, false, b.now_ms);
    b.step();
    b.run(100);
    assert_eq!(b.seq.status(), Status::On(1800));
}

#[test]
fn a_start_after_a_lost_expander_leaves_vio_off_until_the_next_set() {
    let mut b = Board::at(0);
    b.seq.start(1800, true, b.now_ms);
    b.step();
    b.run(1000);
    b.assert_off(Status::Failed(Fault::Expander));
    b.set(Some(1800));
    b.run(100);
    assert_eq!(b.seq.status(), Status::On(1800));
}

#[test]
fn a_start_without_an_expander_fails_at_once() {
    let mut b = Board::at(0);
    b.expander = None;
    b.seq.start(1800, false, b.now_ms);
    b.step();
    b.assert_off(Status::Failed(Fault::Expander));
}

#[test]
fn both_range_ends_come_up() {
    Board::on(DAC_MIN_MV);
    Board::on(DAC_MAX_MV);
}

#[test]
fn comes_up_over_the_wrap_of_the_clock() {
    let mut b = Board::at(u32::MAX - 20);
    b.set(Some(1800));
    b.run(100);
    assert_eq!(b.seq.status(), Status::On(1800));
}

#[test]
fn dac_waits_for_the_expander_and_the_pump() {
    let mut b = Board::at(0);
    b.expander_ms = 60;
    b.set(Some(1800));
    assert!(!b.drive.discharge);
    b.run(59);
    assert_eq!(b.dac_ms, None);
    b.run(1);
    assert_eq!(b.dac_ms, Some(60));

    let mut b = Board::at(8); // an update at 15 ms, 7 ms after the pump started
    b.set(Some(1800));
    b.run(9);
    assert_eq!((b.reading.is_some(), b.dac_ms), (true, None));
    b.run(1);
    assert_eq!(b.dac_ms, Some(8 + PUMP_START_MS));
}

/// Neither a reading from before the switch-on nor one that saw VIO rise decides.
#[test]
fn verdict_waits_for_a_settled_reading() {
    let mut b = Board::at(0);
    b.set(Some(1800));
    b.run(15);
    let up_ms = b.dac_ms.unwrap();
    b.forced_mv = Some(900);
    b.run(SETTLE_MS + READING_MS - 1);
    assert_eq!(b.seq.status(), Status::Changing);
    assert_eq!(b.dac_ms, Some(up_ms));
    b.forced_mv = None;
    b.run(30);
    assert_eq!(b.seq.status(), Status::On(1800));
}

#[test]
fn level_not_reached_switches_off_for_good() {
    let mut b = Board::at(0);
    b.forced_mv = Some(900);
    b.set(Some(1800));
    b.run(100);
    let failed = Status::Failed(Fault::NotSettled { read_mv: 900 });
    b.assert_off(failed);
    b.forced_mv = None;
    b.run(1000);
    b.assert_off(failed);
    b.set(Some(1800));
    b.run(100);
    assert_eq!(b.seq.status(), Status::On(1800));
}

#[test]
fn back_fed_or_shorted_vio_switches_off() {
    for read_mv in [2100, 0] {
        let mut b = Board::on(1800);
        b.forced_mv = Some(read_mv);
        b.run(15);
        b.assert_off(Status::Failed(Fault::OutOfTolerance { read_mv }));
    }
}

#[test]
fn off_takes_the_dac_down_and_discharges() {
    let mut b = Board::on(3300);
    b.set(None);
    b.assert_off(Status::Off);
    b.run(2);
    assert_eq!(b.expander, Some(true));
}

#[test]
fn lost_expander_switches_off_at_once() {
    let mut b = Board::on(1800);
    b.expander = None;
    b.step();
    b.assert_off(Status::Failed(Fault::Expander));

    let mut b = Board::at(0);
    b.set(Some(1800));
    b.expander = None;
    b.step();
    b.assert_off(Status::Failed(Fault::Expander));
}

#[test]
fn discharge_that_comes_back_switches_off() {
    let mut b = Board::on(1800);
    b.expander = Some(true);
    b.step();
    b.assert_off(Status::Failed(Fault::Expander));
}

#[test]
fn expander_that_never_releases_ends_at_the_deadline() {
    let mut b = Board::at(0);
    b.expander_ms = u32::MAX;
    b.set(Some(1800));
    b.run(DEADLINE_MS - 1);
    assert_eq!(b.seq.status(), Status::Changing);
    b.run(1);
    b.assert_off(Status::Failed(Fault::Expander));
}

#[test]
fn silent_adc_switches_off_in_every_phase() {
    let mut b = Board::at(0);
    b.adc = false;
    b.set(Some(1800));
    b.run(DEADLINE_MS);
    b.assert_off(Status::Failed(Fault::NoReading));

    let mut b = Board::at(0);
    b.set(Some(1800));
    b.run(16);
    assert!(b.dac_ms.is_some());
    b.adc = false;
    b.run(200);
    b.assert_off(Status::Failed(Fault::NoReading));

    for keep_last in [true, false] {
        let mut b = Board::on(1800);
        b.adc = false;
        b.reading = b.reading.filter(|_| keep_last);
        b.run(DEADLINE_MS);
        b.assert_off(Status::Failed(Fault::NoReading));
    }
}

/// The ADC gives nothing for a while when its inputs change.
#[test]
fn short_gap_in_the_readings_keeps_vio() {
    let mut b = Board::on(1800);
    b.adc = false;
    b.reading = None;
    b.run(50);
    b.adc = true;
    b.run(50);
    assert_eq!(b.seq.status(), Status::On(1800));
}

#[test]
fn new_level_settles_again_with_the_discharge_released() {
    let mut b = Board::on(3300);
    b.set(Some(1200));
    assert_eq!(b.seq.status(), Status::Changing);
    assert!(b.drive.dac.is_some() && !b.drive.discharge);
    b.run(60);
    assert_eq!(b.seq.status(), Status::On(1200));
}

#[test]
fn same_level_again_changes_nothing() {
    let mut b = Board::on(1800);
    b.set(Some(1800));
    assert_eq!(b.seq.status(), Status::On(1800));
}

#[test]
fn newest_request_wins_while_switching_on() {
    let mut b = Board::at(0);
    b.set(Some(3300));
    b.set(Some(1800));
    b.run(100);
    assert_eq!(b.seq.status(), Status::On(1800));
    b.set(Some(3300));
    b.set(None);
    b.run(100);
    b.assert_off(Status::Off);
}

#[test]
fn wrong_vdda_switches_off() {
    let mut b = Board::at(0);
    b.set(Some(1800));
    b.expander = Some(false);
    b.now_ms = 20;
    b.reading = Some(Reading {
        vio_mv: 0,
        vdda_mv: 2500,
        t_ms: 20,
    });
    b.step();
    b.assert_off(Status::Failed(Fault::Vdda));
}
