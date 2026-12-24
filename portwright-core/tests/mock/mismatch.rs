//! A connect refused for what the firmware speaks: every case says which side is older and what to update, for `pw`,
//! the Python package and a program on the library.

use portwright_core::any_line::AnyLine;
use portwright_core::mismatch::{HostProgram, Mismatch};
use portwright_core::mock::{MockDevice, MockDeviceExt as _, MockState, OtherLine, OtherProtocol};
use portwright_core::release::{FIRST_FLASH_COMMAND, UPDATE_COMMAND};
use portwright_core::{Dongle, Error};

fn mismatch(refused: Option<Error>) -> Mismatch {
    match refused {
        Some(Error::Mismatch(mismatch)) => mismatch,
        other => panic!("{other:?}"),
    }
}

/// The refusal of a firmware with `protocol`, the same for the generated client and the dynamic one of an update.
async fn refused_protocol(path: &str, protocol: OtherProtocol) -> Mismatch {
    let mock = MockDevice::start_other_protocol(path, MockState::default(), protocol);
    let typed = Dongle::open_entry(mock.entry()).await.err();
    assert_eq!(
        typed.as_ref().and_then(Error::kind_name),
        Some("incompatible")
    );
    let typed = mismatch(typed);
    assert_eq!(
        typed,
        mismatch(AnyLine::open_entry(mock.entry()).await.err())
    );
    typed
}

/// `text` has each of `parts`.
fn assert_says(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "{part:?} is not in {text:?}");
    }
}

#[tokio::test]
async fn an_older_protocol_needs_the_boot_button() {
    let refused = refused_protocol("core/mismatch/older", OtherProtocol::Older).await;
    let Mismatch::Protocol(versions) = &refused else {
        panic!("{refused:?}");
    };
    assert!(versions.is_older);
    for (program, name) in [
        (HostProgram::Pw, "too old for this pw"),
        (
            HostProgram::PythonPackage,
            "too old for this portwright package",
        ),
        (HostProgram::Library, "too old for this program"),
    ] {
        let text = refused.text(program);
        assert_says(
            &text,
            &[
                name,
                "link generation 1",
                "hold the button",
                FIRST_FLASH_COMMAND,
                "revision A",
            ],
        );
        // no client reaches it, so an update over USB cannot be the advice
        assert!(!text.contains(&format!("`{UPDATE_COMMAND}`")), "{text}");
    }
}

#[tokio::test]
async fn a_newer_protocol_needs_a_newer_host() {
    let refused = refused_protocol("core/mismatch/newer", OtherProtocol::Newer).await;
    for (program, name, update) in [
        (HostProgram::Pw, "newer than this pw", ": update pw"),
        (
            HostProgram::PythonPackage,
            "newer than this portwright package",
            ": update the Python package portwright",
        ),
    ] {
        let text = refused.text(program);
        assert_says(&text, &[name]);
        assert!(text.ends_with(update), "{text}");
    }
}

#[tokio::test]
async fn a_firmware_from_before_the_hello_needs_the_boot_button() {
    let refused = refused_protocol("core/mismatch/hello", OtherProtocol::BeforeHello).await;
    assert!(
        matches!(&refused, Mismatch::Protocol(v) if v.is_older),
        "{refused:?}"
    );
    assert_says(
        &refused.text(HostProgram::Pw),
        &["too old for this pw", "hold the button"],
    );
}

#[tokio::test]
async fn an_unreadable_answer_names_no_older_side() {
    let refused = refused_protocol("core/mismatch/unreadable", OtherProtocol::Unreadable).await;
    assert!(
        matches!(refused, Mismatch::Unreadable { len: 8, .. }),
        "{refused:?}"
    );
    assert_says(
        &refused.text(HostProgram::Pw),
        &[
            "cannot tell which side is older",
            "update pw first",
            FIRST_FLASH_COMMAND,
        ],
    );
    assert_says(
        &refused.text(HostProgram::PythonPackage),
        &["update the Python package portwright first"],
    );
}

#[tokio::test]
async fn another_wire_line_names_the_older_side() {
    for (line, path, says) in [
        (
            OtherLine::Previous,
            "core/mismatch/line-before",
            [
                "an older line than this portwright package",
                "which works on any line",
            ],
        ),
        (
            OtherLine::Next,
            "core/mismatch/line-after",
            [
                "a newer line than this portwright package",
                "update the Python package portwright",
            ],
        ),
    ] {
        let mock = MockDevice::start_other_line(path, MockState::default(), line);
        let refused = mismatch(mock.open().await.err());
        assert!(matches!(refused, Mismatch::WireLine(_)), "{refused:?}");
        assert_says(&refused.text(HostProgram::PythonPackage), &says);
    }
}
