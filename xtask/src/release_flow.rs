//! Signing and publishing a release's firmware with the maintainer at the terminal (CLI-61): `just release-sign`, and
//! its steps on their own. Why each step is there: `design/packaging/index.md`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use portwright_core::release;
use portwright_core::signature::{self, RELEASE_KEYS, ReleaseKey};
use vc_prompt::{Frame, Person, Terminal, confirm};
use vc_release_key::{Attachment, KeyText};
use vc_steps::Step;

use crate::firmware;
use crate::github::{self, GitHub};

/// Where the image, its checksum and its signature are, in a checkout.
pub(crate) const SIGNED_DIR: &str = "target/dist/fw";
/// Where the files that GitHub serves are downloaded to.
const DOWNLOAD_DIR: &str = "target/dist/fw-check";
/// Where `just release-sign` makes its checkouts, one per version, in the main checkout.
const CHECKOUTS_DIR: &str = "target/release-sign";

/// The entry with the signing key in the KeePassXC database, and the key's name among its attachments.
const ENTRY: &str = "Portwright signing key";
const ATTACHMENT: &str = "portwright-fw-2027.key";
/// Environment variables with the database's path, the first one that is set counts.
const DATABASE_VARIABLES: [&str; 2] = ["PORTWRIGHT_RELEASE_KDBX", "SCOPEWRIGHT_RELEASE_KDBX"];

pub(crate) const DATABASE_HELP: &str = "The key is the attachment portwright-fw-2027.key of the entry \"Portwright \
     signing key\" in the KeePassXC database at PORTWRIGHT_RELEASE_KDBX (SCOPEWRIGHT_RELEASE_KDBX when that is not \
     set). keepassxc-cli reads it; it is never written to a file.";

/// Builds, signs and publishes the release `tag` from the current directory, a checkout of it.
pub(crate) fn release_sign(tag: &str) -> anyhow::Result<()> {
    let mut terminal = Terminal::new()?;
    let mut flow = Flow::new(tag, &mut terminal)?;
    // before the build: what is missing should not show after minutes
    firmware::ensure_checkout_is(&flow.checkout, tag)?;
    let key = key_in_database(|name| std::env::var_os(name))?;
    flow.github.check()?;

    let step = Step::start_with_output(format!("Building the firmware of {tag}"));
    let elf = firmware::build(&flow.checkout)?;
    firmware::fw_release(tag, &elf, &flow.signed_dir())?;
    step.done("Built the firmware");

    firmware::ensure_checkout_is(&flow.checkout, tag)?;
    flow.sign(&Key::Database(key))?;
    flow.publish()
}

/// Signs what `fw-release` wrote, with the key in the file `key` or in the KeePassXC database.
pub(crate) fn fw_sign(tag: &str, key: Option<PathBuf>) -> anyhow::Result<()> {
    let mut terminal = Terminal::new()?;
    let mut flow = Flow::new(tag, &mut terminal)?;
    firmware::ensure_checkout_is(&flow.checkout, tag)?;
    let key = match key {
        Some(file) => Key::File(file),
        None => Key::Database(key_in_database(|name| std::env::var_os(name))?),
    };
    flow.sign(&key)
}

/// Publishes what `fw-sign` signed, after a question.
pub(crate) fn fw_publish(tag: &str) -> anyhow::Result<()> {
    let mut terminal = Terminal::new()?;
    let mut flow = Flow::new(tag, &mut terminal)?;
    flow.github.check()?;
    flow.publish()
}

/// Checks the files that GitHub serves for `tag`.
pub(crate) fn fw_check(tag: &str) -> anyhow::Result<()> {
    let version = firmware::version_of(tag)?;
    firmware::ensure_keys(RELEASE_KEYS)?;
    let checkout = std::env::current_dir()?;
    check_uploaded(&GitHub::new(), &version, &checkout, RELEASE_KEYS)
}

/// Downloads the files of the release `version`, and makes the checks `pw` makes.
fn check_uploaded(
    github: &GitHub,
    version: &semver::Version,
    checkout: &Path,
    keys: &[ReleaseKey],
) -> anyhow::Result<()> {
    let step = Step::start("Downloading the files from GitHub again and checking them as pw does");
    let dir = checkout.join(DOWNLOAD_DIR);
    github::clear_downloads(&dir)?;
    github.download(&format!("v{version}"), &dir)?;
    let signed_by = firmware::check(version, &dir, keys)?;
    step.done(&format!(
        "GitHub serves all three files of v{version}, signed by key {signed_by}"
    ));
    Ok(())
}

/// The signing key in the KeePassXC database that the environment names, once that and `keepassxc-cli` are found.
/// `variable` reads a variable.
fn key_in_database(variable: impl Fn(&str) -> Option<OsString>) -> anyhow::Result<Attachment> {
    let [name, _] = DATABASE_VARIABLES;
    let mut paths = DATABASE_VARIABLES.iter().filter_map(|name| variable(name));
    let path = paths.find(|path| !path.is_empty()).with_context(|| {
        format!("set {name} to the path of the KeePassXC database with the entry \"{ENTRY}\"")
    })?;
    let key = Attachment::new(path, ENTRY, ATTACHMENT);
    key.check().with_context(|| {
        format!("no way to the signing key; {name} holds the full path of its KeePassXC database")
    })?;
    Ok(key)
}

/// Where the secret key is.
enum Key {
    File(PathBuf),
    Database(Attachment),
}

/// What a password that never came right means for the release.
const NOT_SIGNED: &str = "nothing was signed";

/// One release on its way from the image to GitHub.
struct Flow<'a> {
    tag: String,
    version: semver::Version,
    checkout: PathBuf,
    /// The keys `pw` accepts
    keys: &'a [ReleaseKey],
    github: GitHub,
    person: &'a mut dyn Person,
}

impl<'a> Flow<'a> {
    fn new(tag: &str, person: &'a mut dyn Person) -> anyhow::Result<Self> {
        let version = firmware::version_of(tag)?;
        firmware::ensure_keys(RELEASE_KEYS)?;
        Ok(Self {
            tag: tag.to_owned(),
            version,
            checkout: std::env::current_dir()?,
            keys: RELEASE_KEYS,
            github: GitHub::new(),
            person,
        })
    }

    fn signed_dir(&self) -> PathBuf {
        self.checkout.join(SIGNED_DIR)
    }

    /// Signs the image in [SIGNED_DIR], and writes the signature next to it.
    fn sign(&mut self, key: &Key) -> anyhow::Result<()> {
        let (elf_name, _) = release::asset_names(&self.version);
        let elf = self.signed_dir().join(&elf_name);
        let image = firmware::read_firmware(&elf, &self.version)?;
        let statement = signature::statement(&elf_name, &self.version);
        let checksum = release::checksum_file(&elf_name, &image);
        // `sha256sum` format: the hash, then the name
        let hash = checksum.split_whitespace().next().unwrap_or_default();
        // what the passwords are asked for, in the first frame
        let with_facts = |frame: Frame| {
            frame
                .field("Release", &self.tag)
                .field("File", &elf_name)
                .field("SHA-256", hash)
                .field("Signs", &statement)
        };

        let key_frame = Frame::new("Your turn: the password of the signing key").text(
            "The key has a password of its own. Opening the key takes a moment and 1 GiB of memory, on purpose: it \
             makes guessing the password expensive.",
        );
        let (key_text, key_frame) = match key {
            Key::File(file) => {
                let text = KeyText::from_file(file)?;
                let frame = with_facts(key_frame).field("Key", file.display().to_string());
                (text, frame)
            }
            Key::Database(attachment) => {
                let frame = Frame::new("Your turn: the password of the KeePassXC database").text(
                    "The signing key is an attachment in this database. The password opens it once, to read the key.",
                );
                let frame = with_facts(frame)
                    .field("Database", attachment.database().display().to_string())
                    .field("Entry", ENTRY);
                self.person.show(&frame);
                let text = attachment
                    .ask(self.person, "Database password")
                    .context(NOT_SIGNED)?;
                (text, key_frame.field("Key", ATTACHMENT))
            }
        };

        self.person.show(&key_frame);
        let secret = key_text
            .ask_open(self.person, "Key password")
            .context(NOT_SIGNED)?;
        drop(key_text);

        let step = Step::start("Signing the image");
        let (signature, signed_by) = firmware::sign(&secret, &image, &statement, self.keys)?;
        drop(secret);
        let name = release::signature_name(&elf_name);
        std::fs::write(self.signed_dir().join(&name), signature)?;
        step.done(&format!("Signed {elf_name} with key {signed_by}"));
        Ok(())
    }

    /// Uploads the signed files, checks what GitHub then serves, and publishes the release, all after a yes. A no is
    /// a normal end.
    fn publish(&mut self) -> anyhow::Result<()> {
        let tag = &self.tag;
        let dir = self.signed_dir();
        let (elf_name, checksum_name) = release::asset_names(&self.version);
        firmware::check(&self.version, &dir, self.keys)
            .with_context(|| format!("the files in {} are not signed", dir.display()))?;
        let files = [
            elf_name.clone(),
            checksum_name,
            release::signature_name(&elf_name),
        ]
        .map(|name| dir.join(name));

        // outside of the frame, so that it can be copied
        eprintln!("\nTo try the image on a board before the answer:");
        eprintln!("  pw fw update {}", shell_word(&files[0]));
        let frame = Frame::new(format!("Your turn: publish {tag}?"))
            .text(format!(
                "A yes uploads the three files to the draft release, checks what GitHub then serves, and publishes. \
                 From then on `pw fw update` offers {tag} to every user."
            ))
            .text("Only y or yes publishes. After any other answer the signed files stay for later.");
        self.person.show(&frame);
        if !confirm(self.person, &format!("Publish {tag}?"))? {
            let justfile = self.checkout.join("justfile");
            eprintln!("\nNot published. The signed files are in {}", dir.display());
            eprintln!("To publish them later:");
            eprintln!("  just -f {} fw-publish {tag}", shell_word(&justfile));
            return Ok(());
        }

        let step = Step::start(format!("Uploading the files to the draft of {tag}"));
        self.github.upload(tag, &files)?;
        step.done("Uploaded the files");
        check_uploaded(&self.github, &self.version, &self.checkout, self.keys)?;
        let step = Step::start(format!("Publishing {tag}"));
        self.github.publish(tag)?;
        step.done(&format!("Published {}", github::release_page(tag)));

        if is_release_checkout(&self.checkout, &self.version)
            && let Err(e) = remove_checkout(&self.checkout)
        {
            // the release is out: no reason to fail
            eprintln!("The checkout {} stays: {e:#}", self.checkout.display());
        }
        Ok(())
    }
}

/// Whether `just release-sign` made `checkout` for `version`.
fn is_release_checkout(checkout: &Path, version: &semver::Version) -> bool {
    checkout.ends_with(Path::new(CHECKOUTS_DIR).join(version.to_string()))
}

/// Removes the linked worktree `checkout`, which git refuses when it holds changes.
fn remove_checkout(checkout: &Path) -> anyhow::Result<()> {
    let worktrees = firmware::git(checkout, &["worktree", "list", "--porcelain"])?;
    // the main one comes first
    let main = worktrees
        .lines()
        .find_map(|line| line.strip_prefix("worktree "))
        .context("git lists no worktree")?;
    let path = checkout.to_str().context("its path is not UTF-8")?;
    firmware::git(Path::new(main), &["worktree", "remove", path])?;
    Ok(())
}

/// `path` as one word of a shell command.
fn shell_word(path: &Path) -> String {
    let path = path.display().to_string();
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
    if path.chars().all(plain) {
        path
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

#[cfg(all(test, unix))]
mod tests;
