//! `device.boot` (`ww_dfu::BootControl`) and `device.dfu.node` (API-58): firmware updates through the STM32 ROM
//! bootloader (FW-12). The flash holds one firmware behind the boot page (FW-104): `reboot(Updater)` resets into the
//! ROM (USB DFU behind the hub, `pw fw update`), the boot state is always `Confirmed`, there is nothing to revert to.
//! The resets themselves are `crate::boot`'s.

use super::{Context, ServerState};
use crate::boot::{REBOOT, Reboot};
use portwright_api::Cause;
use wire_weaver::prelude::*;
use ww_dfu::{
    BootState, BootTarget, Error, LastResult, NodeInfo, Offers, Outcome, Profile, Role, Seal,
};

impl ServerState {
    pub(super) fn device_boot_boot_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<BootState> {
        Ready(BootState::Confirmed)
    }

    /// Nothing on trial: `Ok` without effect (`ww_dfu`).
    pub(super) fn device_boot_confirm(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, Error, Cause>>> {
        Ready(Ok(()))
    }

    /// No previous image to go back to (`ww_dfu`: `Unsupported` without one).
    pub(super) fn device_boot_revert(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, Error, Cause>>> {
        Ready(Err(Error::Unsupported.into()))
    }

    /// Reset into the firmware or into the STM32 ROM bootloader as the updater. The reply goes out first: the reset
    /// is done by `crate::boot::reboot_task` a few tens of milliseconds later.
    pub(super) fn device_boot_reboot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        into: BootTarget,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, Error, Cause>>> {
        REBOOT.signal(match into {
            BootTarget::App => Reboot::App,
            BootTarget::Updater => Reboot::RomBootloader,
        });
        Ready(Ok(()))
    }

    /// The firmware in place, updated by the ROM bootloader (`device.boot` only, like an RP2350 with BOOTSEL).
    /// Images are not sealed: no product id, version, floor or manifest.
    pub(super) fn device_dfu_node_node(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<NodeInfo<'_>> {
        Ready(NodeInfo {
            role: Role::App,
            profile: Profile::InPlace,
            product: MaxLen::new_unchecked("Portwright B153"),
            geometry: ww_dfu::GeometryId(0),
            seal: Seal::Unsigned,
            app: None,
            security_floor: ww_dfu::SecurityCounter(0),
            manifest_digest: None,
            boot_state: BootState::Confirmed,
            // the ROM bootloader took over after a boot loop (FW-45); requested updates are not tracked
            last_result: LastResult {
                outcome: if crate::boot::fell_back() {
                    Outcome::Recovery
                } else {
                    Outcome::Nothing
                },
                version: None,
            },
            offers: Offers {
                boot_control: true,
                inventory: false,
                stage: false,
                stage_bulk: false,
            },
        })
    }
}
