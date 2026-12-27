//! Holds on `plug`, `vio` and `header` (API-88), and `lifecycle`, which shows them and stores what a person chose for a
//! level (FW-127): the same table, the same store and the same generated order as in the firmware. Only the lab firmware
//! has them, so on a standard mock a hold is refused with `OperationNotSupported` and `lifecycle` answers
//! `Unimplemented`.

use portwright_api::Cause;
use wire_weaver::lifecycle::{Gate, Level, Levels};
use wire_weaver::prelude::*;
use wire_weaver_client::in_process::TokioClock;
use ww_device::Clock as _;
use ww_device::lifecycle::Holds;
use ww_lifecycle::{
    ChoiceError, HoldTime, LastAction, LevelChoices, OpenHold, PathId, WithoutHost,
};
use ww_lifecycle_device::HeldLevels;
use ww_settings::Key;
use ww_settings::fake_flash::FakeFlash;

use super::FirmwareVariant;
use super::server::{MockServer, api_impl};

/// The key of the choices in the settings store, the firmware's `HOLD_CHOICES` (`fw/portwright/src/settings.rs`).
pub const HOLD_CHOICES: Key = Key(2);

/// Bytes the microcontroller writes at once, and those of a page.
const WORD: usize = 8;
const PAGE: usize = 2_048;
/// Pages of `SETTINGS` in the firmware's `memory.x`.
const PAGES: usize = 4;

type Store = ww_settings::Store<FakeFlash<WORD, PAGE>, 512>;

/// The flash pages of the settings store. The mock keeps only the choices for a hold there: its other settings are in
/// [`MockSettings`](super::MockSettings).
#[derive(Clone)]
pub struct SettingsFlash(Vec<u8>);

impl std::fmt::Debug for SettingsFlash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let written = self.0.iter().filter(|byte| **byte != 0xff).count();
        write!(f, "SettingsFlash({written} bytes written)")
    }
}

impl Default for SettingsFlash {
    fn default() -> Self {
        SettingsFlash(vec![0xff; PAGES * PAGE])
    }
}

impl SettingsFlash {
    /// The bytes of the pages, for a test that damages what is stored.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }

    /// Writes `record` under `key`, whatever it says, as another firmware could have done.
    ///
    /// # Panics
    ///
    /// When the record is longer than a page takes.
    pub fn write_record(&mut self, key: Key, record: &[u8]) {
        let mut store = self.open();
        embassy_futures::block_on(store.store(key, record)).expect("the record fits a page");
        self.keep(store);
    }

    /// The store as the firmware finds it at a start.
    fn open(&self) -> Store {
        let flash = FakeFlash::from_image(0, &self.0);
        let end = u32::try_from(self.0.len()).expect("a few pages");
        Store::new(flash, 0..end).expect("whole pages, more than one")
    }

    fn keep(&mut self, store: Store) {
        self.0.copy_from_slice(store.into_flash().image());
    }
}

/// The holds of one mock, and what `lifecycle` shows of them.
pub(crate) struct Held {
    holds: &'static Holds<{ api_impl::PLACES }>,
    levels: HeldLevels<{ api_impl::PLACES }>,
    /// The start of the firmware whose choices count, as `boot_count` had it
    loaded_at: Option<u32>,
    /// The time by which the server ends a hold
    clock: TokioClock,
}

impl Held {
    /// The server wants the table for `'static`: one a mock, never freed.
    pub(crate) fn new() -> Self {
        let holds: &'static Holds<_> = Box::leak(Box::new(Holds::new()));
        Held {
            holds,
            levels: HeldLevels::new(holds, HOLD_CHOICES),
            loaded_at: None,
            clock: TokioClock::new(),
        }
    }
}

impl MockServer {
    /// Whether this firmware takes holds: the standard one leaves them out.
    fn is_held_left_out(&self) -> bool {
        self.state.firmware_variant != FirmwareVariant::Lab
    }

    /// What the generated server asks before a handler that changes something runs.
    pub(super) fn lifecycle_gate(&self) -> &Gate {
        self.held.holds.gate()
    }

    /// The table of holds for the server on the link, whose clock is `clock`. `lifecycle` knows the levels from here on,
    /// and the stored choices count.
    pub(crate) fn start_holds(
        &mut self,
        clock: TokioClock,
    ) -> &'static Holds<{ api_impl::PLACES }> {
        self.held.clock = clock;
        self.load_choices();
        self.held.holds
    }

    /// Reads the stored choices, as the firmware does at its start: once for each start.
    pub(crate) fn load_choices(&mut self) {
        if self.held.loaded_at == Some(self.state.boot_count) {
            return;
        }
        self.held.loaded_at = Some(self.state.boot_count);
        let levels: &'static [Level] = Levels::levels(self);
        let mut store = self.state.settings_flash.open();
        embassy_futures::block_on(self.held.levels.load(levels, &mut store))
            .expect("the flash of the mock does not fail");
        self.state.settings_flash.keep(store);
    }

    /// What `device.settings.reset` does to the choices, on both firmwares.
    pub(crate) async fn reset_choices(&mut self) -> Result<(), CommonError<'static, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return Err(CommonError::Fault { code });
        }
        let mut store = self.state.settings_flash.open();
        let reset = self.held.levels.reset_levels(&mut store).await;
        self.state.settings_flash.keep(store);
        reset.map_err(CommonError::with_detail_type)
    }

    /// The levels a program can hold, `None` where the firmware takes no hold.
    pub(crate) fn held_levels(&mut self) -> Option<&mut dyn Levels> {
        if self.is_held_left_out() {
            return None;
        }
        Some(self)
    }

    /// Marks what a hold or a choice changed since the last request for the hosts that observe `lifecycle`.
    pub(crate) fn mark_held(&mut self) {
        let changed = self.held.levels.poll();
        if changed.last_action {
            self.mark_changed_lifecycle_last_action();
        }
        if changed.open_holds {
            self.state.hold_changes += 1;
            self.mark_changed_lifecycle_open_holds();
        }
        if changed.levels {
            self.mark_changed_lifecycle_levels();
        }
    }

    // ---- ww_lifecycle::LifecycleInfo at lifecycle ----

    pub(super) async fn get_lifecycle_last_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<LastAction<'_>, CommonError<'_, Cause>> {
        if self.is_held_left_out() {
            return GetResult::Unimplemented;
        }
        let now = self.held.clock.now();
        self.held.levels.last_action(now)
    }

    pub(super) async fn get_lifecycle_open_holds(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<RefVec<'_, OpenHold<'_>>, CommonError<'_, Cause>> {
        if self.is_held_left_out() {
            return GetResult::Unimplemented;
        }
        self.held.levels.open_holds()
    }

    pub(super) async fn get_lifecycle_levels(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<LevelChoices<'_>, CommonError<'_, Cause>> {
        if self.is_held_left_out() {
            return GetResult::Unimplemented;
        }
        self.held.levels.levels()
    }

    pub(super) async fn lifecycle_set_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        level: RefVec<'_, PathId>,
        time: Option<HoldTime>,
        without_host: WithoutHost,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ChoiceError, Cause>>> {
        if self.is_held_left_out() {
            return Unimplemented.into();
        }
        if let Some(code) = self.state.settings_fault {
            return Ready(Err(CommonError::Fault { code }.into()));
        }
        let mut store = self.state.settings_flash.open();
        let levels = &mut self.held.levels;
        let set = levels.set_level(&mut store, &level, time, without_host);
        let set = set.await;
        self.state.settings_flash.keep(store);
        Ready(set.map_err(|error| match error {
            wire_weaver::Error::Api(error) => wire_weaver::Error::Api(error),
            wire_weaver::Error::Common(error) => error.with_detail_type().into(),
        }))
    }

    pub(super) async fn lifecycle_reset_levels(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        if self.is_held_left_out() {
            return Unimplemented.into();
        }
        Ready(self.reset_choices().await)
    }
}

#[cfg(test)]
mod tests {
    //! What a stored record does that no firmware of this version writes: a choice is checked when it is read back.

    use wire_weaver::shrink_wrap::{ArrayVec, UNib32};
    use ww_lifecycle::StoreState;
    use ww_lifecycle_device::RECORD_LEN;
    use ww_lifecycle_device::stored::{LifecycleSettings, StoredChoice};
    use ww_settings::{Debounce, Settings};

    use super::super::MockState;
    use super::*;

    /// The chosen time of a level in ms, and whether it keeps going.
    type InForce = (Option<u32>, bool);

    fn start(flash: SettingsFlash) -> MockServer {
        let mut server = MockServer::new(MockState {
            firmware_variant: FirmwareVariant::Lab,
            settings_flash: flash,
            ..MockState::default()
        });
        server.start_holds(TokioClock::new());
        server
    }

    fn shown(server: &mut MockServer) -> (StoreState, Vec<InForce>) {
        let GetResult::<_, CommonError<'_>>::Value(shown) = server.held.levels.levels() else {
            panic!("the levels fit");
        };
        let levels = shown.levels.iter().map(|level| {
            let level = level.unwrap();
            let time = level.time.map(|time| time.get().0);
            (time, level.without_host == WithoutHost::KeepGoing)
        });
        (shown.stored, levels.collect())
    }

    /// A store with `choices`, each a time in ms and what happens without a host, for the levels in their order.
    fn stored(choices: &[(u32, WithoutHost)]) -> SettingsFlash {
        let server = start(SettingsFlash::default());
        let levels: &'static [Level] = Levels::levels(&server);
        // `plug.pd` has a value for its loss and is held with the plug only
        let held = levels.iter().filter(|level| level.hold.is_some());
        let mut flash = SettingsFlash::default();
        let mut store = flash.open();
        let mut group =
            Settings::<LifecycleSettings, RECORD_LEN>::new(HOLD_CHOICES, Debounce::default());
        group.set(0, |group| {
            for (level, (time, without_host)) in held.zip(choices) {
                let choice = StoredChoice {
                    level: level.key.get(),
                    element: ArrayVec::new(),
                    time: Some(HoldTime::new(UNib32(*time))),
                    without_host: *without_host,
                };
                group.levels.push(choice).unwrap();
            }
        });
        embassy_futures::block_on(group.persist(&mut store)).unwrap();
        flash.keep(store);
        flash
    }

    const NOTHING: InForce = (None, false);

    #[test]
    fn a_stored_time_out_of_range_is_not_used() {
        let choices = [
            (60_001, WithoutHost::Stop),
            (9, WithoutHost::Stop),
            (60_000, WithoutHost::KeepGoing),
        ];
        let (state, levels) = shown(&mut start(stored(&choices)));
        assert_eq!(state, StoreState::Loaded);
        assert_eq!(levels, [NOTHING, NOTHING, (Some(60_000), true)]);
    }

    /// One bit of the record is wrong: the store finds it by the checksum.
    #[test]
    fn a_damaged_record_gives_the_declared_behaviour() {
        let good = stored(&[(5_000, WithoutHost::KeepGoing); 3]);
        assert_eq!(shown(&mut start(good.clone())).1, [(Some(5_000), true); 3]);
        let last = good.0.iter().rposition(|byte| *byte != 0xff).unwrap();
        let mut bad = good;
        bad.bytes_mut()[last] ^= 1;
        assert_eq!(shown(&mut start(bad)).1, [NOTHING; 3]);
    }

    /// The checksum is right and the record is not: a program of another kind wrote it, or a newer format.
    #[test]
    fn a_record_that_says_nothing_known_gives_the_declared_behaviour_until_a_reset() {
        for record in [&[][..], &[0xff; 20], &[1, 0], &[2, 0, 0, 0]] {
            let mut flash = SettingsFlash::default();
            flash.write_record(HOLD_CHOICES, record);
            let mut server = start(flash);
            let expected = (StoreState::Unreadable, vec![NOTHING; 3]);
            assert_eq!(shown(&mut server), expected, "{record:?}");
            embassy_futures::block_on(server.reset_choices()).unwrap();
            assert_eq!(shown(&mut server).0, StoreState::Loaded, "{record:?}");
        }
    }
}
