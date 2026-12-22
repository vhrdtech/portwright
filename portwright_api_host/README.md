# portwright_api_host

What every host of `portwright_api` shares, whatever client it uses:

- `texts`: the English texts of the API's typed errors and the category of each (`DeviceErrorKind`). `action_refusal`
  says why a press of the button did nothing.
- `vbus`: VBUS modes from plain volts and amps.
- `line`: the first `portwright_api` version of this host's wire line.

`portwright-core` re-exports all of it. A client without `portwright-core`, such as one next to `portwright_mock`, takes
it from here.
