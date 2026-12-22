//! `uart[0]` as a serial port of the computer (API-20): who has the UART, and what the terminal shows.

use super::*;

/// 9600 baud, 7 data bits, even parity, 2 stop bits.
const LINE_9600_7E2: [u8; 7] = [0x80, 0x25, 0, 0, 2, 2, 7];
/// 1.5 stop bits.
const LINE_UNSUPPORTED: [u8; 7] = [0x00, 0xC2, 0x01, 0, 1, 0, 8];

const ACM: SbuFunction = SbuFunction::Uart {
    owner: UartOwner::Acm,
};
const WIRE_WEAVER: SbuFunction = SbuFunction::Uart {
    owner: UartOwner::WireWeaver,
};

/// A dongle at VIO 3.3 V with VBUS on the plug: the UART drives.
async fn ready(path: &str) -> (MockDevice, Dongle) {
    let mock = MockDevice::start(path);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let on = VbusMode::ForceOn {
        max_voltage: mv(5_500),
    };
    dongle.plug().set_vbus_mode(on).await.unwrap();
    (mock, dongle)
}

fn assert_held_by_acm(e: Error) {
    let text = e.to_string();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    assert!(text.contains("uart[0] serial port"), "{text}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_owns_the_free_uart() {
    let (mock, dongle) = ready("serial/owner").await;
    mock.with(|s| s.serial_open()).await;
    assert_eq!(dongle.sbu().function().await.unwrap(), ACM);
    let echo = mock.with(|s| {
        s.serial_send(b"hello");
        s.serial_read()
    });
    assert_eq!(echo.await, "hello");

    let uart = dongle.uart(Side::Plug);
    assert_held_by_acm(uart.open(plug_line(true)).await.err().unwrap());
    assert_held_by_acm(uart.send_break(ms(10)).await.unwrap_err());

    mock.with(|s| s.serial_close()).await;
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    uart.open(plug_line(true)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_never_takes_the_uart_from_a_client() {
    let (mock, dongle) = ready("serial/in-use").await;
    let (_, port) = dongle.uart(Side::Plug).open(plug_line(true)).await.unwrap();
    let shown = mock.with(|s| {
        s.serial_open();
        s.serial_send(b"lost");
        s.serial_read()
    });
    let shown = shown.await;
    assert!(shown.contains("The SBU lines are in use"), "{shown}");
    assert_eq!(dongle.sbu().function().await.unwrap(), WIRE_WEAVER);

    // free again: only another open takes it
    drop(port);
    dongle.sbu().release().await.unwrap();
    assert_eq!(mock.with(|s| s.serial_read()).await, "");
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    mock.with(|s| {
        s.serial_close();
        s.serial_open();
    })
    .await;
    assert_eq!(dongle.sbu().function().await.unwrap(), ACM);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_terminal_waits_for_vio() {
    let mock = MockDevice::start("serial/vio");
    let dongle = mock.open().await.unwrap();
    let shown = mock.with(|s| {
        s.serial_open();
        s.serial_read()
    });
    let shown = shown.await;
    assert_eq!(shown.matches("[portwright]").count(), 1, "{shown}");
    assert!(shown.contains("VIO is off"), "{shown}");
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);

    dongle.vio().set_level(mv(1_800)).await.unwrap();
    // it has the UART now; the target has no power, which it says once
    let shown = mock.with(|s| s.serial_read()).await;
    assert!(shown.contains("The target has no power"), "{shown}");
    assert_eq!(dongle.sbu().function().await.unwrap(), ACM);
    let parked = mock.with(|s| {
        s.serial_send(b"nothing is driven");
        s.serial_read()
    });
    assert_eq!(parked.await, "");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_ends_the_session_of_a_terminal() {
    let (mock, dongle) = ready("serial/release").await;
    mock.with(|s| s.serial_open()).await;
    dongle.sbu().release().await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    let shown = mock.with(|s| s.serial_read()).await;
    assert!(shown.contains("The SBU lines were released"), "{shown}");
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_monitor_follows_the_session_of_a_terminal() {
    let (mock, dongle) = ready("serial/monitor").await;
    mock.with(|s| {
        s.serial_open();
        s.serial_set_line(LINE_9600_7E2);
    })
    .await;
    let asked = ww_uart::MonitorConfig {
        baud_rate: ww_si::Baud::new(Prefix::Unit, 115_200u32),
        data_bits: ww_uart::DataBits::Eight,
        parity: ww_uart::Parity::None,
        stop_bits: ww_uart::StopBits::Stop1,
        io_level: None,
        idle_chars: ww_si::Fixed::new(1),
    };
    let (config, mut monitor) = dongle.uart(Side::Plug).monitor(asked).await.unwrap();
    // the terminal's line stays
    assert_eq!(config.baud_rate, ww_si::Baud::base(9_600u32));
    assert_eq!(config.parity, ww_uart::Parity::Even);
    assert_eq!(dongle.sbu().function().await.unwrap(), ACM);

    mock.with(|s| s.serial_send(b"ping")).await;
    let mut lines = Vec::new();
    while lines.len() < 2 {
        let event = tokio::time::timeout(Duration::from_secs(5), monitor.recv_event())
            .await
            .expect("both directions are copied")
            .unwrap();
        if let wire_weaver_client::StreamEvent::Item { value, .. } = event {
            lines.push((value.line, value.chunk.bytes.into_inner()));
        }
    }
    assert_eq!(
        lines,
        [
            (ww_uart::MonitorLine::B, b"ping".to_vec()),
            (ww_uart::MonitorLine::A, b"ping".to_vec()),
        ]
    );

    // the terminal goes, the monitor stays
    mock.with(|s| s.serial_close()).await;
    assert_eq!(dongle.sbu().function().await.unwrap(), WIRE_WEAVER);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unsupported_line_is_refused_and_a_break_goes_out() {
    let (mock, _dongle) = ready("serial/line").await;
    let (shown, breaks) = mock
        .with(|s| {
            s.serial_open();
            s.serial_set_line(LINE_UNSUPPORTED);
            s.serial_break(Some(250));
            (s.serial_read(), s.plug_breaks.clone())
        })
        .await;
    assert!(shown.contains("Line setting not supported"), "{shown}");
    assert_eq!(breaks, [250]);
}
