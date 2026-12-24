//! Boards as they come from assembly (CLI-82): each has a simulated STM32G0B1 with an empty flash in its ROM
//! bootloader ([SimG0Board]) and a mock dongle that shows up once the chip runs what was written.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use portwright_board::boot::{BootWord, Entry};
use wire_weaver_client::follow::Bus;
use wire_weaver_client::{DeviceInfo, UsbDevice, UsbId, UsbPath};
/// What cuts a request of a board's chip short ([SimG0Board::fail_at]).
pub use ww_boot_rom::sim::Fault;
use ww_boot_rom::sim::{Running, SimG0Board};
use ww_stm32_dfu::proto::{ROM_DFU_PID, ST_VID};

use super::boot_page::{self, Outcome};
use super::rom::uid_words;
use super::{MockDevice, MockDeviceExt as _, MockState};
use crate::device::DeviceEntry;
use crate::first_flash::Site;
use crate::{Error, Result};

/// The bus the simulated boards are on, as in [super::BENCH_USB_PATH].
const BUS_ID: &str = "3";

/// Simulated boards on one USB hub, a cheap handle: clones are the same boards.
#[derive(Clone, Debug, Default)]
pub struct SimBoards(Arc<Vec<SimBoard>>);

struct SimBoard {
    chip: SimG0Board,
    /// The firmware of [super::release::mock_firmware_elf], off the bus while the chip does not run it.
    mock: Arc<MockDevice>,
    usb_path: UsbPath,
    /// Reboot requests of the firmware the chip has followed.
    reboots: AtomicUsize,
    boot: Mutex<Boot>,
}

/// What the boot page of a simulated chip has done.
#[derive(Default)]
struct Boot {
    word: BootWord,
    /// The firmware runs since the chip was looked at last. A power cycle in between goes unseen: the flash is the same,
    /// and so is the decision.
    is_running: bool,
}

impl std::fmt::Debug for SimBoard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimBoard")
            .field("serial", &self.chip.rom().serial())
            .field("running", &self.chip.running())
            .finish_non_exhaustive()
    }
}

impl SimBoards {
    /// Blank boards at ports 1, 2, ... of hub 3-2, each with the path of its mock (unique in the process) and what
    /// the dongle on it is once it runs a firmware. Every chip has an id, and so a serial number, of its own.
    pub fn blank(boards: impl IntoIterator<Item = (String, MockState)>) -> Self {
        let boards = (1u8..).zip(boards).map(|(port, (path, mut state))| {
            state.uid[0] = state.uid[0].wrapping_add(port - 1);
            let chip = SimG0Board::blank(uid_words(state.uid));
            state.serial = chip.rom().serial();
            SimBoard {
                chip,
                mock: Arc::new(MockDevice::start_with(&path, state)),
                usb_path: UsbPath::new(BUS_ID, &[2, port]).expect("a path of two ports"),
                reboots: AtomicUsize::new(0),
                boot: Mutex::default(),
            }
        });
        SimBoards(Arc::new(boards.collect()))
    }

    /// The dongles the boards become, running or not.
    pub fn mocks(&self) -> Vec<Arc<MockDevice>> {
        self.0.iter().map(|b| b.mock.clone()).collect()
    }

    /// The chip of board `nth`: its option bytes, power cuts, lost links.
    pub fn chip(&self, nth: usize) -> Option<&SimG0Board> {
        self.0.get(nth).map(|b| &b.chip)
    }

    /// What board `nth` does now, its boot page asked.
    pub async fn running(&self, nth: usize) -> Option<Running> {
        Some(self.0.get(nth)?.now().await)
    }

    /// The boards that run a firmware, as a listing shows dongles.
    pub async fn dongles(&self) -> Vec<DeviceEntry> {
        let mut dongles = vec![];
        for board in self.0.iter() {
            if board.now().await == Running::Flash {
                let mut entry = board
                    .mock
                    .bench_entry_at(&crate::device::usb_path(&board.usb_path))
                    .await;
                entry.index = dongles.len();
                dongles.push(entry);
            }
        }
        dongles
    }
}

impl SimBoard {
    /// What the chip does now, after the firmware's reboot requests and the boot page's decision; a firmware it runs
    /// tells the version, the variant and the boot page written.
    async fn now(&self) -> Running {
        let reboots = self.mock.with(|s| s.reboots.len()).await;
        if self.reboots.swap(reboots, Ordering::Relaxed) < reboots {
            self.chip.enter_bootloader();
        }
        let running = self.chip.running();
        let started = {
            // Poison is ignored: a test that panicked with the lock held has failed already
            let mut boot = self.boot.lock().unwrap_or_else(PoisonError::into_inner);
            if running != Running::Flash {
                boot.is_running = false;
                return running;
            }
            if boot.is_running {
                return running;
            }
            let outcome = boot_page::start(self.chip.rom(), Entry::Jump, &mut boot.word);
            boot.is_running = outcome != Outcome::Rom;
            outcome
        };
        let Outcome::Firmware(firmware) = started else {
            self.chip.enter_bootloader();
            return Running::Bootloader;
        };
        let page = boot_page::page_in(self.chip.rom());
        self.mock.with(move |s| s.boot_page = page).await;
        if let Some(f) = firmware
            && let Some(mock) = super::running(self.mock.path())
        {
            mock.boot(f.version, f.variant).await;
        }
        running
    }

    fn info(&self, running: Running) -> Option<DeviceInfo> {
        let (vid, pid, manufacturer, product, api) = match running {
            Running::Bootloader => (
                ST_VID,
                ROM_DFU_PID,
                "STMicroelectronics",
                "STM32  BOOTLOADER",
                None,
            ),
            Running::Flash => (
                crate::device::USB_VID,
                crate::device::USB_PID,
                "vhrd.tech",
                "portwright",
                Some(wire_weaver_client::ApiInfo {
                    gid: crate::device::API_GID.into(),
                    version: semver::Version::new(0, 0, 0),
                    signature: wire_weaver_client::ww_version::ApiHashOwned { hash: vec![] },
                    short_name: None,
                    board: None,
                }),
            ),
            Running::Crashed | Running::Locked | Running::Off => return None,
        };
        Some(DeviceInfo {
            location: format!("sim {vid:04x}:{pid:04x}"),
            manufacturer: manufacturer.into(),
            product: product.into(),
            serials: vec![self.chip.rom().serial()],
            user_label: String::new(),
            api,
            usb: Some(UsbDevice {
                id: UsbId::new(vid, pid),
                serial: None,
                path: Some(self.usb_path.clone()),
            }),
        })
    }
}

impl Bus for SimBoards {
    async fn list(&mut self) -> anyhow::Result<Vec<DeviceInfo>> {
        let mut listed = vec![];
        for board in self.0.iter() {
            listed.extend(board.info(board.now().await));
        }
        Ok(listed)
    }
}

impl Site for SimBoards {
    type Io = SimG0Board;

    async fn open(&self, serial: &str) -> std::result::Result<SimG0Board, ww_stm32_dfu::Error> {
        self.0
            .iter()
            .find(|b| b.chip.rom().serial() == serial && b.chip.running() == Running::Bootloader)
            .map(|b| b.chip.clone())
            .ok_or_else(|| ww_stm32_dfu::Error::Other(format!("no STM32 DFU device {serial}")))
    }

    async fn dongle(&self, serial: &str) -> Result<DeviceEntry> {
        self.dongles()
            .await
            .into_iter()
            .find(|e| e.serial == serial)
            .ok_or_else(|| Error::NoDevice(format!("{serial} runs no firmware")))
    }
}
