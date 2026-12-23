//! The firmware assets of a GitHub release (PKG-14) and their signature (CLI-61): the checks and the files, without a
//! person or the network.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use portwright_core::release;
use portwright_core::signature::{self, ReleaseKey};

/// The workspace version, when `tag` is its tag.
pub(crate) fn version_of(tag: &str) -> anyhow::Result<semver::Version> {
    let version: semver::Version = env!("CARGO_PKG_VERSION").parse()?;
    anyhow::ensure!(
        tag == format!("v{version}"),
        "tag {tag} is not the workspace version v{version}"
    );
    Ok(version)
}

fn read(path: &Path) -> anyhow::Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("reading {}", path.display()))
}

/// The bytes of a firmware ELF that passes the checks `pw fw update` makes before it writes: segments inside the
/// flash, a valid header, and `version` in the image itself, so that an older build is not released as this one.
pub(crate) fn read_firmware(elf: &Path, version: &semver::Version) -> anyhow::Result<Vec<u8>> {
    let bytes = read(elf)?;
    release::release_image(&bytes, &elf.display().to_string(), version)?;
    Ok(bytes)
}

/// Where a release build of `checkout` writes the firmware ELF.
const BUILT_ELF: &str = "fw/portwright/target/thumbv6m-none-eabi/release/portwright";

/// Builds the firmware of `checkout` in release, with cargo's output on the terminal, and gives its ELF.
pub(crate) fn build(checkout: &Path) -> anyhow::Result<PathBuf> {
    let status = std::process::Command::new("cargo")
        .current_dir(checkout.join("fw/portwright"))
        // `--target-dir`: the ELF is written where it is read, whatever CARGO_TARGET_DIR says
        .args(["build", "--release", "--locked", "--target-dir", "target"])
        // the firmware has its own toolchain, and `cargo run` hands down the one of this program
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("CARGO")
        .status()
        .context("running cargo")?;
    anyhow::ensure!(status.success(), "the firmware build failed");
    Ok(checkout.join(BUILT_ELF))
}

/// Checks the tag and the image, then writes the image and its checksum file under the names `pw fw update` looks
/// for (`portwright_core::release`). A signature from an earlier run is removed: it is of another image.
pub(crate) fn fw_release(tag: &str, elf: &Path, out_dir: &Path) -> anyhow::Result<()> {
    let version = version_of(tag)?;
    let bytes = read_firmware(elf, &version)?;
    let (elf_name, checksum_name) = release::asset_names(&version);
    std::fs::create_dir_all(out_dir)?;
    let old_signature = out_dir.join(release::signature_name(&elf_name));
    match std::fs::remove_file(&old_signature) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("removing {}", old_signature.display()));
        }
        _ => {}
    }
    std::fs::write(out_dir.join(&elf_name), &bytes)?;
    std::fs::write(
        out_dir.join(&checksum_name),
        release::checksum_file(&elf_name, &bytes),
    )?;
    println!(
        "xtask: wrote {elf_name} and {checksum_name} to {}",
        out_dir.display()
    );
    Ok(())
}

/// The name of the key among `accepted` that signed the firmware files of release `version` in `dir`.
pub(crate) fn check(
    version: &semver::Version,
    dir: &Path,
    accepted: &[ReleaseKey],
) -> anyhow::Result<String> {
    let (elf_name, checksum_name) = release::asset_names(version);
    let elf = read(&dir.join(&elf_name))?;
    let checksum = read(&dir.join(checksum_name))?;
    let signature = read(&dir.join(release::signature_name(&elf_name)))?;
    let checked = release::check_files(accepted, version, &elf, &checksum, &signature)
        .context("pw would refuse this release")?;
    Ok(checked.signed_by)
}

pub(crate) fn ensure_keys(keys: &[ReleaseKey]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !keys.is_empty(),
        "RELEASE_KEYS in portwright-core/src/signature.rs is empty: no pw would accept the signature"
    );
    Ok(())
}

/// The signature file of `image` with `statement`, and the name of the key among `accepted` that `pw` checks it with.
pub(crate) fn sign(
    secret: &minisign::SecretKey,
    image: &[u8],
    statement: &str,
    accepted: &[ReleaseKey],
) -> anyhow::Result<(String, String)> {
    let kind = secret.algorithm();
    anyhow::ensure!(
        kind == minisign::KeyAlgorithm::Ed25519,
        "the secret key is an {kind} key, and pw accepts only Ed25519 ones: `minisign -G -E` makes one"
    );
    let signature = minisign::sign(None, secret, image, Some(statement), None)
        .context("signing the image")?
        .into_string();
    // the check `pw` makes, so a signature it would refuse is never uploaded
    let key = signature::verify(accepted, image, &signature, statement)
        .context("pw would refuse this signature")?;
    Ok((signature, key.name.clone().into_owned()))
}

/// Refuses to go on unless `checkout` is the commit of `tag`, without changes.
pub(crate) fn ensure_checkout_is(checkout: &Path, tag: &str) -> anyhow::Result<()> {
    let changes = git(checkout, &["status", "--porcelain"])?;
    anyhow::ensure!(
        changes.is_empty(),
        "the checkout has uncommitted changes:\n{changes}"
    );
    let head = git(checkout, &["rev-parse", "HEAD"])?;
    let tag_commit = format!("refs/tags/{tag}^{{commit}}");
    let tagged = git(checkout, &["rev-parse", "--verify", &tag_commit])?;
    anyhow::ensure!(
        head == tagged,
        "the checkout is at {head}, tag {tag} is {tagged}"
    );
    Ok(())
}

/// What `git` prints for `args` in `dir`, without the last line end.
pub(crate) fn git(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .context("running git")?;
    anyhow::ensure!(
        out.status.success(),
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim_end()
    );
    Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use minisign::{KeyAlgorithm, KeyPair};
    use portwright_core::mock::release::mock_firmware_elf;

    use super::*;

    /// A key pair made for one test run only, and its public half as an accepted key.
    pub(crate) fn test_key() -> (KeyPair, ReleaseKey) {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
        let key = ReleaseKey {
            name: "test-only".into(),
            public_key: pair.pk.to_base64().into(),
        };
        (pair, key)
    }

    #[test]
    fn a_signature_made_here_is_one_pw_accepts() {
        let (pair, key) = test_key();
        let (signature, signed_by) =
            sign(&pair.sk, b"image", "statement", std::slice::from_ref(&key)).unwrap();
        assert_eq!(signed_by, "test-only");
        signature::verify(&[key], b"image", &signature, "statement").unwrap();
    }

    #[test]
    fn a_key_pw_does_not_accept_signs_nothing() {
        let (pair, _) = test_key();
        let (_, other) = test_key();
        let e = sign(&pair.sk, b"image", "statement", &[other]).unwrap_err();
        assert_eq!(e.to_string(), "pw would refuse this signature");
    }

    /// minisign 2 makes such a key unless `-E` asks for Ed25519.
    #[test]
    fn another_kind_of_key_signs_nothing() {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
        let (_, key) = test_key();
        let e = sign(&pair.sk, b"image", "statement", &[key]).unwrap_err();
        assert_eq!(
            e.to_string(),
            "the secret key is an SLH-DSA key, and pw accepts only Ed25519 ones: `minisign -G -E` makes one"
        );
    }

    pub(crate) const TAG: &str = concat!("v", env!("CARGO_PKG_VERSION"));

    /// A firmware ELF of `version` in `dir`.
    pub(crate) fn firmware(dir: &Path, version: &semver::Version) -> PathBuf {
        let number = |n: u64| u32::try_from(n).unwrap();
        let path = dir.join("portwright");
        let version = [version.major, version.minor, version.patch].map(number);
        std::fs::write(&path, mock_firmware_elf(version)).unwrap();
        path
    }

    #[test]
    fn a_release_is_published_only_with_all_three_files_that_match() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("fw");
        let version = version_of(TAG).unwrap();
        let elf = firmware(dir.path(), &version);
        let (pair, key) = test_key();
        let keys = [key];
        let (elf_name, checksum_name) = release::asset_names(&version);
        let signature_path = out.join(release::signature_name(&elf_name));

        fw_release(TAG, &elf, &out).unwrap();
        let e = check(&version, &out, &keys).unwrap_err();
        assert!(e.to_string().contains(".elf.minisig"), "{e}");

        let statement = signature::statement(&elf_name, &version);
        let image = std::fs::read(&elf).unwrap();
        let (signature, _) = sign(&pair.sk, &image, &statement, &keys).unwrap();
        std::fs::write(&signature_path, signature).unwrap();
        assert_eq!(check(&version, &out, &keys).unwrap(), "test-only");
        let (_, other) = test_key();
        let e = check(&version, &out, &[other]).unwrap_err();
        assert_eq!(e.to_string(), "pw would refuse this release");

        // the next build is another image: the old signature must not be uploaded with it
        fw_release(TAG, &elf, &out).unwrap();
        assert!(!signature_path.exists());

        std::fs::remove_file(out.join(&checksum_name)).unwrap();
        let e = check(&version, &out, &keys).unwrap_err();
        assert!(e.to_string().contains(&checksum_name), "{e}");
    }

    /// An ELF left from an earlier version, where the build was expected to write.
    #[test]
    fn an_image_of_another_version_is_not_released() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("fw");
        let elf = firmware(dir.path(), &semver::Version::new(0, 0, 1));
        let e = fw_release(TAG, &elf, &out).unwrap_err();
        assert!(e.to_string().contains("says it is version 0.0.1"), "{e}");
        assert!(!out.exists());
    }

    /// A repository at `dir` with one commit, tagged [TAG].
    pub(crate) fn git_repo(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(".gitignore"), "target\n").unwrap();
        let commit = ["-c", "user.name=test", "-c", "user.email=test@example.com"];
        let commit = [
            &commit[..],
            &[
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ],
            &["commit", "-qm", "test"],
        ]
        .concat();
        for args in [&["init", "-q"][..], &["add", "."], &commit] {
            git(dir, args).unwrap();
        }
        git(dir, &["update-ref", &format!("refs/tags/{TAG}"), "HEAD"]).unwrap();
        dir.to_owned()
    }

    #[test]
    fn only_the_unchanged_checkout_of_the_tag_is_signed() {
        let dir = tempfile::tempdir().unwrap();
        let repo = git_repo(dir.path());
        ensure_checkout_is(&repo, TAG).unwrap();
        assert!(ensure_checkout_is(&repo, "v0.0.1").is_err());

        std::fs::write(repo.join("new"), "").unwrap();
        let e = ensure_checkout_is(&repo, TAG).unwrap_err();
        assert!(e.to_string().contains("uncommitted changes"), "{e}");
        std::fs::remove_file(repo.join("new")).unwrap();

        let tree = git(&repo, &["rev-parse", "HEAD^{tree}"]).unwrap();
        let author = ["-c", "user.name=test", "-c", "user.email=test@example.com"];
        let args = [&author[..], &["commit-tree", "-m", "other", &tree]].concat();
        let other = git(&repo, &args).unwrap();
        git(&repo, &["update-ref", &format!("refs/tags/{TAG}"), &other]).unwrap();
        let e = ensure_checkout_is(&repo, TAG).unwrap_err();
        assert!(e.to_string().contains("the checkout is at"), "{e}");
    }

    #[test]
    fn signing_needs_a_release_key_in_the_build() {
        let e = ensure_keys(&[]).unwrap_err();
        assert!(e.to_string().contains("RELEASE_KEYS"), "{e}");
    }

    #[test]
    fn only_the_tag_of_the_workspace_version_is_released() {
        assert_eq!(format!("v{}", version_of(TAG).unwrap()), TAG);
        assert!(version_of("v0.0.1").is_err());
    }
}
