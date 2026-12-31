use super::filter::{EXTENDED_FILTERS, HwAction, HwFilters, HwMatch, STANDARD_FILTERS};
use super::*;
use shrink_wrap::prelude::U4;
use ww_can_bus::{
    Baud, CanId, Filter, FilterAction, FilterConfig, FilterMatch, NonMatching, Share,
};

fn rate(bit_s: u32, sample_point: u16) -> Timing {
    Timing::Rate {
        rate: Baud::from_parts(Prefix::Unit, NumericValue::U32(bit_s)),
        sample_point: Share::try_new(sample_point).unwrap(),
    }
}

fn config(nominal: u32, data: Option<u32>) -> CanConfig {
    CanConfig {
        mode: Mode::Normal,
        nominal: rate(nominal, 800),
        fd: data.map(|r| FdConfig {
            data: rate(r, 800),
            tdc: Tdc::Auto,
            iso: true,
        }),
        ..HwConfig::OFF.to_config(Mode::Normal)
    }
}

fn invalid(cause: Cause) -> Result<HwConfig, ConfigError> {
    Err(ConfigError::Invalid(cause))
}

#[test]
fn the_usual_rates_are_exact() {
    for r in [
        10_000, 20_000, 50_000, 125_000, 250_000, 500_000, 800_000, 1_000_000,
    ] {
        let bt = rate_segments(CLOCK_HZ, r, 800, &NOMINAL).unwrap();
        assert_eq!(bit_rate(&bt), r);
        assert!(permille(&bt).abs_diff(800) <= 10, "{r}: {bt:?}");
        check_segments(&bt, &NOMINAL).unwrap();
    }
    for r in [
        1_000_000, 2_000_000, 2_500_000, 4_000_000, 5_000_000, 8_000_000,
    ] {
        let bt = rate_segments(CLOCK_HZ, r, 800, &DATA).unwrap();
        assert_eq!(bit_rate(&bt), r);
        check_segments(&bt, &DATA).unwrap();
    }
    // 3 Mbit/s does not divide 40 MHz
    assert_eq!(rate_segments(CLOCK_HZ, 3_000_000, 800, &DATA), None);
    for (r, sp) in [(0, 800), (500_000, 0), (500_000, 1_000), (u32::MAX, 800)] {
        assert_eq!(rate_segments(CLOCK_HZ, r, sp, &NOMINAL), None);
    }
}

/// Offset at the data sample point and no filter window, as `FDCAN_TDCR` takes them, in clock periods of 25 ns.
#[test]
fn delay_compensation_sits_at_the_data_sample_point() {
    for (data, prescaler, sample_point, offset) in [
        (1_000_000, 1, 800, 32),
        (2_000_000, 1, 800, 16),
        (4_000_000, 1, 800, 8),
        (5_000_000, 1, 750, 6),
        (8_000_000, 1, 800, 4),
    ] {
        let hw = resolve(Port::Plug, &config(1_000_000, Some(data))).unwrap();
        let phase = hw.data.unwrap();
        assert_eq!(phase.timing.prescaler.get(), prescaler, "{data}");
        assert_eq!(permille(&phase.timing), sample_point, "{data}");
        assert_eq!(phase.tdc, Some((offset, 0)), "{data}");
        let bit = CLOCK_HZ / data;
        assert_eq!(u32::from(offset) * 1_000 / bit, u32::from(sample_point));
    }
}

#[test]
fn a_refused_pair_has_a_sample_point_that_fits() {
    let fit = |nominal, data| {
        let bt = rate_segments(CLOCK_HZ, nominal, 800, &NOMINAL).unwrap();
        fitting_data_sample_point(&bt, data, 800)
    };
    assert_eq!(fit(500_000, 8_000_000), Some(600));
    assert_eq!(fit(500_000, 2_000_000), Some(800), "nothing to change");
    assert_eq!(fit(125_000, 5_000_000), None);
    assert_eq!(fit(500_000, 3_000_000), None, "no such rate");
}

#[test]
fn the_answer_configures_the_same_again() {
    for (nominal, data) in [
        (500_000, None),
        (500_000, Some(2_000_000)),
        (1_000_000, Some(5_000_000)),
    ] {
        let hw = resolve(Port::Plug, &config(nominal, data)).unwrap();
        assert_eq!(resolve(Port::Plug, &hw.to_config(hw.mode)), Ok(hw));
    }
    let off = HwConfig::OFF.to_config(Mode::Off);
    assert_eq!(resolve(Port::Header, &off), Ok(HwConfig::OFF));
    assert_eq!(bit_rate(&HwConfig::OFF.nominal), 500_000);
}

#[test]
fn refused_rates_say_why() {
    let plug = |n, d| resolve(Port::Plug, &config(n, d));
    let header = |n, d| resolve(Port::Header, &config(n, d));
    assert_eq!(plug(333_333, None), invalid(Cause::CanBitRate));
    assert_eq!(plug(125_000, Some(5_000_000)), invalid(Cause::CanTolerance));
    assert_eq!(
        header(500_000, Some(4_000_000)),
        invalid(Cause::CanLineRate)
    );
    assert!(header(500_000, Some(2_500_000)).is_ok());
    assert!(plug(1_000_000, Some(8_000_000)).is_ok());
    // the same rates with an earlier data sample point: a longer jump
    assert_eq!(plug(500_000, Some(8_000_000)), invalid(Cause::CanTolerance));
    let mut early = config(500_000, Some(8_000_000));
    early.fd.as_mut().unwrap().data = rate(8_000_000, 600);
    assert!(resolve(Port::Plug, &early).is_ok());
    // no second clock in the internal loopback
    let loopback = CanConfig {
        mode: Mode::InternalLoopback,
        ..config(125_000, Some(5_000_000))
    };
    let hw = resolve(Port::Plug, &loopback).unwrap();
    assert_eq!(
        with_mode(&hw, Mode::Normal),
        invalid(Cause::CanTolerance),
        "nor a way around it"
    );
}

#[test]
fn segments_and_delay_compensation_are_checked() {
    let ok = BitTiming {
        prescaler: Prescaler::new(1),
        seg1: Fixed::new(13),
        seg2: Fixed::new(6),
        sjw: Fixed::new(6),
    };
    check_segments(&ok, &DATA).unwrap();
    for bad in [
        BitTiming {
            prescaler: Prescaler::new(0),
            ..ok
        },
        BitTiming {
            prescaler: Prescaler::new(33),
            ..ok
        },
        BitTiming {
            seg1: Fixed::new(33),
            ..ok
        },
        BitTiming {
            seg2: Fixed::new(0),
            ..ok
        },
        BitTiming {
            seg2: Fixed::new(17),
            ..ok
        },
        BitTiming {
            sjw: Fixed::new(0),
            ..ok
        },
        BitTiming {
            sjw: Fixed::new(7),
            ..ok
        },
    ] {
        assert!(check_segments(&bad, &DATA).is_err(), "{bad:?}");
    }
    let with = |prescaler, tdc| {
        let fd = FdConfig {
            data: Timing::Segments(BitTiming {
                prescaler: Prescaler::new(prescaler),
                ..ok
            }),
            tdc,
            iso: true,
        };
        resolve_fd(Port::Plug, &fd).map(|d| d.tdc)
    };
    let manual = |offset| Tdc::Manual {
        offset: Fixed::new(offset),
        filter: None,
    };
    assert_eq!(with(1, Tdc::Auto), Ok(Some((14, 0))));
    assert_eq!(with(4, Tdc::Auto), Ok(None));
    assert_eq!(with(1, manual(127)), Ok(Some((127, 0))));
    let refused = Err(ConfigError::Invalid(Cause::CanTdc));
    assert_eq!(with(1, manual(128)), refused);
    assert_eq!(with(4, manual(20)), refused);
}

#[test]
fn what_the_controller_lacks_is_unsupported() {
    let base = config(500_000, None);
    for mode in [Mode::Test, Mode::Sleep] {
        let c = CanConfig {
            mode,
            ..base.clone()
        };
        assert_eq!(resolve(Port::Plug, &c), Err(ConfigError::Unsupported));
    }
    let o = base.options;
    for options in [
        Options {
            presume_ack: true,
            ..o
        },
        Options {
            triple_sample: true,
            ..o
        },
        Options {
            tx_order: TxOrder::Priority,
            ..o
        },
        Options {
            rx_overflow: RxOverflow::KeepNewest,
            ..o
        },
        Options {
            edge_filtering: true,
            ..o
        },
        Options {
            wake_on_bus: true,
            ..o
        },
    ] {
        let c = CanConfig {
            options,
            ..base.clone()
        };
        assert_eq!(resolve(Port::Plug, &c), Err(ConfigError::Unsupported));
    }
}

#[test]
fn a_port_that_may_not_drive_listens() {
    use trim::Clock;
    let permit = |clock, target_powered| Permit {
        clock,
        target_powered,
    };
    for mode in [Mode::Normal, Mode::Restricted, Mode::ExternalLoopback] {
        assert_eq!(effective(mode, permit(Clock::Locked, true)), mode);
        assert_eq!(effective(mode, permit(Clock::Held, true)), mode);
        let lost = permit(Clock::Lost, true);
        assert_eq!(effective(mode, lost), Mode::ListenOnly);
        assert_eq!(lost.check(mode), Err(Silenced::Clock));
        let unpowered = permit(Clock::Locked, false);
        assert_eq!(effective(mode, unpowered), Mode::ListenOnly);
        assert_eq!(unpowered.check(mode), Err(Silenced::TargetUnpowered));
    }
    for mode in [
        Mode::Off,
        Mode::Config,
        Mode::ListenOnly,
        Mode::InternalLoopback,
    ] {
        assert_eq!(effective(mode, permit(Clock::Lost, false)), mode);
    }
}

fn id(raw: u32, extended: bool) -> CanId {
    if extended {
        CanId::extended(raw).unwrap()
    } else {
        CanId::standard(raw as u16).unwrap()
    }
}

fn frame(kind: FrameKind, data: &[u8]) -> Frame<'_> {
    Frame {
        id: id(0x123, false),
        kind,
        data: MaxLen::new_unchecked(RefVec::Slice { slice: data }),
    }
}

#[test]
fn a_planned_frame_brings_the_bytes_that_go_on_the_bus() {
    let classic = resolve(Port::Plug, &config(500_000, None)).unwrap();
    let fd = resolve(Port::Plug, &config(500_000, Some(2_000_000))).unwrap();
    let kind = FrameKind::Fd {
        brs: true,
        esi: false,
    };
    let plan = |f: &Frame<'_>, hw| tx_plan(f, hw, Mode::Normal);
    for len in [0, 1, 8] {
        let sent = plan(&frame(FrameKind::Data, &[7; 8][..len]), &classic).unwrap();
        assert_eq!(sent.data(), &[7; 8][..len]);
        assert_eq!(
            (usize::from(sent.bus_len()), sent.is_remote()),
            (len, false)
        );
    }
    let padded = plan(&frame(kind, &[7; 13]), &fd).unwrap();
    assert_eq!(padded.bus_len(), 16);
    assert_eq!(padded.data(), [&[7; 13][..], &[0; 3]].concat());
    assert_eq!(plan(&frame(kind, &[7; 64]), &fd).unwrap().data(), [7; 64]);
    assert_eq!(plan(&frame(kind, &[7; 65]), &fd), Err(TxReject::BadLength));
    let remote = FrameKind::Remote {
        len: U4::new(5).unwrap(),
    };
    let sent = plan(&frame(remote, &[]), &classic).unwrap();
    assert_eq!((sent.bus_len(), sent.data()), (5, &[][..]));
    assert!(sent.is_remote());
    assert_eq!(
        plan(&frame(remote, &[7]), &classic),
        Err(TxReject::BadLength)
    );
}

#[test]
fn frames_are_planned_or_rejected() {
    let classic = resolve(Port::Plug, &config(500_000, None)).unwrap();
    let fd = resolve(Port::Plug, &config(500_000, Some(2_000_000))).unwrap();
    let kind = FrameKind::Fd {
        brs: true,
        esi: false,
    };
    let plan = |f: &Frame<'_>, hw| tx_plan(f, hw, Mode::Normal);
    assert_eq!(plan(&frame(kind, &[0; 13]), &classic), Err(TxReject::FdOff));
    assert_eq!(
        plan(&frame(FrameKind::Data, &[0; 9]), &fd),
        Err(TxReject::BadLength)
    );
    assert_eq!(
        tx_plan(&frame(FrameKind::Data, &[]), &fd, Mode::ListenOnly),
        Err(TxReject::Mode)
    );
    assert_eq!(fd_len(64), Some(64));
    assert_eq!(fd_len(65), None);
}

fn fifo(index: u8) -> FilterAction {
    FilterAction::Fifo {
        fifo: ww_can_bus::FifoIndex::new(index),
        high_priority: false,
    }
}

fn list(filters: &[Filter]) -> FilterConfig<'_> {
    FilterConfig {
        filters: MaxLen::new_unchecked(RefVec::Slice { slice: filters }),
        non_matching_standard: NonMatching::Reject,
        non_matching_extended: NonMatching::Accept {
            fifo: ww_can_bus::FifoIndex::new(1),
        },
        reject_remote: true,
    }
}

fn exact(raw: u32, extended: bool, action: FilterAction) -> Filter {
    Filter {
        matching: FilterMatch::Exact(id(raw, extended)),
        action,
    }
}

#[test]
fn filters_keep_the_hosts_order() {
    let filters = [
        exact(0x100, false, fifo(0)),
        exact(0x1000, true, FilterAction::Reject),
        exact(0x200, false, fifo(1)),
    ];
    let mut hw = HwFilters::ACCEPT_ALL;
    hw.fill(&list(&filters)).unwrap();
    assert_eq!(hw.standard[0].unwrap().matching, HwMatch::Exact(0x100));
    assert_eq!(hw.extended[0].unwrap().action, HwAction::Reject);
    assert_eq!(hw.standard[2], None);
    assert_eq!(
        (hw.non_matching_standard, hw.non_matching_extended),
        (None, Some(1))
    );
    assert!(hw.reject_remote);
    let host = |extended, element| hw.host_index(extended, element).map(|i| i.get().0);
    assert_eq!(host(false, 1), Some(2));
    assert_eq!(host(true, 0), Some(1));
    assert_eq!(host(false, 2), None);
    assert_eq!(host(true, 200), None);
}

#[test]
fn filters_refused() {
    let mut hw = HwFilters::ACCEPT_ALL;
    let range = |from, to| Filter {
        matching: FilterMatch::Range { from, to },
        action: fifo(0),
    };
    let wide = Filter {
        matching: FilterMatch::Mask {
            id: id(1, false),
            mask: shrink_wrap::prelude::U29::new(0xFFF).unwrap(),
        },
        action: fifo(0),
    };
    for bad in [
        exact(1, false, fifo(2)),
        range(id(5, false), id(4, false)),
        range(id(5, false), id(6, true)),
        wide,
    ] {
        let refused = Err(ConfigError::Invalid(Cause::CanFilter));
        assert_eq!(hw.fill(&list(&[bad])), refused, "{bad:?}");
    }
    for (extended, max) in [(false, STANDARD_FILTERS), (true, EXTENDED_FILTERS)] {
        let many = [exact(1, extended, fifo(0)); STANDARD_FILTERS + 1];
        let many = &many[..=max];
        hw.fill(&list(&many[1..])).unwrap();
        let max = max as u16;
        assert_eq!(hw.fill(&list(many)), Err(ConfigError::OutOfFilters { max }));
    }
}

#[test]
fn error_states() {
    let s = |mode, hw| status(mode, hw, protocol_error(3), None).state;
    let bad = HwState {
        bus_off: true,
        passive: true,
        warning: true,
        tec: 248,
        rec: 0,
    };
    assert_eq!(s(Mode::Off, bad), ErrorState::Stopped);
    assert_eq!(s(Mode::Normal, bad), ErrorState::BusOff);
    assert_eq!(
        s(
            Mode::Normal,
            HwState {
                bus_off: false,
                ..bad
            }
        ),
        ErrorState::Passive
    );
    assert_eq!(s(Mode::Normal, HwState::default()), ErrorState::Active);
    assert_eq!(protocol_error(7), None);
    assert_eq!(activity(3), Activity::Transmitting);
}

#[test]
fn the_counters_give_the_error_state() {
    let state = |tec, rec, rec_passive| {
        let hw = HwState::of_counters(false, tec, rec, rec_passive);
        status(Mode::Normal, hw, None, None).state
    };
    assert_eq!(state(95, 95, false), ErrorState::Active);
    assert_eq!(state(96, 0, false), ErrorState::Warning);
    assert_eq!(state(0, 96, false), ErrorState::Warning);
    assert_eq!(state(128, 0, false), ErrorState::Passive);
    // the receive counter stops at 127, and one bit says that it passed it
    assert_eq!(state(0, 127, false), ErrorState::Warning);
    assert_eq!(state(0, 127, true), ErrorState::Passive);
    let off = HwState::of_counters(true, 0, 0, false);
    assert_eq!(
        status(Mode::Normal, off, None, None).state,
        ErrorState::BusOff
    );
}
