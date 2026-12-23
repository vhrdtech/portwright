//! Acceptance filters of a CAN port on the filter elements of the controller.

use super::ConfigError;
use portwright_api::Cause;
use ww_can_bus::{CanId, FilterAction, FilterConfig, FilterIndex, FilterMatch, NonMatching};

/// Standard filter elements of an FDCAN of the STM32G0 (RM0444, FDCAN message RAM).
pub const STANDARD_FILTERS: usize = 28;
/// Extended filter elements.
pub const EXTENDED_FILTERS: usize = 8;
/// Largest raw standard ID.
const STANDARD_MAX: u32 = 0x7FF;

/// Which IDs a filter element matches (`SFT` / `EFT`), raw IDs.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum HwMatch {
    Range { from: u32, to: u32 },
    Exact(u32),
    Mask { id: u32, mask: u32 },
}

/// What a filter element does with a match (`SFEC` / `EFEC`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum HwAction {
    Fifo { fifo: u8, priority: bool },
    Reject,
}

/// A filter element, and where it is in the host's list.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct HwFilter {
    pub matching: HwMatch,
    pub action: HwAction,
    host_index: u8,
}

/// A filter list as the controller holds it. Standard and extended elements keep the host's order and never match each
/// other's IDs, so the first match is the host's first match.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct HwFilters {
    pub standard: [Option<HwFilter>; STANDARD_FILTERS],
    pub extended: [Option<HwFilter>; EXTENDED_FILTERS],
    /// FIFO of the frames no element matches (`ANFS`), `None` to reject them.
    pub non_matching_standard: Option<u8>,
    pub non_matching_extended: Option<u8>,
    pub reject_remote: bool,
}

impl HwFilters {
    /// Every frame into FIFO 0, as before the first `set_filters`.
    pub const ACCEPT_ALL: HwFilters = HwFilters {
        standard: [None; STANDARD_FILTERS],
        extended: [None; EXTENDED_FILTERS],
        non_matching_standard: Some(0),
        non_matching_extended: Some(0),
        reject_remote: false,
    };

    /// Writes a host's list over `self`; on an error `self` holds part of it.
    pub fn fill(&mut self, config: &FilterConfig<'_>) -> Result<(), ConfigError> {
        *self = HwFilters::ACCEPT_ALL;
        let (mut standard, mut extended) = (0, 0);
        for (i, filter) in config.filters.iter().enumerate() {
            let filter = filter.map_err(|_| ConfigError::Invalid(Cause::CanFilter))?;
            let (is_extended, matching) = matching(&filter.matching)?;
            let (list, used): (&mut [_], _) = if is_extended {
                (&mut self.extended, &mut extended)
            } else {
                (&mut self.standard, &mut standard)
            };
            let max = list.len() as u16;
            let slot = list
                .get_mut(*used)
                .ok_or(ConfigError::OutOfFilters { max })?;
            *used += 1;
            *slot = Some(HwFilter {
                matching,
                action: action(&filter.action)?,
                // at most 36 filters get here
                host_index: i as u8,
            });
        }
        self.non_matching_standard = non_matching(config.non_matching_standard)?;
        self.non_matching_extended = non_matching(config.non_matching_extended)?;
        self.reject_remote = config.reject_remote;
        Ok(())
    }

    /// The filter of the host's list behind element `element` (`FIDX` of a received frame) of the standard or the
    /// extended list.
    pub fn host_index(&self, extended: bool, element: u8) -> Option<FilterIndex> {
        let list: &[Option<HwFilter>] = if extended {
            &self.extended
        } else {
            &self.standard
        };
        let filter = list.get(usize::from(element))?.as_ref()?;
        FilterIndex::try_new(shrink_wrap::UNib32(u32::from(filter.host_index))).ok()
    }
}

fn non_matching(to: NonMatching) -> Result<Option<u8>, ConfigError> {
    match to {
        NonMatching::Accept { fifo } => fifo_index(fifo.get()).map(Some),
        NonMatching::Reject => Ok(None),
        _ => Err(ConfigError::Unsupported),
    }
}

fn fifo_index(fifo: u8) -> Result<u8, ConfigError> {
    if fifo <= 1 {
        Ok(fifo)
    } else {
        Err(ConfigError::Invalid(Cause::CanFilter))
    }
}

fn matching(m: &FilterMatch) -> Result<(bool, HwMatch), ConfigError> {
    let invalid = Err(ConfigError::Invalid(Cause::CanFilter));
    let raw = |id: &CanId| (id.is_extended(), id.raw());
    Ok(match m {
        FilterMatch::Exact(id) => {
            let (extended, id) = raw(id);
            (extended, HwMatch::Exact(id))
        }
        FilterMatch::Mask { id, mask } => {
            let (extended, id) = raw(id);
            let mask = mask.value();
            if !extended && mask > STANDARD_MAX {
                return invalid;
            }
            (extended, HwMatch::Mask { id, mask })
        }
        FilterMatch::Range { from, to } => {
            let (extended, from) = raw(from);
            let (to_extended, to) = raw(to);
            if extended != to_extended || from > to {
                return invalid;
            }
            (extended, HwMatch::Range { from, to })
        }
        _ => return Err(ConfigError::Unsupported),
    })
}

fn action(a: &FilterAction) -> Result<HwAction, ConfigError> {
    match a {
        FilterAction::Fifo {
            fifo,
            high_priority,
        } => Ok(HwAction::Fifo {
            fifo: fifo_index(fifo.get())?,
            priority: *high_priority,
        }),
        FilterAction::Reject => Ok(HwAction::Reject),
        // no dedicated receive buffers in this controller
        _ => Err(ConfigError::Unsupported),
    }
}
