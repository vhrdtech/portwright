//! The target's signal level on the plug SBU lines of the mock (FW-109), on the firmware's own rules
//! (`portwright_board::vio::target`): `vio.detect`, and the measurement `uart[0]` makes before it drives. A measurement
//! takes no time here, and the lines are always steady.

use portwright_api::{Cause, TargetState};
use portwright_board::pins::{Denied, Holder};
use portwright_board::vio::target::{DETECT_VIO_MV, Lines, Target};
use wire_weaver::CommonError;

use super::server::{expander_refused, no_vio};
use super::{MockState, PlugUart, Supply, VioFault, common_error, sbu_holder};

/// The functions on the header lines at VIO that keep `vio.detect` from changing it, as in the firmware.
const HEADER: [Holder; 3] = [
    Holder::HeaderI2c,
    Holder::HeaderGpioH1H2,
    Holder::HeaderGpioH3,
];

/// The target on the plug's SBU lines and what the mock measured of it.
#[derive(Clone, Debug)]
pub struct PlugTarget {
    /// The voltages in mV the target holds SBU1 and SBU2 at, over what the scene's board does. `None` leaves them to
    /// the scene.
    pub lines_mv: Option<[u16; 2]>,
    /// `vio.target`.
    measured: Target,
    /// `measured` changed since [`Self::take_changed`].
    changed: bool,
    /// The VIO at which `uart[0]` was let drive, mV: it does not measure again while it drives.
    passed_mv: Option<u16>,
    /// `uart[0]` does not drive: the target is below VIO.
    low: bool,
}

impl Default for PlugTarget {
    fn default() -> Self {
        Self {
            lines_mv: None,
            measured: Target::NOT_MEASURED,
            changed: false,
            passed_mv: None,
            low: false,
        }
    }
}

impl PlugTarget {
    /// The last measurement.
    pub(super) fn measured(&self) -> Target {
        self.measured
    }

    /// Whether the measurement changed since the last call.
    pub(super) fn take_changed(&mut self) -> bool {
        core::mem::take(&mut self.changed)
    }

    /// `uart[0]` does not drive: the target is below VIO.
    pub(super) fn is_low(&self) -> bool {
        self.low
    }

    /// `uart[0]` measures again before it drives.
    fn forget_uart(&mut self) {
        self.passed_mv = None;
        self.low = false;
    }

    /// `uart[0]` was configured: nothing is known of the target before the port measured.
    pub(super) fn start_uart(&mut self) {
        self.forget_uart();
        self.publish(Target::NOT_MEASURED);
    }

    /// A reset of the dongle: nothing is measured, the target stays as it is.
    pub(super) fn reset(&mut self) {
        self.start_uart();
    }

    fn publish(&mut self, target: Target) {
        self.changed |= self.measured != target;
        self.measured = target;
    }
}

impl MockState {
    /// The lines as the ADC reads them without the dongle's pull-ups.
    fn target_lines(&self) -> Lines {
        let [sbu1_mv, sbu2_mv] = self.sbu_target_v().map(|v| (v * 1e3).round() as u16);
        Lines { sbu1_mv, sbu2_mv }
    }

    /// Measures before `uart[0]` drives: once for a port and a VIO, and again while the target is below VIO.
    pub(super) fn check_uart_level(&mut self) {
        let wants_to_drive = sbu_holder(self.sbu_function) == Some(Holder::SbuUart)
            && matches!(
                self.plug_uart,
                PlugUart::Port { mode, .. } if mode != ww_uart::Mode::HighZ
            )
            && !self.plug_uart_parked();
        let vio_mv = self.line_mv();
        // a firmware with a fixed VIO is from before the measurement
        if !wants_to_drive
            || vio_mv == 0
            || self.expander_down
            || self.vio_supply == Supply::Fixed
        {
            self.target.forget_uart();
            return;
        }
        if self.target.passed_mv == Some(vio_mv) {
            return;
        }
        let target = Target::at_vio(self.target_lines(), vio_mv);
        self.target.low = target.state == TargetState::BelowVio;
        self.target.passed_mv = (!self.target.low).then_some(vio_mv);
        self.target.publish(target);
    }

    /// `vio.detect`: measures at VIO 3.3 V and leaves VIO at the level found, or where it was.
    pub(super) fn detect_target(&mut self) -> Result<Target, CommonError<'static, Cause>> {
        let claims = self.claims_now();
        let holder = sbu_holder(self.sbu_function)
            .or_else(|| HEADER.into_iter().find(|h| claims.holds_any(*h)));
        if let Some(by) = holder {
            return Err(common_error(Denied::InUse(by)));
        }
        if self.vio_busy_reads != 0 {
            return Err(CommonError::Busy);
        }
        self.check_expander()?;
        self.set_sbu_pull_ups(false)?;
        let before_mv = self.vio_mv;
        if let Some(fault) = self.vio_fault_on_set {
            // going back to the level before fails as well; off is always reached
            if before_mv == 0 {
                self.vio_fault = None;
            } else {
                self.fail_vio(fault);
            }
            return Err(match fault {
                VioFault::Expander => expander_refused(),
                VioFault::Level => no_vio(),
            });
        }
        self.vio_fault = None;
        self.vio_mv = DETECT_VIO_MV;
        let target = Target::of(self.target_lines());
        self.vio_mv = target.level_mv.unwrap_or(before_mv);
        self.target.publish(target);
        self.follow_sbu();
        Ok(target)
    }
}
