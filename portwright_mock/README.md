# portwright_mock

A Portwright dongle in the same process, for tests: the server generated from `PortwrightApi`, with the state of a board
behind it and bench scenes on its plug (a phone, a booting board, an I2C sensor). Any WireWeaver client reaches it by
its path through the `in_process` transport of `wire_weaver_client`.

- `MockDevice::start_with` and `start_scene` start one, `MockDevice::with` changes its `MockState`.
- `MockDevice::play` moves the scene's clock for a client that does not pace it.
- `MockDevice::drop_requests` simulates a dongle that stops answering.

`portwright_core::mock` (its feature `mock`) re-exports this crate and adds what needs that library: `MockDeviceExt::open`,
the simulated ROM bootloader, firmware releases and the debug probe.

The crate stays small on purpose: `tests/it/main.rs` lists the dependencies it must not get.
