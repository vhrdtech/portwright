use super::*;

const VIO_MV: u16 = 3300;

const PUSH: Lines = Lines {
    sbu1: Direction::Transmit,
    sbu2: Direction::Receive,
};
const PULL: Lines = Lines {
    sbu1: Direction::Receive,
    sbu2: Direction::Transmit,
};

/// What a function asks for: its holder, its route and the pull-ups.
type Want = (Option<Holder>, Route, bool);

/// Every kind of request.
const WANTS: [Want; 11] = [
    (None, Route::Idle, false),
    (None, Route::Idle, true),
    (Some(Holder::SbuUart), Route::OpenDrain, false),
    (Some(Holder::SbuUart), Route::PushPull(PUSH), false),
    (Some(Holder::SbuUart), Route::PushPull(PULL), false),
    (Some(Holder::SbuI2c), Route::OpenDrain, true),
    (Some(Holder::PlugSbu), Route::PushPull(PUSH), false),
    (Some(Holder::PlugSbu), Route::OpenDrain, true),
    (Some(Holder::SbuUsb), Route::Usb, false),
    (Some(Holder::Swd), Route::PushPull(Lines::RECEIVE), false),
    (Some(Holder::Swd), Route::PushPull(Lines::TRANSMIT), false),
];

/// The board around a [`Path`]: an expander that takes [`Board::expander_ms`] for a change, 1 ms per turn.
struct Board {
    path: Path,
    now_ms: u32,
    vio_mv: u16,
    holder: Option<Holder>,
    /// `None`: it does not answer.
    expander: Option<SbuOutputs>,
    expander_ms: u32,
    /// The change on its way and when it was asked for.
    asked: (SbuOutputs, u32),
    drive: Drive,
    /// Since when the LSF0102 is enabled.
    open_ms: Option<u32>,
    /// The connections made since the last request were preceded by the safe state.
    was_safe: bool,
}

impl Board {
    fn at(now_ms: u32) -> Self {
        let mut b = Self {
            path: Path::new(),
            now_ms,
            vio_mv: VIO_MV,
            holder: None,
            expander: Some(SbuOutputs::SAFE),
            expander_ms: 2,
            asked: (SbuOutputs::SAFE, now_ms),
            drive: Drive {
                lines: Lines::RECEIVE,
                expander: SbuOutputs::SAFE,
                adc_may_open: false,
                mcu_pull_ups: false,
                again_ms: None,
            },
            open_ms: None,
            was_safe: true,
        };
        b.step();
        b
    }

    fn ask(&mut self, (holder, route, pull_ups): Want) {
        self.holder = holder;
        match holder {
            Some(h) => self.path.set_route(h, route),
            None => self.path.release(),
        }
        self.path
            .set_pull_ups(pull_ups, holder)
            .expect("the table asks for pull-ups only where they are taken");
        self.step();
    }

    fn step(&mut self) {
        self.drive = self.path.step(Inputs {
            now_ms: self.now_ms,
            vio_mv: self.vio_mv,
            holder: self.holder,
            expander: self.expander,
        });
        let want = self.drive.expander;
        if want != self.asked.0 {
            self.asked = (want, self.now_ms);
        }
        self.check();
    }

    /// What must hold at every moment.
    fn check(&mut self) {
        let transmits = self.drive.lines != Lines::RECEIVE;
        let held = self.expander;
        if held.is_none_or(|h| h == SbuOutputs::SAFE) && !transmits {
            self.was_safe = true;
        }
        if transmits {
            assert_eq!(held, Some(SbuOutputs::SAFE), "driven with a switch on");
            assert_eq!(self.asked.0, SbuOutputs::SAFE, "a switch on its way");
            assert_ne!(self.vio_mv, 0, "driven without VIO");
            assert!(
                self.holder.is_some(),
                "driven while nobody holds the pins in the claim table"
            );
        }
        let want = self.asked.0;
        if want.to_usb {
            assert_eq!(want.open_drain, SbuOpenDrain::Isolated, "hub on the LSF");
            assert!(!want.pull_ups, "hub on the pull-ups");
        }
        if want != SbuOutputs::SAFE {
            assert!(self.was_safe, "no safe state in between");
        }
        self.open_ms = match held {
            Some(h) if h.open_drain == SbuOpenDrain::Enabled => self.open_ms.or(Some(self.now_ms)),
            _ => None,
        };
        if self.path.status() == Status::Ready && self.path.route() == Route::OpenDrain {
            let open = self.open_ms.expect("ready with the LSF0102 off");
            assert!(
                self.now_ms.wrapping_sub(open) >= OPEN_DRAIN_SETTLE_MS,
                "ready before the LSF0102 settled"
            );
        }
    }

    fn run(&mut self, ms: u32) {
        for _ in 0..ms {
            self.now_ms = self.now_ms.wrapping_add(1);
            if self.expander.is_some() && self.now_ms.wrapping_sub(self.asked.1) >= self.expander_ms
            {
                self.expander = Some(self.asked.0);
            }
            self.step();
        }
    }

    /// A board where `want` is in place.
    fn with(want: Want) -> Self {
        let mut b = Self::at(1000);
        b.ask(want);
        b.run(60);
        b.assert_there(want);
        b
    }

    fn assert_there(&self, (holder, route, pull_ups): Want) {
        let idle = route == Route::Idle && !pull_ups;
        let status = if idle { Status::Idle } else { Status::Ready };
        assert_eq!(self.path.status(), status, "{holder:?} {route:?}");
        assert_eq!(self.drive.again_ms, None, "{holder:?} {route:?}");
        let lines = match route {
            Route::PushPull(l) => l,
            _ => Lines::RECEIVE,
        };
        assert_eq!(self.drive.lines, lines, "{holder:?} {route:?}");
        let outputs = route.outputs(pull_ups);
        assert_eq!(self.drive.expander, outputs, "{holder:?} {route:?}");
        let free = route == Route::Idle;
        assert_eq!(self.drive.adc_may_open, free, "{holder:?} {route:?}");
        assert_eq!(self.drive.mcu_pull_ups, holder == Some(Holder::SbuI2c));
    }

    fn assert_safe(&self, status: Status) {
        assert_eq!(self.path.status(), status);
        assert_eq!(self.drive.lines, Lines::RECEIVE);
        assert_eq!(self.asked.0, SbuOutputs::SAFE);
        assert!(!self.drive.mcu_pull_ups);
    }
}

#[test]
fn starts_with_nothing_connected() {
    let b = Board::at(0);
    b.assert_safe(Status::Idle);
    assert!(b.drive.adc_may_open);
    assert_eq!(b.drive.again_ms, None);
}

#[test]
fn every_function_follows_every_other() {
    for from in WANTS {
        for to in WANTS {
            let mut b = Board::with(from);
            let same = from.0 == to.0 && from.1.same_kind(to.1);
            b.was_safe &= same;
            b.ask(to);
            b.run(60);
            b.assert_there(to);
        }
    }
}

#[test]
fn a_request_in_the_middle_of_another_wins() {
    for from in WANTS {
        for to in WANTS {
            for at_ms in 0..30 {
                let mut b = Board::at(1000);
                b.expander_ms = 5;
                b.ask(from);
                b.run(at_ms);
                b.ask(to);
                b.run(80);
                b.assert_there(to);
            }
        }
    }
}

#[test]
fn a_line_waits_for_the_switches_to_be_off() {
    let mut b = Board::with(WANTS[5]);
    b.expander_ms = 40;
    b.ask(WANTS[3]);
    b.run(39);
    b.assert_safe(Status::Changing);
    b.run(1);
    b.assert_there(WANTS[3]);
}

#[test]
fn a_line_turns_round_without_a_wait() {
    let mut b = Board::with(WANTS[3]);
    b.ask(WANTS[4]);
    b.assert_there(WANTS[4]);
}

#[test]
fn swdio_turns_only_inside_a_ready_swd_session() {
    let swd = |lines| (Some(Holder::Swd), Route::PushPull(lines), false);
    let mut b = Board::at(0);
    assert!(!b.path.swd_may_turn(), "nobody asked");
    b.ask(swd(Lines::RECEIVE));
    b.run(60);
    assert!(!b.path.swd_may_turn(), "SWCLK is not driven yet");
    b.ask(swd(Lines::TRANSMIT));
    assert_eq!(b.path.status(), Status::Ready, "at once");
    assert!(b.path.swd_may_turn());

    b.vio_mv = 0;
    b.step();
    assert!(!b.path.swd_may_turn(), "VIO is off");
    b.vio_mv = VIO_MV;
    b.step();
    b.run(60);
    assert!(b.path.swd_may_turn(), "back with VIO");

    b.expander = None;
    b.step();
    assert!(!b.path.swd_may_turn(), "the expander is lost");
    b.expander = Some(SbuOutputs::SAFE);
    b.step();
    b.run(60);
    b.path.release();
    assert!(!b.path.swd_may_turn(), "released, before the next step");

    b.ask((
        Some(Holder::PlugSbu),
        Route::PushPull(Lines::TRANSMIT),
        false,
    ));
    b.run(60);
    assert!(!b.path.swd_may_turn(), "two GPIO outputs");
}

#[test]
fn the_open_drain_way_settles_first() {
    let mut b = Board::at(1000);
    b.ask(WANTS[5]);
    b.run(b.expander_ms + OPEN_DRAIN_SETTLE_MS - 1);
    assert_eq!(b.path.status(), Status::Changing);
    b.run(1);
    assert_eq!(b.path.status(), Status::Ready);
}

#[test]
fn pull_ups_change_without_leaving_the_open_drain_way() {
    let mut b = Board::with(WANTS[5]);
    b.path
        .set_pull_ups(false, b.holder)
        .expect("I2C takes the pull-ups");
    for _ in 0..5 {
        b.run(1);
        let held = b.expander.expect("the expander answers");
        assert_eq!(held.open_drain, SbuOpenDrain::Enabled);
    }
    assert_eq!(b.path.status(), Status::Ready);
    assert!(!b.expander.expect("the expander answers").pull_ups);
}

#[test]
fn vio_off_takes_everything_but_usb_down() {
    for want in WANTS {
        let mut b = Board::with(want);
        b.vio_mv = 0;
        b.step();
        if want.1 == Route::Usb {
            b.run(10);
            b.assert_there(want);
            continue;
        }
        assert_eq!(b.drive.lines, Lines::RECEIVE);
        b.run(10);
        let asked = want.1 != Route::Idle || want.2;
        b.assert_safe(if asked { Status::NoVio } else { Status::Idle });
        assert_eq!(b.drive.again_ms, None);
        // and up again with it, at another level
        b.vio_mv = 1800;
        b.run(60);
        b.assert_there(want);
    }
}

#[test]
fn another_vio_level_goes_through_the_safe_state() {
    for want in WANTS {
        let mut b = Board::with(want);
        b.was_safe = want.1 == Route::Idle && !want.2;
        b.vio_mv = 1800;
        b.run(60);
        b.assert_there(want);
        assert!(b.was_safe, "{want:?}");
    }
}

#[test]
fn a_lost_expander_ends_every_route() {
    for want in WANTS {
        let mut b = Board::with(want);
        b.expander = None;
        b.step();
        let asked = want.1 != Route::Idle || want.2;
        let status = if asked {
            Status::NoExpander
        } else {
            Status::Idle
        };
        b.assert_safe(status);
        assert_eq!(b.drive.again_ms, None);
        b.run(500);
        b.assert_safe(status);
        // back after its reset
        b.expander = Some(SbuOutputs::SAFE);
        b.step();
        b.run(60);
        b.assert_there(want);
    }
}

#[test]
fn a_claim_that_went_ends_the_route() {
    for want in WANTS.into_iter().filter(|w| w.0.is_some()) {
        let mut b = Board::with(want);
        b.holder = None;
        b.step();
        assert_eq!(b.drive.lines, Lines::RECEIVE, "{want:?}");
        b.run(60);
        let held = b.expander.expect("the expander answers");
        assert_eq!(held.open_drain, SbuOpenDrain::Isolated, "{want:?}");
        assert!(!held.to_usb, "{want:?}");
    }
}

#[test]
fn a_route_waits_for_its_claim() {
    let mut b = Board::at(1000);
    b.path.set_route(Holder::SbuUart, Route::PushPull(PUSH));
    b.run(10);
    b.assert_safe(Status::Idle);
    b.holder = Some(Holder::PlugSbu);
    b.run(10);
    b.assert_safe(Status::Idle);
    b.holder = Some(Holder::SbuUart);
    b.step();
    b.assert_there(WANTS[3]);
}

#[test]
fn a_switch_that_does_not_open_fails_until_the_next_request() {
    let mut b = Board::with(WANTS[5]);
    b.expander_ms = u32::MAX;
    b.ask(WANTS[3]);
    b.run(DEADLINE_MS);
    b.assert_safe(Status::Failed);
    assert_eq!(b.drive.again_ms, None);
    b.expander_ms = 2;
    b.run(60);
    b.assert_safe(Status::Failed);
    b.ask(WANTS[3]);
    b.run(10);
    b.assert_there(WANTS[3]);
}

#[test]
fn a_switch_that_does_not_close_fails() {
    let mut b = Board::at(1000);
    b.expander_ms = u32::MAX;
    b.ask(WANTS[8]);
    b.run(DEADLINE_MS);
    b.assert_safe(Status::Failed);
}

#[test]
fn an_expander_that_changes_by_itself_stops_the_drive() {
    let mut b = Board::with(WANTS[3]);
    b.expander = Some(Route::OpenDrain.outputs(true));
    b.step();
    assert_eq!(b.drive.lines, Lines::RECEIVE);
}

#[test]
fn a_line_waits_for_the_look_of_adc_read_to_end() {
    let mut b = Board::at(1000);
    b.expander = Some(Route::OpenDrain.outputs(false));
    b.expander_ms = 5;
    b.run(1);
    assert!(b.drive.adc_may_open, "idle leaves the LSF0102 to it");
    b.ask(WANTS[3]);
    assert!(!b.drive.adc_may_open, "the function wins over it");
    assert_eq!(b.drive.expander, SbuOutputs::SAFE);
    assert_eq!(b.drive.lines, Lines::RECEIVE);
}

#[test]
fn adc_read_opens_the_lines_beside_the_pull_ups() {
    let mut b = Board::at(1000);
    assert_eq!(b.path.set_pull_ups(true, None), Ok(()));
    b.run(DEADLINE_MS);
    assert_eq!(b.path.status(), Status::Ready);
    assert!(b.drive.adc_may_open, "nobody uses the lines");
    b.expander = Some(Route::OpenDrain.outputs(true));
    b.run(2 * DEADLINE_MS);
    assert_eq!(b.path.status(), Status::Ready);
}

#[test]
fn works_over_the_wrap_of_the_clock() {
    let mut b = Board::at(u32::MAX - 10);
    b.ask(WANTS[5]);
    b.run(60);
    b.assert_there(WANTS[5]);
}

#[test]
fn pull_ups_are_refused_where_they_would_hide_or_fight_the_line() {
    for (holder, route, _) in WANTS {
        let Some(h) = holder else { continue };
        let mut b = Board::with((holder, route, false));
        let taken = takes_pull_ups(holder) && route == Route::OpenDrain;
        let want = if taken { Ok(()) } else { Err(h) };
        assert_eq!(b.path.set_pull_ups(true, holder), want, "{h:?} {route:?}");
        assert_eq!(b.path.set_pull_ups(false, holder), Ok(()));
    }
}

#[test]
fn another_function_switches_the_pull_ups_off_for_good() {
    let mut b = Board::with(WANTS[1]);
    b.path.set_route(Holder::SbuUart, Route::PushPull(PUSH));
    b.path.release();
    b.run(10);
    b.assert_safe(Status::Idle);
}
