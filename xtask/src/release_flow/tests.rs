//! The whole flow with a scripted person, a stand-in for `gh`, one for `keepassxc-cli`, and a throw-away key.

use std::os::unix::fs::PermissionsExt as _;

use tempfile::TempDir;
use vc_prompt::Script;

use super::*;
use crate::firmware::tests::{TAG, firmware, git_repo};

/// Opens fast: its key derivation is as cheap as the format allows.
const KEY: &str = "untrusted comment: throw-away key of the tests, password: key password
RWRTY0IyAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAgAAAAAAAAAAAEAAAAAAA+0f5FCjmDh/+RlqtTrQX0AZ6KeBpFX8VsafoHkFHxVNcfCAh3HwTEGGhHE9ckoApePIGb8sTAXXfOvHy1xTZlTTkwf4bh94OqmTiLl3RqjyV4bPFeIhuUzYrNUAnfTzTXl4s7lMf7qA=
";
const PUBLIC_KEY: &str = "RWRvid02LuiP8irqSIuQXB8BMVWk1ZFCN9V+Xi2PbW8U5fJ2BixWIFWO";

/// Serves what was uploaded, and writes each of its commands to `gh.log`.
const GH: &str = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
echo "$1 $2 $3" >> gh.log
case "$2" in
upload) shift 6; cp "$@" served ;;
download) mkdir -p "$9" && cp served/* "$9" ;;
esac
"#;

const KEEPASSXC: &str = r#"#!/bin/sh
[ "$1" = --version ] && exit
read -r password
[ "$password" = "database password" ] && exec cat "$(dirname "$0")/key"
echo "Error while reading the database: Invalid credentials were provided, please try again." >&2
exit 1
"#;

/// A checkout with the built images, and the programs the flow runs.
struct Bench {
    dir: TempDir,
    checkout: PathBuf,
    keys: [ReleaseKey; 1],
}

impl Bench {
    fn new(checkout: impl FnOnce(&Path) -> PathBuf) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let checkout = checkout(dir.path());
        for (name, text) in [("gh", GH), ("keepassxc-cli", KEEPASSXC)] {
            let path = dir.path().join(name);
            std::fs::write(&path, text).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.path().join("key"), KEY).unwrap();
        std::fs::write(dir.path().join("db.kdbx"), "").unwrap();
        std::fs::create_dir(dir.path().join("served")).unwrap();
        let built = firmware(dir.path(), &firmware::version_of(TAG).unwrap());
        firmware::fw_release(TAG, &built, &checkout.join(SIGNED_DIR)).unwrap();
        Self {
            dir,
            checkout,
            keys: [ReleaseKey {
                name: "test-only".into(),
                public_key: PUBLIC_KEY.into(),
            }],
        }
    }

    fn plain() -> Self {
        Self::new(|dir| dir.join("checkout"))
    }

    fn flow<'a>(&'a self, person: &'a mut Script) -> Flow<'a> {
        Flow {
            tag: TAG.to_owned(),
            version: firmware::version_of(TAG).unwrap(),
            checkout: self.checkout.clone(),
            keys: &self.keys,
            github: GitHub {
                program: self.dir.path().join("gh"),
            },
            person,
        }
    }

    fn key(&self) -> Key {
        let key = Attachment::new(self.dir.path().join("db.kdbx"), ENTRY, ATTACHMENT)
            .with_program(self.dir.path().join("keepassxc-cli"));
        Key::Database(key)
    }

    fn sign(&self) {
        let mut person = Script::new(["database password", "key password"]);
        self.flow(&mut person).sign(&self.key()).unwrap();
    }

    /// How many of the two signatures are there.
    fn signatures(&self) -> usize {
        let version = firmware::version_of(TAG).unwrap();
        FirmwareVariant::ALL
            .iter()
            .map(|variant| release::signature_name(&release::asset_names(*variant, &version).0))
            .filter(|name| self.checkout.join(SIGNED_DIR).join(name).exists())
            .count()
    }

    /// The commands `gh` got.
    fn gh_log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("gh.log")).unwrap_or_default()
    }
}

#[test]
fn two_passwords_and_a_yes_publish_a_release() {
    let bench = Bench::plain();
    let mut person = Script::new(["wrong", "database password", "key password", "yes"]);
    let mut flow = bench.flow(&mut person);
    flow.sign(&bench.key()).unwrap();
    flow.publish().unwrap();

    let gh = format!("release upload {TAG}\nrelease download {TAG}\nrelease edit {TAG}\n");
    assert_eq!(bench.gh_log(), gh);
    // the first frame says what is signed
    let first = &person.seen[0];
    let version = firmware::version_of(TAG).unwrap();
    let [standard, lab] = FirmwareVariant::ALL.map(|v| release::asset_names(v, &version).0);
    let facts = [
        TAG,
        &standard,
        &lab,
        "SHA-256",
        "variant=standard",
        "variant=lab",
    ];
    for fact in facts.into_iter().chain(["board=", "db.kdbx", ENTRY]) {
        assert!(first.contains(fact), "no {fact}:\n{first}");
    }
    let seen = person.seen.join("\n");
    assert!(!seen.contains("key password"), "{seen}");
    let served = std::fs::read_dir(bench.dir.path().join("served")).unwrap();
    assert_eq!(served.count(), 6);
}

#[test]
fn a_no_uploads_nothing_and_is_no_error() {
    let bench = Bench::plain();
    bench.sign();
    for answer in ["", "n", "yess"] {
        let mut person = Script::new([answer]);
        bench.flow(&mut person).publish().unwrap();
    }
    assert_eq!(bench.gh_log(), "");
    assert_eq!(bench.signatures(), 2);
}

#[test]
fn three_wrong_passwords_sign_nothing() {
    let bench = Bench::plain();
    for typed in [
        ["wrong-1", "wrong-2", "wrong-3", ""],
        ["database password", "wrong-1", "wrong-2", "wrong-3"],
    ] {
        let mut person = Script::new(typed);
        let e = bench.flow(&mut person).sign(&bench.key()).unwrap_err();
        let e = format!("{e:#}");
        assert!(e.starts_with("nothing was signed: "), "{e}");
        assert!(e.ends_with("wrong 3 times") && !e.contains("wrong-"), "{e}");
        assert_eq!(bench.signatures(), 0);
    }
}

#[test]
fn a_key_pw_does_not_accept_leaves_no_signature() {
    let mut bench = Bench::plain();
    bench.keys = [firmware::tests::test_key().1];
    let mut person = Script::new(["database password", "key password"]);
    let e = bench.flow(&mut person).sign(&bench.key()).unwrap_err();
    assert_eq!(e.to_string(), "pw would refuse this signature");
    assert_eq!(bench.signatures(), 0);
}

#[test]
fn what_is_not_signed_is_not_published() {
    let bench = Bench::plain();
    let mut person = Script::new(["yes"]);
    let e = bench.flow(&mut person).publish().unwrap_err();
    assert!(e.to_string().ends_with("are not signed"), "{e}");
    assert_eq!(person.typed, ["yes"]);
    assert_eq!(bench.gh_log(), "");
}

/// One of the two signatures is missing: neither variant goes out.
#[test]
fn one_variant_alone_is_not_published() {
    let bench = Bench::plain();
    bench.sign();
    let version = firmware::version_of(TAG).unwrap();
    let (lab, _) = release::asset_names(FirmwareVariant::Lab, &version);
    let signature = bench
        .checkout
        .join(SIGNED_DIR)
        .join(release::signature_name(&lab));
    std::fs::remove_file(signature).unwrap();
    let mut person = Script::new(["yes"]);
    let e = bench.flow(&mut person).publish().unwrap_err();
    assert!(e.to_string().ends_with("are not signed"), "{e}");
    assert_eq!(bench.gh_log(), "");
}

/// GitHub serves another file than the one uploaded.
#[test]
fn a_release_that_fails_the_check_stays_a_draft() {
    let bench = Bench::plain();
    bench.sign();
    let served = r#"cp served/* "$9""#;
    let changed = format!(r#"{served}; for elf in "$9"/*.elf; do echo changed >> "$elf"; done"#);
    let gh = GH.replace(&format!(r#"&& {served}"#), &format!("&& {changed}"));
    std::fs::write(bench.dir.path().join("gh"), gh).unwrap();
    let mut person = Script::new(["y"]);
    let e = bench.flow(&mut person).publish().unwrap_err();
    assert_eq!(e.to_string(), "pw would refuse this release");
    assert!(!bench.gh_log().contains("edit"), "{}", bench.gh_log());
}

#[test]
fn the_checkout_goes_once_the_release_is_out() {
    let bench = Bench::new(|dir| {
        let main = git_repo(&dir.join("main"));
        let checkout = main.join(CHECKOUTS_DIR).join(&TAG[1..]);
        let path = checkout.to_str().unwrap();
        firmware::git(&main, &["worktree", "add", "--detach", path, TAG]).unwrap();
        checkout
    });
    firmware::ensure_checkout_is(&bench.checkout, TAG).unwrap();
    bench.sign();
    let mut person = Script::new(["n"]);
    bench.flow(&mut person).publish().unwrap();
    assert!(bench.checkout.exists());
    let mut person = Script::new(["y"]);
    bench.flow(&mut person).publish().unwrap();
    assert!(!bench.checkout.exists());
}

#[test]
fn the_first_variable_that_is_set_names_the_database() {
    let e = key_in_database(|_| None).unwrap_err();
    assert!(
        e.to_string().starts_with("set PORTWRIGHT_RELEASE_KDBX"),
        "{e}"
    );
    let e = key_in_database(|name| {
        let set = if name.starts_with("PORT") {
            ""
        } else {
            "/no/such.kdbx"
        };
        Some(set.into())
    })
    .unwrap_err();
    let e = format!("{e:#}");
    assert!(e.contains("PORTWRIGHT_RELEASE_KDBX"), "{e}");
    assert!(
        e.ends_with("there is no KeePassXC database /no/such.kdbx"),
        "{e}"
    );
}

#[test]
fn a_path_with_a_space_is_one_word_of_a_command() {
    assert_eq!(shell_word(Path::new("/a/b-1.elf")), "/a/b-1.elf");
    assert_eq!(shell_word(Path::new("/a b/it's")), r"'/a b/it'\''s'");
}
