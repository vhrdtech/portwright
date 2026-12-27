//! `device`: the device contract (API-9, API-10) and the settings (API-19), and the values of the `const` items.

use super::clients::{LogFrames, open_answer};
use super::{Context, ServerState, meter};
use crate::power;
use crate::settings::UserSettings;
use crate::swd;
use crate::{hub, last_reset};
use cnt::cnt;
use core::sync::atomic::AtomicU32;
use defmt::{info, warn};
use embassy_time::Instant;
use portwright_api::BoardVariant;
use portwright_api::Cause;
use portwright_board::boot::image;
use portwright_board::power::{
    CUT_CURRENT_DEFAULT_MA, Limits, REVERSE_MARGIN_DEFAULT_MV, cut_current_error, cut_current_ma,
    reverse_margin_error, reverse_margin_mv,
};
use portwright_board::shortcut::Action;
use portwright_board::vio::Supply;
use wire_weaver::CommonError;
use wire_weaver::prelude::*;
use wire_weaver::shrink_wrap::ArrayString;
use ww_board_info::{BoardSummary, RevisionSource};
use ww_counters::{BufferInfo, CountersInfo};
use ww_counters::{CounterBuffer, read_words, reset_words};
use ww_firmware_info::{BUILD_ID_MAX_LEN, FirmwareSummary};
use ww_log::DefmtInfo;
use ww_settings::Persisted;
use ww_uid::UniqueId;
use ww_user_info::{MAX_NAME_LEN, MAX_NOTES_LEN, UserInfoCaps};

impl ServerState {
    // portwright_api::Device at device

    pub(super) fn get_device_variant(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::BoardVariant, CommonError<'_, Cause>> {
        Value(hub::board_variant())
    }

    pub(super) fn get_device_boot_page(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::BootPage, CommonError<'_, Cause>> {
        match crate::boot::page_info() {
            Some(info) => Value(portwright_api::BootPage {
                layout: info.layout,
                version: info.version,
            }),
            // flashed without a boot page, by a tool of its own
            None => GetResult::Unimplemented,
        }
    }

    pub(super) fn get_device_firmware_variant(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::FirmwareVariant, CommonError<'_, Cause>> {
        // set by build.rs from the cargo features, as the record in the image is
        match option_env!("FIRMWARE_VARIANT").and_then(image::FirmwareVariant::from_name) {
            Some(image::FirmwareVariant::Standard) => {
                Value(portwright_api::FirmwareVariant::Standard)
            }
            Some(image::FirmwareVariant::Lab) => Value(portwright_api::FirmwareVariant::Lab),
            // a build of a developer that is neither
            None => GetResult::Unimplemented,
        }
    }

    // ww_firmware_info::FirmwareInfo at device.firmware

    // ww_firmware_info::LastReset at device.last_reset

    pub(super) fn device_last_reset_last_reset(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_firmware_info::ResetRecord<'_>> {
        Ready(last_reset::record(&self.last_reset))
    }

    pub(super) fn device_last_reset_boot_count(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_si::Count<ww_firmware_info::Boot, u32>> {
        Ready(ww_si::Count::new(self.last_reset.boot_count()))
    }

    pub(super) fn device_last_reset_clear(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<()> {
        bedrock_crash::clear(&mut self.last_reset);
        Ready(())
    }

    // ww_board_info::BoardInfo at device.board

    // ww_uid::Uid at device.uid

    // ww_user_info::UserInfo at device.label

    pub(super) async fn set_device_label_name(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: wire_weaver::shrink_wrap::MaxLen<&'_ str, 32>,
    ) -> SetResult<wire_weaver::Error<'_, ww_user_info::UserInfoError, Cause>> {
        // the bound is checked when the request is read (MaxLen), so this never cuts
        let name = ArrayString::try_from(*value).unwrap_or_default();
        self.user.set(now_ms(), |s| s.label = name);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) async fn get_device_label_name(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<
        wire_weaver::shrink_wrap::MaxLen<&'_ str, 32>,
        wire_weaver::Error<'_, ww_user_info::UserInfoError, Cause>,
    > {
        Value(MaxLen::new_unchecked(self.user.get().label.as_str()))
    }

    // optional, can be left out with omit = ["device.label.notes"]
    pub(super) async fn set_device_label_notes(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: wire_weaver::shrink_wrap::MaxLen<&'_ str, 256>,
    ) -> SetResult<wire_weaver::Error<'_, ww_user_info::UserInfoError, Cause>> {
        let notes = ArrayString::try_from(*value).unwrap_or_default();
        self.user.set(now_ms(), |s| s.notes = notes);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) async fn get_device_label_notes(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<
        wire_weaver::shrink_wrap::MaxLen<&'_ str, 256>,
        wire_weaver::Error<'_, ww_user_info::UserInfoError, Cause>,
    > {
        Value(MaxLen::new_unchecked(self.user.get().notes.as_str()))
    }

    // ww_counters::Counters at device.counters

    pub(super) fn device_counters_read(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        buffer: ww_counters::CounterBuffer,
        offset: ww_si::Index<ww_si::units::Word, u16>,
    ) -> RpcResult<
        Result<
            wire_weaver::shrink_wrap::MaxLen<
                wire_weaver::shrink_wrap::RefVec<'_, wire_weaver::shrink_wrap::UVlq32>,
                64,
            >,
            CommonError<'_, Cause>,
        >,
    > {
        let (words, used) = counter_buffer(buffer);
        Ready(read_words(
            words,
            used,
            offset.get(),
            &mut self.counters_page,
        ))
    }

    pub(super) fn device_counters_reset(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        buffer: ww_counters::CounterBuffer,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        reset_words(counter_buffer(buffer).0);
        Ready(Ok(()))
    }

    // optional, can be left out with omit = ["device.counters.watch"]; polling `read` covers USB
    pub(super) fn device_counters_watch(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _period: ww_si::Second,
    ) -> RpcResult<Result<ww_si::Second, CommonError<'_, Cause>>> {
        Unimplemented.into()
    }

    pub(super) fn close_device_counters_watch(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    pub(super) fn stream_device_counters_watch(&mut self) -> &mut ww_stream::tx::Counted {
        &mut self.unopened
    }

    // ww_log::LogDefmt at device.log: the defmt log (src/log.rs). Its session starts at boot, so a host that resumes
    // it gets the log from before it connected (and from before a crash); opening it anew drops what is kept.

    pub(super) fn device_log_frames(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        open_answer(self.owners.log_frames.allows(self.active))
    }

    pub(super) fn close_device_log_frames(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    pub(super) fn stream_device_log_frames(&mut self) -> &mut LogFrames {
        self.log_frames.refused = !self.owners.log_frames.allows(self.active);
        &mut self.log_frames
    }

    // portwright_api::Settings at device.settings

    pub(super) async fn set_device_settings_plug_vbus_at_boot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::VbusMode,
    ) -> SetResult<wire_weaver::Error<'_, portwright_api::PowerError, Cause>> {
        // what plug.vbus_mode would refuse whatever VBUS is; the voltage is checked at boot
        if let Err(e) = Limits::from_mode(&value) {
            return SetError(super::plug::refusal(e.into()));
        }
        self.user.set(now_ms(), |s| s.plug_vbus_at_boot = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) async fn get_device_settings_plug_vbus_at_boot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<
        portwright_api::VbusMode,
        wire_weaver::Error<'_, portwright_api::PowerError, Cause>,
    > {
        Value(self.user.get().plug_vbus_at_boot.clone())
    }

    pub(super) async fn set_device_settings_button_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::ButtonAction,
    ) -> SetResult<CommonError<'_, Cause>> {
        let action = match Action::from_api(value) {
            Ok(action) => action,
            Err(e) => return SetError(super::inputs::unknown_action(e)),
        };
        crate::button::set_action(action);
        self.user.set(now_ms(), |s| s.button_action = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e),
        }
    }

    pub(super) async fn get_device_settings_button_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::ButtonAction, CommonError<'_, Cause>> {
        Value(self.user.get().button_action)
    }

    pub(super) async fn set_device_settings_meter_window(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Second,
    ) -> SetResult<wire_weaver::Error<'_, portwright_api::MeterError, Cause>> {
        let Some(us) = meter::window_us_of(&value) else {
            return SetError(meter::window_error().into());
        };
        crate::adc::set_window_us(us);
        self.user.set(now_ms(), |s| s.meter_window = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) async fn get_device_settings_meter_window(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Second, wire_weaver::Error<'_, portwright_api::MeterError, Cause>> {
        Value(self.user.get().meter_window)
    }

    pub(super) async fn set_device_settings_meter_deadband(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::MeterDeadband,
    ) -> SetResult<wire_weaver::Error<'_, portwright_api::MeterError, Cause>> {
        let Some((mv, ma)) = meter::deadband_of(&value) else {
            return SetError(portwright_api::MeterError::DeadbandInvalid.into());
        };
        super::meter::set_deadband(mv, ma);
        self.user.set(now_ms(), |s| s.meter_deadband = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) async fn get_device_settings_meter_deadband(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<
        portwright_api::MeterDeadband,
        wire_weaver::Error<'_, portwright_api::MeterError, Cause>,
    > {
        Value(self.user.get().meter_deadband.clone())
    }

    // stored only: uart[0] comes with API-14
    pub(super) async fn set_device_settings_uart_plug(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_uart::UartConfig,
    ) -> SetResult<CommonError<'_, Cause>> {
        self.user.set(now_ms(), |s| s.uart_plug = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e),
        }
    }

    pub(super) async fn get_device_settings_uart_plug(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_uart::UartConfig, CommonError<'_, Cause>> {
        Value(self.user.get().uart_plug.clone())
    }

    pub(super) async fn set_device_settings_plug_vbus_cut_current(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Ampere,
    ) -> SetResult<wire_weaver::Error<'_, portwright_api::PowerError, Cause>> {
        let Some(ma) = cut_current_ma(&value) else {
            return SetError(cut_current_error().into());
        };
        crate::pwr_cut::set_threshold(ma);
        self.user.set(now_ms(), |s| s.plug_vbus_cut_current = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) async fn get_device_settings_plug_vbus_cut_current(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Ampere, wire_weaver::Error<'_, portwright_api::PowerError, Cause>> {
        Value(self.user.get().plug_vbus_cut_current)
    }

    pub(super) async fn set_device_settings_vio_at_boot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Volt,
    ) -> SetResult<wire_weaver::Error<'_, portwright_api::VioError, Cause>> {
        if let Err(e) = Supply::Dac.request(&value) {
            return SetError(e.into());
        }
        self.user.set(now_ms(), |s| s.vio_at_boot = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) async fn get_device_settings_vio_at_boot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, portwright_api::VioError, Cause>> {
        Value(self.user.get().vio_at_boot)
    }

    pub(super) async fn set_device_settings_plug_vbus_reverse_margin(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Volt,
    ) -> SetResult<wire_weaver::Error<'_, portwright_api::PowerError, Cause>> {
        let Some(mv) = reverse_margin_mv(&value) else {
            return SetError(reverse_margin_error().into());
        };
        crate::adc::set_reverse_margin_mv(mv);
        self.user
            .set(now_ms(), |s| s.plug_vbus_reverse_margin = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) async fn get_device_settings_plug_vbus_reverse_margin(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, portwright_api::PowerError, Cause>> {
        Value(self.user.get().plug_vbus_reverse_margin)
    }

    pub(super) async fn device_settings_reset(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        self.user.reset_to_defaults(now_ms());
        // the live values a settings write sets go back with them; plug VBUS and VIO are only boot values
        let defaults = UserSettings::default();
        if let Some(us) = meter::window_us_of(&defaults.meter_window) {
            crate::adc::set_window_us(us);
        }
        if let Some((mv, ma)) = meter::deadband_of(&defaults.meter_deadband) {
            super::meter::set_deadband(mv, ma);
        }
        crate::pwr_cut::set_threshold(CUT_CURRENT_DEFAULT_MA);
        crate::adc::set_reverse_margin_mv(REVERSE_MARGIN_DEFAULT_MV);
        crate::button::set_action(None);
        swd::reset_port();
        let written = self.persist_settings().await;
        let choices = self.reset_hold_choices().await;
        Ready(written.and(choices))
    }
}

impl ServerState {
    /// The part of a settings reset that forgets what a person chose for the levels a program can hold (FW-127), after
    /// the user's settings are written.
    #[cfg(feature = "holds")]
    async fn reset_hold_choices(&mut self) -> Result<(), CommonError<'static, Cause>> {
        self.reset_held().await
    }

    /// The part of a settings reset that forgets what a person chose for the levels a program can hold (FW-127), after
    /// the user's settings are written. This firmware has no holds, and the lab firmware may come back.
    #[cfg(not(feature = "holds"))]
    async fn reset_hold_choices(&mut self) -> Result<(), CommonError<'static, Cause>> {
        let cleared = crate::settings::clear_hold_choices(self.store, self.user).await;
        cleared.map_err(|code| CommonError::Fault { code })
    }

    /// Writes the record before answering, so `Ok` means the settings survive a power cut (what `ww_user_info`
    /// promises for the label; the same for every setting). One copy for every handler: they change the settings in
    /// RAM, then await this.
    pub(super) async fn persist_settings(&mut self) -> Result<(), CommonError<'static, Cause>> {
        match self.user.persist(self.store).await {
            Ok(Persisted::Written(stats)) => {
                info!("settings written: {}", stats);
                self.settings_maintain = true;
                Ok(())
            }
            Ok(Persisted::Unchanged) => Ok(()),
            Err(e) => {
                cnt!(settings_write_errors: u32, warn);
                warn!("settings not written: {}", e);
                Err(CommonError::Fault {
                    code: crate::settings::fault_code(&e),
                })
            }
        }
    }

    /// Boot values from the settings that only apply at boot: plug VBUS, through the guard once the ADC has a
    /// reading (a guarded mode is refused without one, above its `max_voltage`, or with a `max_current` above the
    /// rating, FW-90: VBUS stays off then and `plug_vbus_at_boot_refused` counts it). A stored mode above the
    /// rating (an older firmware took it) is not rewritten: it is refused again at every boot, never applied.
    /// Skipped while the board runs from the plug (FW-102).
    /// VIO (FW-110) comes up in any case: it adds about 30 mA there, estimated.
    pub(super) async fn apply_boot_settings(&mut self) {
        if let Some(us) = meter::window_us_of(&self.user.get().meter_window) {
            crate::adc::set_window_us(us);
        }
        // both before VBUS can go on; a stored value out of range leaves the default
        if let Some(ma) = cut_current_ma(&self.user.get().plug_vbus_cut_current) {
            crate::pwr_cut::set_threshold(ma);
        }
        if let Some(mv) = reverse_margin_mv(&self.user.get().plug_vbus_reverse_margin) {
            crate::adc::set_reverse_margin_mv(mv);
        }
        // the debug probe is not on USB yet: no session refuses it, and one only a newer firmware knows leaves the plug
        if swd::set_port(self.user.get().swd_port).is_err() {
            cnt::cnt!(swd_port_refused: u32, warn);
        }
        // one only a newer firmware knows leaves the button without an action
        crate::button::set_action(
            Action::from_api(self.user.get().button_action).unwrap_or_default(),
        );
        let vio = Supply::Dac.request(&self.user.get().vio_at_boot);
        match vio {
            Ok(None) => {}
            Ok(Some(level_mv)) => crate::vio::start(level_mv).await,
            // only a firmware with another range could have stored it
            Err(_) => {
                cnt::cnt!(vio_at_boot_refused: u32, warn);
            }
        }
        let mode = self.user.get().plug_vbus_at_boot.clone();
        if mode == portwright_api::VbusMode::ForceOff {
            return;
        }
        if power::plug_is_sink() {
            info!("plug_vbus_at_boot skipped: the board runs from the plug");
        } else {
            let _ = meter::readings().await;
            if power::set_plug_mode(mode).is_err() {
                cnt::bkp_cnt!(plug_vbus_at_boot_refused: u32, warn);
            }
        }
    }

    /// Settings work for a quiet moment of the server task: the erase ahead after a write (so the write that starts
    /// a new page doesn't erase), and a write that failed before, tried again once its debounce is over.
    pub(super) async fn settings_idle(&mut self) {
        if self.user.due_at().is_some_and(|at| at <= now_ms()) {
            let _ = self.persist_settings().await;
        }
        if core::mem::take(&mut self.settings_maintain)
            && let Err(e) = self.store.maintain().await
        {
            cnt!(settings_erase_errors: u32, warn);
            warn!("settings erase ahead failed: {}", e);
        }
    }
}

pub(super) fn now_ms() -> u64 {
    Instant::now().as_millis()
}

/// Values of the `const` items, served without a handler and read once per connection by a host.
impl super::server_impl::PortwrightApiConsts for ServerState {
    // name, version, git commit, build time and profile, from build.rs (ww_firmware_info::build::emit())
    const DEVICE_FIRMWARE_FIRMWARE: FirmwareSummary<'static> =
        ww_firmware_info::firmware_summary!();

    // GNU build id, kept in flash by memory.x: a host finds this firmware's ELF by it
    fn device_firmware_build_id(
        &self,
    ) -> MaxLen<RefVec<'_, u8>, { BUILD_ID_MAX_LEN.get() as usize }> {
        MaxLen::new_unchecked(RefVec::new_bytes(ww_firmware_info::build_id()))
    }

    // the only revision this firmware is for; rev A's last one is at the tag rev-a-final
    fn device_board_board(&self) -> BoardSummary<'_> {
        let variant = match hub::board_variant() {
            BoardVariant::Main => "Main",
            BoardVariant::Plus => "Plus",
            _ => "Unknown",
        };
        BoardSummary {
            name: MaxLen::new_unchecked("Portwright B153"),
            revision: MaxLen::new_unchecked(crate::board::REVISION),
            revision_source: RevisionSource::Assumed,
            variant: MaxLen::new_unchecked(variant),
            bom_variant: MaxLen::new_unchecked(""),
            serial: MaxLen::new_unchecked(embassy_stm32::uid::uid_hex()),
            build_date: None,
        }
    }

    fn device_uid_ids(&self) -> MaxLen<RefVec<'_, UniqueId<'_>>, 4> {
        MaxLen::new_unchecked(RefVec::Slice { slice: &self.uid })
    }

    // kept in the settings store (API-19)
    const DEVICE_LABEL_CAPABILITIES: UserInfoCaps = UserInfoCaps {
        name_max: ww_user_info::NameMax::bounded(MAX_NAME_LEN.get() as u8),
        notes_max: ww_user_info::NotesMax::bounded(MAX_NOTES_LEN.get()),
        persistent: true,
    };

    fn device_counters_info(&self) -> CountersInfo<'_> {
        let bkp = cnt::counters_bkp_buffer();
        CountersInfo {
            format: cnt::SIGNATURE_VERSION,
            ram: BufferInfo::new(cnt::ram_used_words(), cnt::counters_ram_buffer()),
            backup: (!bkp.is_empty()).then(|| BufferInfo::new(cnt::bkp_used_words(), bkp)),
            build_id: MaxLen::new_unchecked(RefVec::new_bytes(ww_firmware_info::build_id())),
        }
    }

    // the encoding defmt is built with, found at run time; a host decodes the frames with the ELF of this build id
    fn device_log_defmt(&self) -> DefmtInfo<'_> {
        DefmtInfo {
            encoding: crate::log::encoding(),
            build_id: MaxLen::new_unchecked(RefVec::new_bytes(ww_firmware_info::build_id())),
        }
    }

    const LEDS_NAMES: RefVec<'static, &'static str> = super::leds::NAMES;
}

/// A `cnt` buffer and its used words.
fn counter_buffer(buffer: CounterBuffer) -> (&'static [AtomicU32], usize) {
    match buffer {
        CounterBuffer::Ram => (cnt::counters_ram_buffer(), cnt::ram_used_words()),
        CounterBuffer::Backup => (cnt::counters_bkp_buffer(), cnt::bkp_used_words()),
    }
}
