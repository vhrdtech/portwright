//! Signatures of firmware releases (CLI-61): who may ship firmware that [crate::release::download] accepts.
//!
//! The maintainer signs a release's image on their own computer (`just fw-sign`), in the minisign format. The secret
//! key is never on GitHub or in the repository. `pw` holds the public keys it accepts ([RELEASE_KEYS]) and writes a
//! downloaded image only when one of them signed it.
//!
//! The signature file is `portwright-fw-VARIANT-X.Y.Z.elf.minisig`. It covers the image and minisign's trusted
//! comment, which holds the [statement]: file name, variant, version, board and revision. A valid signature of another
//! image, variant, version or board therefore does not pass for this one.
//!
//! Only Ed25519 keys are accepted: the one kind every version of the stock `minisign` can check. minisign 2 makes them
//! with `minisign -G -E`.
//!
//! What each party can do, and what stops it, is in `design/packaging/index.md`, "Firmware releases and trust".

use std::borrow::Cow;

use minisign_verify::{PublicKey, Signature};

use crate::variant::FirmwareVariant;

/// The public keys that release images are signed with: the key in use and, before a change of keys, the next one.
///
/// A build without a key refuses every downloaded firmware ([SignatureError::NoKeys]). `design/packaging/index.md` has
/// the steps to add and to change a key.
pub const RELEASE_KEYS: &[ReleaseKey] = &[
    ReleaseKey::new(
        "2027",
        key_line(include_str!("../../deploy/release-keys/2027.pub")),
    ),
    // the next one
    ReleaseKey::new(
        "spare",
        key_line(include_str!("../../deploy/release-keys/spare.pub")),
    ),
];

/// The key in a minisign `.pub` file: its second line, after the comment.
const fn key_line(file: &'static str) -> &'static str {
    let mut start = 0;
    while file.as_bytes()[start] != b'\n' {
        start += 1;
    }
    start += 1;
    let mut end = start;
    while end < file.len() && !file.as_bytes()[end].is_ascii_whitespace() {
        end += 1;
    }
    file.split_at(end).0.split_at(start).1
}

/// The board the firmware of this repository is for.
pub const BOARD: &str = "b153";
/// The board's revision the firmware is for.
pub const REVISION: &str = "B";

/// How the base64 text of a minisign Ed25519 public key starts: the algorithm `Ed`.
const ED25519_KEY_START: &str = "RW";

/// Suffix of a signature file, after the image's whole name.
pub(crate) const SIGNATURE_SUFFIX: &str = ".minisig";

/// Biggest signature file read: minisign's largest signature takes 11 KB, its longest trusted comment 8 KB.
pub const SIGNATURE_SIZE_MAX_BYTES: u64 = 32 * 1024;

/// A public key that firmware releases may be signed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseKey {
    /// What `pw` calls the key, e.g. `2027`.
    pub name: Cow<'static, str>,
    /// The key as the second line of minisign's `.pub` file, base64: an Ed25519 key, which starts with `RW`.
    pub public_key: Cow<'static, str>,
}

impl ReleaseKey {
    /// An entry of [RELEASE_KEYS].
    pub const fn new(name: &'static str, public_key: &'static str) -> Self {
        ReleaseKey {
            name: Cow::Borrowed(name),
            public_key: Cow::Borrowed(public_key),
        }
    }

    /// The key to check signatures with.
    ///
    /// # Errors
    ///
    /// [SignatureError::KeyKind] for another kind of key than Ed25519, [SignatureError::Key] for no key at all.
    fn ed25519(&self) -> Result<PublicKey, SignatureError> {
        let public =
            PublicKey::from_base64(&self.public_key).map_err(|source| SignatureError::Key {
                key: self.name.clone().into_owned(),
                source,
            })?;
        if !self.public_key.starts_with(ED25519_KEY_START) {
            return Err(SignatureError::KeyKind {
                key: self.name.clone().into_owned(),
            });
        }
        Ok(public)
    }
}

/// Why a downloaded firmware is not trusted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignatureError {
    /// The build accepts no key at all.
    #[error(
        "this build has no release key, so it cannot check signatures and writes no downloaded firmware; a firmware ELF given as a file still works"
    )]
    NoKeys,
    /// The release has no signature file for its image.
    #[error("the release has no signature (`{name}`)")]
    Unsigned { name: String },
    /// An accepted key of this build is not a minisign public key.
    #[error("the release key `{key}` of this build is not a minisign public key")]
    Key {
        key: String,
        #[source]
        source: minisign_verify::Error,
    },
    /// An accepted key of this build is of another kind than Ed25519.
    #[error(
        "the release key `{key}` of this build is not an Ed25519 key, the only kind pw accepts (`minisign -G -E` makes one)"
    )]
    KeyKind { key: String },
    /// The signature file is not in the minisign format.
    #[error("the signature file is not a minisign signature")]
    Format {
        #[source]
        source: minisign_verify::Error,
    },
    /// The signature is of a kind no release has: SLH-DSA, minisign 2's default, or the old format without prehashing.
    #[error("the signature is not a prehashed Ed25519 one, the only kind pw accepts")]
    SignatureKind {
        #[source]
        source: minisign_verify::Error,
    },
    /// None of the accepted keys made the signature.
    #[error("signed with a key this build does not accept")]
    UnknownKey,
    /// The signature names an accepted key, but does not match the image or its own trusted comment.
    #[error("the signature does not match the image")]
    Mismatch {
        #[source]
        source: minisign_verify::Error,
    },
    /// A valid signature, of something else than the firmware asked for.
    #[error("the signature is for `{signed}`, not for `{expected}`")]
    OtherFirmware { signed: String, expected: String },
}

/// What a signature says about the image `elf_name` of `variant` and `version`, minisign's trusted comment: one line,
/// compared whole.
pub fn statement(elf_name: &str, variant: FirmwareVariant, version: &semver::Version) -> String {
    format!(
        "portwright firmware file={elf_name} variant={variant} version={version} board={BOARD} revision={REVISION}"
    )
}

/// Checks that one of `keys` signed `image` as the firmware `expected` ([statement]), and gives that key.
/// `signature` is the text of the signature file.
///
/// # Errors
///
/// [SignatureError] in every other case.
pub fn verify<'k>(
    keys: &'k [ReleaseKey],
    image: &[u8],
    signature: &str,
    expected: &str,
) -> Result<&'k ReleaseKey, SignatureError> {
    if keys.is_empty() {
        return Err(SignatureError::NoKeys);
    }
    let signature =
        Signature::decode(signature).map_err(|source| SignatureError::Format { source })?;
    for key in keys {
        match key.ed25519()?.verify(image, &signature, false) {
            Ok(()) => {}
            // another key's signature, maybe of the next one in the list
            Err(minisign_verify::Error::UnexpectedKeyId) => continue,
            // every accepted key is Ed25519, so no other one can check this signature
            Err(source @ minisign_verify::Error::UnexpectedAlgorithm) => {
                return Err(SignatureError::SignatureKind { source });
            }
            Err(source) => return Err(SignatureError::Mismatch { source }),
        }
        // read only now: the trusted comment is signed too, and was checked with the image
        let signed = signature.trusted_comment();
        if signed != expected {
            return Err(SignatureError::OtherFirmware {
                signed: signed.to_owned(),
                expected: expected.to_owned(),
            });
        }
        return Ok(key);
    }
    Err(SignatureError::UnknownKey)
}

#[cfg(test)]
mod tests {
    use super::*;
    use minisign::{KeyAlgorithm, KeyPair};

    /// A key pair made for one test run only, and its public half as an accepted key.
    fn test_key(name: &str) -> (KeyPair, ReleaseKey) {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
        let key = ReleaseKey {
            name: name.to_owned().into(),
            public_key: pair.pk.to_base64().into(),
        };
        (pair, key)
    }

    fn sign(pair: &KeyPair, image: &[u8], statement: &str) -> String {
        minisign::sign(Some(&pair.pk), &pair.sk, image, Some(statement), None)
            .unwrap()
            .into_string()
    }

    fn of(version: &str) -> String {
        statement(
            &format!("portwright-fw-standard-{version}.elf"),
            FirmwareVariant::Standard,
            &version.parse().unwrap(),
        )
    }

    #[test]
    fn the_statement_names_file_variant_version_board_and_revision() {
        assert_eq!(
            of("0.25.0"),
            "portwright firmware file=portwright-fw-standard-0.25.0.elf variant=standard version=0.25.0 board=b153 revision=B"
        );
    }

    #[test]
    fn release_keys_of_this_build_parse_and_have_names_of_their_own() {
        for (i, key) in RELEASE_KEYS.iter().enumerate() {
            key.ed25519().unwrap();
            assert!(!key.name.is_empty());
            assert!(RELEASE_KEYS[..i].iter().all(|k| k.name != key.name));
        }
    }

    #[test]
    fn the_key_in_use_and_the_next_one_are_accepted() {
        let (current, current_key) = test_key("test-current");
        let (next, next_key) = test_key("test-next");
        let keys = [current_key, next_key];
        for (pair, name) in [(&current, "test-current"), (&next, "test-next")] {
            let signature = sign(pair, b"image", &of("0.25.0"));
            let key = verify(&keys, b"image", &signature, &of("0.25.0")).unwrap();
            assert_eq!(key.name, name);
        }
    }

    #[test]
    fn without_keys_nothing_is_accepted() {
        let (pair, _) = test_key("test");
        let signature = sign(&pair, b"image", &of("0.25.0"));
        let e = verify(&[], b"image", &signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::NoKeys), "{e}");
    }

    #[test]
    fn a_key_that_is_not_accepted_is_refused() {
        let (_, accepted) = test_key("test");
        let (other, _) = test_key("other");
        let signature = sign(&other, b"image", &of("0.25.0"));
        let e = verify(&[accepted], b"image", &signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::UnknownKey), "{e}");
    }

    /// Key and signature of minisign 2's default kind: refused by name, whichever of the two it is.
    #[test]
    fn only_ed25519_is_accepted() {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
        let other = ReleaseKey {
            name: "slh-dsa".into(),
            public_key: pair.pk.to_base64().into(),
        };
        let signature = sign(&pair, b"image", &of("0.25.0"));
        let e = verify(&[other], b"image", &signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::KeyKind { .. }), "{e}");
        assert!(e.to_string().contains("not an Ed25519 key"), "{e}");
        let (_, accepted) = test_key("test");
        let e = verify(&[accepted], b"image", &signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::SignatureKind { .. }), "{e}");
    }

    /// `minisign -S -l`: the key is the accepted one, so the text must not call it unknown. The vector is the one of
    /// `minisign-verify`'s own tests.
    #[test]
    fn a_signature_without_prehashing_is_refused_for_its_kind() {
        let key = ReleaseKey::new(
            "legacy",
            "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3",
        );
        let signature = "untrusted comment: signature from minisign secret key\n\
            RWQf6LRCGA9i59SLOFxz6NxvASXDJeRtuZykwQepbDEGt87ig1BNpWaVWuNrm73YiIiJbq71Wi+dP9eKL8OC351vwIasSSbXxwA=\n\
            trusted comment: timestamp:1555779966\tfile:test\n\
            QtKMXWyYcwdpZAlPF7tE2ENJkRd1ujvKjlj1m9RtHTBnZPa5WKU5uWRs5GoP5M/VqE81QFuMKI5k/SfNQUaOAA==";
        let (_, first) = test_key("first");
        let e = verify(&[first, key], b"test", signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::SignatureKind { .. }), "{e}");
    }

    #[test]
    fn a_signature_of_another_image_is_refused() {
        let (pair, key) = test_key("test");
        let signature = sign(&pair, b"image", &of("0.25.0"));
        let e = verify(&[key], b"another image", &signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::Mismatch { .. }), "{e}");
    }

    /// An old signed image under the name of a new release: the image and its signature match, the version does not.
    #[test]
    fn an_old_image_renamed_to_a_new_version_is_refused() {
        let (pair, key) = test_key("test");
        let signature = sign(&pair, b"old image", &of("0.24.0"));
        let e = verify(&[key], b"old image", &signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::OtherFirmware { .. }), "{e}");
        assert!(e.to_string().contains("version=0.24.0"), "{e}");
    }

    /// The lab image with its genuine signature is not the standard one, whatever name its file has.
    #[test]
    fn an_image_signed_as_the_other_variant_is_refused() {
        let (pair, key) = test_key("test");
        let lab = of("0.25.0").replace("variant=standard", "variant=lab");
        let signature = sign(&pair, b"lab image", &lab);
        let e = verify(&[key], b"lab image", &signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::OtherFirmware { .. }), "{e}");
        assert!(e.to_string().contains("variant=lab"), "{e}");
    }

    #[test]
    fn a_changed_statement_is_refused() {
        let (pair, key) = test_key("test");
        let signature =
            sign(&pair, b"old image", &of("0.24.0")).replace("version=0.24.0", "version=0.25.0");
        let expected = of("0.24.0").replace("version=0.24.0", "version=0.25.0");
        let e = verify(&[key], b"old image", &signature, &expected).unwrap_err();
        assert!(matches!(e, SignatureError::Mismatch { .. }), "{e}");
    }

    #[test]
    fn firmware_for_another_revision_is_refused() {
        let (pair, key) = test_key("test");
        let signature = sign(
            &pair,
            b"image",
            &of("0.25.0").replace("revision=B", "revision=C"),
        );
        let e = verify(&[key], b"image", &signature, &of("0.25.0")).unwrap_err();
        assert!(matches!(e, SignatureError::OtherFirmware { .. }), "{e}");
    }

    #[test]
    fn a_file_that_is_no_signature_is_refused() {
        let (_, key) = test_key("test");
        for text in ["", "<html>Not Found</html>", "a\nb\nc\nd\n"] {
            let e = verify(std::slice::from_ref(&key), b"image", text, &of("0.25.0")).unwrap_err();
            assert!(matches!(e, SignatureError::Format { .. }), "{text:?}: {e}");
        }
    }
}
