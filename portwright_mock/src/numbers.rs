//! The number types the firmware reads (CORE-36). Its `ww_numeric` is built with a few number types, this crate's with
//! all of them, so a plain server here would take a float that a dongle refuses.
//!
//! A refused number gets a type number that no version of `ww_numeric` has, in a copy of the request, before the
//! generated server reads it. The server then fails at the same place as the firmware's and writes the error itself:
//! its kind, path and sequence number, and which error comes first in a request with several, are the firmware's.

use std::borrow::Cow;
use std::sync::LazyLock;

use wire_weaver::authorize::{PayloadKind, Place};
use wire_weaver::shrink_wrap::DeserializeShrinkWrapOwned;
use wire_weaver::ww_self::explain::{Explained, Part, PartKind, explain, explain_args};
use wire_weaver::ww_self::{ApiBundleOwned, ApiItemKindOwned, generics};
use ww_client_server::target::{Target, target};

/// The variants of `ww_numeric::NumericValue` the firmware reads and writes: `U8`, which is always there, and those of
/// the `ww_si` features in `fw/portwright/Cargo.toml` and `portwright_board/Cargo.toml`. A value of any other type is
/// refused: `PropertyDesFailed` for a property, `ArgsDesFailed` for an argument.
pub const FIRMWARE_NUMBERS: [&str; 4] = ["U8", "U16", "U32", "I32"];

/// The type that carries its number type on the wire.
const NUMBER: &str = "NumericValue";

/// Bits of [spoil]'s type number, and of the shortest number on the wire: a type nibble and a value nibble.
const SPOILED_BITS: usize = 8;

/// The model of the API, with every type it reaches.
static MODEL: LazyLock<ApiBundleOwned> = LazyLock::new(|| {
    let bytes = &crate::server::api_impl::PORTWRIGHT_API_BUNDLE;
    let mut model = ApiBundleOwned::from_ww_bytes_owned(bytes).expect("written by ww_codegen!");
    generics::prepare(&mut model).expect("a model loaded from source is valid");
    model
});

/// `request` as the firmware reads it: every number of a type it lacks is unreadable.
pub(crate) fn as_firmware_reads(request: &[u8]) -> Cow<'_, [u8]> {
    // what has no target carries no value to a resource
    let Ok(target) = target(request) else {
        return request.into();
    };
    let Some((_, payload)) = target.payload else {
        return request.into();
    };
    let Some(explained) = explained(&target) else {
        return request.into();
    };
    // the payload is borrowed from the request
    let start = payload.as_ptr() as usize - request.as_ptr() as usize;
    let mut request = Cow::Borrowed(request);
    for bit in refused(&explained.parts) {
        spoil(&mut request.to_mut()[start..], bit);
    }
    request
}

/// The payload of `target` by the model; `None` for a path or a kind of request that the item does not have, which
/// the server refuses before it reads the payload.
fn explained(target: &Target<'_>) -> Option<Explained> {
    let model = &*MODEL;
    let (kind, payload) = target.payload?;
    let path = match &target.place {
        Place::Absolute(path) => path.clone(),
        Place::Trait(wanted, from_trait) => {
            let mut path = model.trait_path(|level, model| {
                let id = level.compact_id.map(|id| id.0);
                wanted.matches(level.crate_name(model).ok(), &level.trait_name, id)
            })?;
            path.extend_from_slice(from_trait);
            path
        }
    };
    let chain = model.item_chain(&path)?;
    let (item, _) = chain.last()?;
    match (kind, &item.kind) {
        (
            PayloadKind::Args,
            ApiItemKindOwned::Method { args, .. } | ApiItemKindOwned::StreamFn { args, .. },
        ) => Some(explain_args(payload, args, model)),
        (PayloadKind::Args, _) => None,
        (_, ApiItemKindOwned::Property { ty, .. }) => Some(explain(payload, ty, model)),
        (_, kind) => match kind.as_stream() {
            Some((ty, false, _)) => Some(explain(payload, ty, model)),
            _ => None,
        },
    }
}

/// Where the type of each number outside [FIRMWARE_NUMBERS] starts, in bits of the payload. A number that does not
/// decode has the error in place of the variant: it is refused either way.
fn refused(parts: &[Part]) -> impl Iterator<Item = usize> {
    parts.windows(2).filter_map(|pair| {
        let [number, ty] = pair else { return None };
        let is_number = number.ty == NUMBER && ty.kind == PartKind::Discriminant;
        let variant = number.note.as_deref().unwrap_or_default();
        (is_number && !FIRMWARE_NUMBERS.contains(&variant)).then_some(ty.front.start)
    })
}

/// Overwrites the number type at `bit` with 63 (`UNib32`: nibbles `0xF`, `0x7`). A number is two nibbles or more, so
/// the bytes behind it stay; one cut short is left alone, it fails as it is.
fn spoil(payload: &mut [u8], bit: usize) {
    let nibbles = bit / 4;
    if bit + SPOILED_BITS > payload.len() * 8 {
        return;
    }
    for (nibble, value) in [(nibbles, 0xf), (nibbles + 1, 0x7)] {
        let byte = &mut payload[nibble / 2];
        *byte = if nibble % 2 == 0 {
            (*byte & 0x0f) | (value << 4)
        } else {
            (*byte & 0xf0) | value
        };
    }
}

#[cfg(test)]
mod tests;
