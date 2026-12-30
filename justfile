# `just jobs=N <recipe>` caps build and test parallelism for that run (verify, test, lint, check and anything
# else that builds); unset leaves CARGO_BUILD_JOBS and the test thread counts as they are.
jobs := ""
export CARGO_BUILD_JOBS := if jobs != "" { jobs } else { env_var_or_default('CARGO_BUILD_JOBS', num_cpus()) }
export NEXTEST_TEST_THREADS := if jobs != "" { jobs } else { env_var_or_default('NEXTEST_TEST_THREADS', 'num-cpus') }
export RUST_TEST_THREADS := if jobs != "" { jobs } else { env_var_or_default('RUST_TEST_THREADS', num_cpus()) }

alias ci := verify
alias cheat := cheatsheet
alias fmt := format
alias fmt-check := format-check

# List all available targets/actions
default:
    @just --list

# Open the just cheet sheet in the browser
[group: 'just']
cheatsheet:
    uv run python -m webbrowser -t https://cheatography.com/linux-china/cheat-sheets/justfile/

# The book kit: cards, glossary, abbreviations, lexers, figures, terminal recordings, the footer stamp and the `vz`
# command, with its tested Zensical pinned as an extra, so this one pin covers both. A commit from git, the first
# with `vhrd_zensical.facts`, until a release tag has it: the first run of a new pin builds the kit's Rust part
# (1-2 minutes, needs rustup)
kit := "vhrd-zensical[zensical] @ git+https://github.com/vhrdtech/vhrd_zensical@22a710054e4abff68ace6909b3c998cf99e6a2d1"

# Build the book into site/, warnings are errors: a link to a missing page, anchor or figure fails; then every
# internal link, image and anchor of the built site is checked (`vz check --links`; `--external` is not run here)
[group: 'docs']
build-docs: book-facts book-check book-review
    uv run --with "{{ kit }}" vz build --name portwright -- --strict
    uv run --with "{{ kit }}" vz check --links

# Serve the book at http://localhost:8000 and rebuild it on every change
[group: 'docs']
serve-docs: book-facts book-review
    uv run --with "{{ kit }}" vz serve --name portwright

# The board snapshot the book draws B153 rev B from (docs/figures/b153.board.toml), pulled again from the board in the
# hw repo checked out beside this one; `--check` only says whether the snapshot is older than the board
[group: 'docs']
board-pull *ARGS:
    uv run --with "{{ kit }}" vz board pull {{ ARGS }} ../hw/b153_portwright/source/b153b/b153b_portwright.kicad_pcb --to docs/figures/b153.board.toml

# The book's frame (book_checks.toml): the nav in level order, a level on every page, no page twice, no bare `rust`
# fence, no generated file that no page includes, figures drawn with the kit's classes; and the product facts of
# spec/*.kdl (also in `just test`). Needs glossator 0.2.0, as `book-facts` does
[group: 'docs']
book-check:
    glossator facts check
    uv run --with "{{ kit }}" vz check

# Write the book's generated outputs (docs/generated/) again: every test named `book_output*`, the `pw` transcripts
# of portwright_bench and the Python examples' outputs, all against mock scenes; a stale file fails `just test`.
# Board recordings (`board/`) stay: no test writes them. pytest's exit 5 means no Python output test exists yet
[group: 'docs']
book-outputs:
    fd -t f -E board . docs/generated -X rm
    WW_BOOK_OUTPUTS=write WW_OFFLINE=1 cargo test --workspace --all-features --locked book_output
    WW_BOOK_OUTPUTS=write uv run --project portwright-py pytest portwright-py/tests -q -k book_output || test $? -eq 5

# The product facts of spec/*.kdl as target/vz/facts.json, which the pages read their numbers from. Needs glossator:
# cargo install --locked --git https://github.com/romixlab/glossator --tag v0.2.0 glossator_cli
[group: 'docs']
book-facts:
    mkdir -p target/vz
    glossator facts export --out target/vz/facts.json

# What is proofread, for the read badge and review marks; without glossator the book shows none
[group: 'docs']
book-review:
    if command -v glossator >/dev/null; then mkdir -p target/vz && glossator book export > target/vz/review.json; fi

# Typst flags of the lab book: the vhrd package's fonts and the build stamp on every page
labs-fonts := env("HOME") / ".local/share/typst/packages/local/vhrd/0.9.18/fonts"
labs-flags := "--root . --font-path " + labs-fonts + " --input git=" + `git describe --always --dirty --exclude '*'` + " --input 'built=" + `date +'%-d %b %Y %H:%M'` + "'"

# Lab book for the website: HTML pages, the book and every lab as PDF, into site/labs
[group: 'docs']
build-labs:
    typst compile {{ labs-flags }} --features html,bundle -f bundle labs/site.typ site/labs

# The whole lab book as one PDF, into target/labs
[group: 'docs']
labs-book:
    mkdir -p target/labs
    typst compile {{ labs-flags }} labs/book.typ target/labs/portwright-lab-book.pdf

# One lab as PDF, rebuilt on every save while writing it, e.g. `just lab phone-charging`
[group: 'docs']
lab SLUG:
    mkdir -p target/labs
    typst watch {{ labs-flags }} --input lab={{ SLUG }} labs/preview.typ target/labs/{{ SLUG }}.pdf

# Rust edition, used when formatting individual files. `cargo fmt` reads
# this from Cargo.toml, but a bare `rustfmt` invocation does not and
# would otherwise fall back to edition 2015.
edition := "2024"

# Run rustfmt either on the workspace or specific files
[group: 'rust']
[positional-arguments]
format *FILES:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ $# -eq 0 ]; then
        cargo fmt --all
    else
        rustfmt --edition {{ edition }} "$@"
    fi

# Check formatting without writing changes (workspace or individual FILES)
[group: 'rust']
[positional-arguments]
format-check *FILES:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ $# -eq 0 ]; then
        cargo fmt --all --check
    else
        rustfmt --edition {{ edition }} --check "$@"
    fi

# Lint (warnings are errors)
[group: 'rust']
clippy:
    cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
    cargo clippy -p portwright-core --no-default-features --locked -- -D warnings

# Run check on the workspace
[group: 'rust']
check:
    cargo check --workspace --all-targets --all-features --locked

# The tests. `just test`: all of them (test-all), the gate run before merging. `just test --changed`: only the
# workspace crates changed against main and the crates that depend on them, what to run before opening a PR
# (uses our internal tooling when available, otherwise falls back to the full suite).
# WW_OFFLINE: WireWeaver clients look API snapshots up offline, so no test fetches over the network or waits on it
test *flags:
    WW_OFFLINE=1 {{ if flags == "--changed" { "changedtests run" } else { just_executable() + " test-all " + flags } }}

# Run all tests
[group: 'rust']
test-all:
    cargo test --workspace --all-features --locked --no-fail-fast
    {{just_executable()}} py-test
    {{just_executable()}} book-check

# Compare portwright_api with its snapshots (api_snapshots/): fails without the current version's snapshot, or on a
# change without the version bump it needs (docs/evolution/checker_tool.md in wire_weaver)
[group: 'rust']
api-check:
    cargo test -p portwright_api --test evolution

# Save (or refresh) portwright_api's current version snapshot; refuses a version not bumped enough. Commit
# portwright_api/api_snapshots/ with it
[group: 'rust']
api-save:
    WW_API_SAVE=1 cargo test -p portwright_api --test evolution -- --nocapture

# Python packages `portwright` and `pytest-portwright` (portwright-py): build them and run pytest against the mock
[group: 'python']
py-test *ARGS:
    uv run --project portwright-py pytest portwright-py/tests portwright-py/pytest-portwright/tests {{ARGS}}

# Python wheels of `portwright` for this platform and of `pytest-portwright`, into target/dist
[group: 'python']
py-build:
    uv build --wheel --out-dir target/dist portwright-py
    uv build --wheel --out-dir target/dist portwright-py/pytest-portwright

# The lab firmware (FW-123): CAN in the room of the network interface; fw/portwright/Cargo.toml lists its features
fw-lab := "--no-default-features --features lab"

# Firmware format check and clippy (warnings are errors): the standard firmware, the lab firmware, every feature, and
# no default features, so a feature-gated path can't rot unnoticed (FW-23)
[group: 'fw']
[working-directory('fw/portwright')]
fw-lint:
    cargo fmt --check
    cargo clippy --locked --bins --examples -- -D warnings
    cargo clippy --locked --bins --examples {{ fw-lab }} -- -D warnings
    cargo clippy --locked --bins --examples --all-features -- -D warnings
    cargo clippy --locked --bins --examples --no-default-features -- -D warnings

# Build and link the standard and the lab firmware; `just fw-build --release` for the release profile
[group: 'fw']
[working-directory('fw/portwright')]
fw-build *flags:
    cargo build --locked {{ flags }}
    cargo build --locked {{ fw-lab }} {{ flags }}

# Hold every place that can panic in the release images of the standard and the lab firmware to fw/portwright/panics.toml
# (FW-133); `just fw-panics --write` brings its numbers up to date, `just fw-panics --all` prints every place
[group: 'fw']
fw-panics *flags:
    #!/usr/bin/env bash
    set -euo pipefail
    images=fw/portwright/target/panics
    mkdir -p "$images"
    cargo build --locked -p portwright_panics
    # both write the same file, so each is copied before the next
    (cd fw/portwright && cargo build --locked --release)
    cp fw/portwright/target/thumbv6m-none-eabi/release/portwright "$images/standard"
    (cd fw/portwright && cargo build --locked {{ fw-lab }} --release)
    cp fw/portwright/target/thumbv6m-none-eabi/release/portwright "$images/lab"
    cargo run --locked -q -p portwright_panics -- --list fw/portwright/panics.toml {{ flags }} "$images/standard" "$images/lab"

# Build the boot page (fw/boot_page, FW-104) into portwright_boot/boot_page.bin, which every firmware image takes in;
# `just boot-page --check`: is the file what the source builds
[group: 'fw']
boot-page *flags:
    cd fw/boot_page && cargo fmt --check && cargo clippy --locked --release -- -D warnings
    cd fw/boot_page && cargo build --locked --release
    cargo run --locked -q -p portwright_stamp -- page fw/boot_page/target/thumbv6m-none-eabi/release/boot_page portwright_boot/boot_page.bin {{ flags }}

# Format check and clippy (warnings are errors) of the NUCLEO-G0B1RE bench target
[group: 'fw']
[working-directory('fw/console_target')]
fw-lint-console-target:
    cargo fmt --check
    cargo clippy --locked --bins -- -D warnings

# Format check and clippy (warnings are errors) of the bench image for a rev A board, without and with the boot page
[group: 'fw']
[working-directory('fw/bench_b153a')]
fw-lint-bench-b153a:
    cargo fmt --check
    cargo clippy --locked --bins -- -D warnings
    cargo clippy --locked --bins --features boot-page -- -D warnings

# The files to flash are fw/bench_b153a/target/images/1-no-page.bin and 2-boot-page.bin, see its README.md.
# Build the two bench images for a rev A board (FW-120), and run boot-check on the one with the boot page
[group: 'fw']
fw-bench-b153a: && (boot-check "fw/bench_b153a/target/images/2-boot-page.bin")
    cd fw/bench_b153a && cargo build --locked --release -Zunstable-options --artifact-dir target/images/1-no-page
    cd fw/bench_b153a && cargo build --locked --release --features boot-page -Zunstable-options --artifact-dir target/images/2-boot-page
    cargo run --locked -q -p portwright_stamp -- flash fw/bench_b153a/target/images/1-no-page/bench_b153a fw/bench_b153a/target/images/1-no-page.bin
    cargo run --locked -q -p portwright_stamp -- flash fw/bench_b153a/target/images/2-boot-page/bench_b153a fw/bench_b153a/target/images/2-boot-page.bin

# FILE holds the flash from 0x08000000: the page must start its firmware after every reset, and refuse one wrong bit.
# Run the boot page of a flash file on an emulated core (FW-104)
[group: 'fw']
boot-check FILE:
    PORTWRIGHT_FLASH_FILE="$(realpath {{ quote(FILE) }})" cargo test --release --locked -p portwright_boot --features page --test it -- --ignored file::

# Format check and clippy of the host workspace and the firmware, the boot page as built, the static part of verify
[group: 'rust']
lint: format-check clippy fw-lint fw-lint-console-target fw-lint-bench-b153a (boot-page "--check")

# Format check, lint and test
[group: 'rust']
verify: lint test

# Install the git hooks (pre-commit and pre-push)
[group: 'hooks']
hooks-install:
    prek install --install-hooks

# Remove the installed git hooks
[group: 'hooks']
hooks-uninstall:
    prek uninstall

# Run default hooks against every file in the repository
[group: 'hooks']
hooks:
    prek run --all-files

# Run all hooks, including the slower pre-push ones
[group: 'hooks']
hooks-all:
    prek run --all-files --stage pre-push

# Update hook repositories to their latest revisions
[group: 'hooks']
hooks-update:
    prek update

# Update the firmware over USB without a probe (FW-12): build, then `pw fw update` with the built ELF. SERIAL as in
# `pw device list`, VARIANT `standard` or `lab`.
[group: 'fw']
update SERIAL VARIANT="standard":
    cd fw/portwright && cargo build --release --no-default-features --features {{ VARIANT }}
    cargo run -p portwright-cli --bin portwright -- --device {{ SERIAL }} fw update --variant {{ VARIANT }} fw/portwright/target/thumbv6m-none-eabi/release/portwright

# Firmware assets of the GitHub release TAG (PKG-14, PKG-22): release builds of both variants, then
# `portwright-fw-standard-X.Y.Z.elf`, `portwright-fw-lab-X.Y.Z.elf` and the `.sha256` of each in target/dist/fw/, the
# files `pw fw update` downloads (CLI-60). `--target-dir`: the ELF is written where
# xtask reads it, whatever CARGO_TARGET_DIR says
[group: 'fw']
fw-release TAG:
    cargo run --locked -p xtask -- fw-release --tag {{ TAG }}

# CLI-61, on the maintainer's computer only: builds, signs and publishes with the xtask of the tag, in a checkout of the
# tag under target/. It asks for two passwords, and before it publishes. The checkout is removed after publishing; a
# failed run or a no leaves it for the next. Steps: design/packaging/index.md
# Sign and publish the release VERSION
[group: 'fw']
release-sign VERSION:
    test -e target/release-sign/{{ VERSION }} || git worktree add --detach target/release-sign/{{ VERSION }} v{{ VERSION }}
    cd target/release-sign/{{ VERSION }} && cargo run --locked -p xtask -- release-sign --tag v{{ VERSION }}

# CLI-61, on the maintainer's computer only: builds both variants here, then writes a `.minisig` next to each. The key
# comes from the KeePassXC database at PORTWRIGHT_RELEASE_KDBX. The database's password and the key's are asked
# Sign the firmware of the release TAG with the key in KeePassXC
[group: 'fw']
fw-sign TAG: (fw-release TAG)
    cargo run --quiet --locked -p xtask -- fw-sign --tag {{ TAG }}

# CLI-61: asks first, since a published release reaches every user. Then uploads what `fw-sign` wrote to the draft,
# checks what GitHub serves, and publishes the draft. From then on `pw fw update` takes it
# Publish the release TAG with its signed firmware
[group: 'fw']
fw-publish TAG:
    cargo run --locked -p xtask -- fw-publish --tag {{ TAG }}

# Check the firmware files uploaded to the release TAG, before it is published (CLI-61): downloads them and makes the
# checks `pw fw update` makes; a missing file or a wrong signature fails. Finds a draft too
[group: 'fw']
fw-check TAG:
    cargo run --locked -p xtask -- fw-check --tag {{ TAG }}

# The cargo profile `just fw-size` builds. `just fw-profile=release-abort fw-size` is the image without panic texts (FW-128)
fw-profile := "release"

# Build firmware in release, print FLASH/RAM usage (limits from memory.x) and top 25 symbols; extra cargo arguments
# pick the features: just fw-size --no-default-features --features debug-button
[group: 'fw']
[working-directory('fw/portwright')]
fw-size *cargo_args:
    #!/usr/bin/env bash
    set -euo pipefail
    # size report only: hide rustc warnings (does not invalidate the build cache)
    export CARGO_BUILD_WARNINGS=allow
    cargo build --profile {{ fw-profile }} {{ cargo_args }}
    elf=target/thumbv6m-none-eabi/{{ fw-profile }}/portwright
    uv run --quiet scripts/size.py "$elf" memory.x
    if ! cargo bloat --version >/dev/null 2>&1; then
        echo "cargo-bloat not found: cargo install cargo-bloat" >&2
        exit 1
    fi
    cargo bloat --profile {{ fw-profile }} --bin portwright -n 25 {{ cargo_args }}
    if ! cnt --help >/dev/null 2>&1; then
        echo "cnt not found: cargo install cnt_cli" >&2
        exit 1
    fi
    printf "\nCounters:\n"
    cnt list "$elf"
    cnt elf add "$elf"

# Build and install `portwright` on this PC, `pw` as a link to the same executable beside it, and the shell completions
[group: 'install']
install:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --profile deploy --locked -p portwright-cli
    # With binkeep on PATH: the set portwright of deploy/binkeep.toml (kept releases, one copy on PATH); otherwise: cargo install
    if command -v binkeep >/dev/null; then
        binkeep list put portwright "$PWD/deploy/binkeep.toml"
        binkeep install portwright "$PWD/target/deploy"
        bin="$HOME/.local/bin"
    else
        cargo install --path portwright-cli --locked
        bin="${CARGO_INSTALL_ROOT:-${CARGO_HOME:-$HOME/.cargo}}/bin"
    fi
    ln -sf portwright "$bin/pw"
    "$bin/portwright" completions --install

# The bring-up runner as one static binary for x86_64 Linux (CORE-28), to copy to a PC without a toolchain
[group: 'install']
bringup-build:
    rustup target add x86_64-unknown-linux-musl
    cargo build --profile deploy --locked --no-default-features -p portwright_bench --bin pw-bringup --target x86_64-unknown-linux-musl

# Bring this PC up to main: pull, update the sibling checkouts, install, check the installed version is this commit
[group: 'install']
deploy:
    test -z "$(git status --porcelain)" || { echo "local changes, commit or move them first:" >&2; git status --short >&2; exit 1; }
    git pull --ff-only
    just deps-pull
    just install
    portwright --version | grep -qF "($(git rev-parse --short HEAD),"
    portwright --version

# Fast-forward the sibling checkouts (wire_weaver, embedded_bedrock): only matters when the [patch] blocks in Cargo.toml are uncommented
[group: 'rust']
deps-pull:
    git -C ../wire_weaver pull --ff-only
    git -C ../embedded_bedrock pull --ff-only

# Build .deb and .rpm packages: release binary, man pages, completions and the udev rule (PKG-3)
[group: 'package']
package:
    cargo build --release --locked -p portwright-cli
    cargo run -p xtask -- man
    cargo run -p xtask -- completions
    cargo run -p xtask -- udev-rule
    # needs `cargo install cargo-deb cargo-generate-rpm` (docs/reference/installation.md); both fail
    # clearly if missing
    cargo deb --no-build -p portwright-cli
    cargo generate-rpm -p portwright-cli
