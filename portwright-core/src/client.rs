//! The generated `portwright_api` client: one method per item of the API tree, built by `ww_codegen!` from
//! `portwright_api/src/lib.rs`. The typed facade in [crate::levels] sits on top of it.

use wire_weaver_client::{ClientConfig, Commander, WwClient};

/// Generated client of `PortwrightApi`: the root level, `client.plug().vbus_mode().read()` and friends.
pub struct PortwrightClient {
    pub cmd: Commander,
    /// The scene clock of the mock it reaches, for the receivers it opens ([crate::paced]).
    #[cfg(feature = "mock")]
    pub(crate) pace: Option<crate::paced::Pace>,
}

impl PortwrightClient {
    pub(crate) fn from_cmd(cmd: Commander) -> Self {
        Self {
            cmd,
            #[cfg(feature = "mock")]
            pace: None,
        }
    }
}

impl WwClient for PortwrightClient {
    fn default_config() -> ClientConfig {
        ClientConfig::default()
    }

    fn try_from_cmd(cmd: Commander) -> Result<Self, wire_weaver_client::Error> {
        Ok(Self::from_cmd(cmd))
    }
}

pub mod generated {
    wire_weaver::ww_codegen!(
        portwright_api :: PortwrightApi for super::PortwrightClient,
        client = "std_client",
        // debug_to_file = "../target/portwright_client.rs",
    );
}

/// Observe configs and updates of the levels with observed properties, e.g. `PlugObserve::default().vbus(mode)`.
pub mod observe {
    pub use super::generated::portwright_api_portwright_api::portwright_api_header::{
        HeaderLatest, HeaderObserve, HeaderUpdate,
    };
    pub use super::generated::portwright_api_portwright_api::portwright_api_hub::{
        HubLatest, HubObserve, HubUpdate,
    };
    pub use super::generated::portwright_api_portwright_api::portwright_api_inputs::{
        InputsLatest, InputsObserve, InputsUpdate,
    };
    pub use super::generated::portwright_api_portwright_api::portwright_api_plug::{
        PlugLatest, PlugObserve, PlugUpdate,
    };
    pub use super::generated::portwright_api_portwright_api::portwright_api_power_meter::{
        PowerMeterLatest, PowerMeterObserve, PowerMeterUpdate,
    };
    pub use super::generated::portwright_api_portwright_api::portwright_api_sbu::{
        SbuLatest, SbuObserve, SbuUpdate,
    };
    pub use super::generated::portwright_api_portwright_api::portwright_api_swd::{
        SwdLatest, SwdObserve, SwdUpdate,
    };
    pub use super::generated::portwright_api_portwright_api::portwright_api_vio::{
        VioLatest, VioObserve, VioUpdate,
    };
    pub use super::generated::portwright_api_portwright_api::ww_can_bus_can::{
        CanLatest, CanObserve, CanUpdate,
    };
    pub use wire_weaver_client::StreamEvent;
    pub use wire_weaver_client::observe::{
        Granted, ObserveEvent, ObserveMode, Observed, PreparedObserve, on_change,
        on_change_or_beat, periodic, samples, samples_every,
    };

    /// An observer of a level, pacing a mock's scene clock ([crate::paced]).
    pub type Observer<U, T = U> = crate::paced::Paced<wire_weaver_client::observe::Observer<U, T>>;

    /// A device stream, pacing a mock's scene clock ([crate::paced]).
    pub type Stream<T> = crate::paced::Paced<wire_weaver_client::PositionedStream<T>>;
    /// A `+batched` property's slot in an update: one value, or every sample since the last update (API-39).
    pub use ww_client_server::observe::BatchedOwned;
}
