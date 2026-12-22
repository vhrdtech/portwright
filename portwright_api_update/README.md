# portwright_api_update

The items of `portwright_api` that `pw fw update` calls on a dongle whatever wire line its firmware is on, and nothing
else. A test fixture, not published: `portwright-core`'s mock serves it as a dongle on another wire line (CLI-66), so
the update is tested against a firmware whose API the host's generated client refuses.

These items never change shape in `portwright_api`: a change here breaks the update of every dongle in the field.
