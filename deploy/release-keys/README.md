# Release keys

The two minisign public keys that `pw` accepts for a downloaded firmware (CLI-61). `RELEASE_KEYS` in
`portwright-core/src/signature.rs` builds them in from here.

- `2027.pub` signs the firmware of every release.
- `spare.pub` is the next key. It signs only after the first one is lost or stolen.

Both are stock minisign files, made with `minisign -G`. The secret keys never enter the repository. They are encrypted
with a passphrase and stay in the owner's KeePassXC database. `just release-sign X.Y.Z` signs a release, and
`design/packaging/index.md` has all steps.
