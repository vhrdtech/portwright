//! The places in the source that can panic, from the calls an image makes.
//!
//! In a `release` image a check that fails calls a function of `core::panicking` or one like it. The compiler puts equal
//! calls of a function together, so one call stands for many checks and has no line of its own. Each such call is
//! followed back to the branches that lead to it: these are the checks, and they have their lines.

use std::collections::{BTreeMap, HashMap};

use crate::elf::{Error, Frame, Image};

/// What fails in a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// An index past the end.
    Bounds,
    /// A range that does not fit, or two lengths that differ.
    Slice,
    /// A division by zero, or one that overflows.
    Division,
    /// `unwrap` or `expect` of the standard library.
    Unwrap,
    /// A `RefCell` in use.
    Refcell,
    /// `panic!`, `assert!`, `unreachable!` of the standard library, and checks in it with a text of their own.
    Panic,
    /// `unwrap!`, `assert!`, `panic!` and the like of `defmt`.
    Defmt,
    /// An `async` function polled after its end.
    Resumed,
}

impl Kind {
    pub const fn name(self) -> &'static str {
        match self {
            Kind::Bounds => "bounds",
            Kind::Slice => "slice",
            Kind::Division => "division",
            Kind::Unwrap => "unwrap",
            Kind::Refcell => "refcell",
            Kind::Panic => "panic",
            Kind::Defmt => "defmt",
            Kind::Resumed => "resumed",
        }
    }

    pub fn parse(name: &str) -> Option<Kind> {
        [
            Kind::Bounds,
            Kind::Slice,
            Kind::Division,
            Kind::Unwrap,
            Kind::Refcell,
            Kind::Panic,
            Kind::Defmt,
            Kind::Resumed,
        ]
        .into_iter()
        .find(|kind| kind.name() == name)
    }

    /// The kind that the path of a function which panics, or of one that is inlined around the call, stands for.
    fn of(path: &str) -> Option<Kind> {
        if path == "_defmt_panic" || path == "__defmt_default_panic" {
            return Some(Kind::Defmt);
        }
        if !is_std(path) {
            return None;
        }
        // in this order: `core::cell::panic_already_borrowed` is no plain panic
        const PARTS: [(&str, Kind); 12] = [
            ("_resumed", Kind::Resumed),
            ("RefCell", Kind::Refcell),
            ("already_borrowed", Kind::Refcell),
            ("already_mutably_borrowed", Kind::Refcell),
            ("panic_bounds_check", Kind::Bounds),
            ("slice_index_fail", Kind::Slice),
            ("len_mismatch_fail", Kind::Slice),
            ("_by_zero", Kind::Division),
            ("_overflow", Kind::Division),
            ("unwrap_failed", Kind::Unwrap),
            ("expect_failed", Kind::Unwrap),
            ("panic", Kind::Panic),
        ];
        PARTS
            .iter()
            .find(|(part, _)| path.contains(part))
            .map(|(_, kind)| *kind)
    }
}

/// What the list goes by: the function a check is written in, and its kind.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub function: String,
    pub kind: Kind,
}

/// Where in its function: the file, the line and the column.
pub type Position = (String, u32, u32);

/// The places of one or more images, each with the functions it is inlined through in one of them, its own first. A
/// check that several images or several copies of its function have is one place.
#[derive(Debug, Default)]
pub struct Places(pub BTreeMap<Key, BTreeMap<Position, Vec<Frame>>>);

/// The crate a function is written in: that of the trait for a method of a type every program has.
pub fn crate_of(path: &str) -> &str {
    let (own, of_trait) = match path.strip_prefix('<') {
        Some(inner) => match inner.rsplit_once(" as ") {
            Some((own, of_trait)) => (own, Some(of_trait)),
            None => (inner, None),
        },
        None => (path, None),
    };
    let first = |path: &str| path.split_once("::").map(|(first, _)| first.len());
    let own = own.trim_start_matches(['&', '*']);
    match first(own) {
        Some(n) if !own.starts_with(['[', '(']) && !own[..n].ends_with('>') => &own[..n],
        _ => match of_trait {
            Some(of_trait) => &of_trait[..first(of_trait).unwrap_or_default()],
            None if path.starts_with('<') => "core",
            None => path,
        },
    }
}

/// A function of the standard library.
fn is_std(path: &str) -> bool {
    ["core", "alloc", "std", "compiler_builtins"].contains(&crate_of(path))
}

/// Neither a place itself nor in one: the standard library, and the macros of `defmt`.
fn is_below(frame: &Frame) -> bool {
    is_std(&frame.function)
        || frame.file.contains("/library/core/")
        || frame.function.starts_with("defmt::")
}

/// The standard library's own way to a panic: what it calls there is no further place.
fn is_way_out(path: &str) -> bool {
    Kind::of(path).is_some_and(|kind| kind != Kind::Refcell || !path.contains("RefCell"))
        || path.starts_with("core::fmt::")
        || path.contains(" as core::fmt::")
        || path.contains("::panic_info::")
}

impl Places {
    /// Adds the places of `image`.
    pub fn add(&mut self, image: &Image<'_>) -> Result<(), Error> {
        let mut callers: HashMap<u32, Vec<u32>> = HashMap::new();
        for (at, to) in image.code.calls() {
            let to = image.thunks.get(&to).copied().unwrap_or(to);
            callers.entry(to).or_default().push(at);
        }
        let mut entries: BTreeMap<u32, Kind> = image
            .functions
            .iter()
            .filter_map(|(&at, path)| Some((at, Kind::of(path)?)))
            .collect();
        if entries.is_empty() {
            return Err(Error::NoPanics);
        }
        // a shared copy of a function of the standard library panics for its callers: the places are there
        let mut next: Vec<(u32, Kind)> = entries.iter().map(|(&at, &kind)| (at, kind)).collect();
        while let Some((entry, kind)) = next.pop() {
            for &call in callers.get(&entry).into_iter().flatten() {
                if let Some((at, holder)) = image.function_at(call)
                    && is_std(holder)
                    && !is_way_out(holder)
                    && image.frames(call)?.iter().all(is_below)
                    && !entries.contains_key(&at)
                {
                    entries.insert(at, kind);
                    next.push((at, kind));
                }
            }
        }

        let panics = |to: u32| entries.contains_key(image.thunks.get(&to).unwrap_or(&to));
        for (entry, &kind) in &entries {
            for &call in callers.get(entry).into_iter().flatten() {
                let Some((at, holder)) = image.function_at(call) else {
                    continue;
                };
                if is_way_out(holder) {
                    continue;
                }
                for frames in Self::checks(image, call, panics)? {
                    if !(entries.contains_key(&at) && frames.iter().all(is_below)) {
                        self.insert(frames, holder, kind);
                    }
                }
            }
        }
        Ok(())
    }

    /// The source of each check that leads to `call`.
    fn checks(
        image: &Image<'_>,
        call: u32,
        panics: impl Fn(u32) -> bool,
    ) -> Result<Vec<Vec<Frame>>, Error> {
        let has_line = |frames: &[Frame]| {
            let own = frames.iter().find(|f| !is_below(f));
            own.is_some_and(|f| f.line > 0)
        };
        let known = |at| image.frames(at).is_ok_and(|frames| has_line(&frames));
        let deciders = image.code.deciders(call, known, panics);
        let own = image.frames(call)?;
        // the line of a call that several checks share is that of one of them, if it has one
        if deciders.is_empty() || deciders.len() == 1 && has_line(&own) {
            return Ok(vec![own]);
        }
        deciders.into_iter().map(|at| image.frames(at)).collect()
    }

    fn insert(&mut self, frames: Vec<Frame>, holder: &str, kind: Kind) {
        let below = frames.iter().take_while(|f| is_below(f)).count();
        // what the compiler merged says less than the function that is inlined there: `unwrap` in a shared panic
        let kind = frames[..below]
            .iter()
            .rev()
            .find_map(|f| Kind::of(&f.function))
            .unwrap_or(kind);
        let chain = frames.get(below..).unwrap_or_default().to_vec();
        let (function, position) = match chain.first() {
            Some(f) => (f.function.clone(), (f.file.clone(), f.line, f.column)),
            None => (holder.to_owned(), (String::new(), 0, 0)),
        };
        self.0
            .entry(Key { function, kind })
            .or_default()
            .entry(position)
            .or_insert(chain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crate_a_function_is_written_in() {
        for (path, name) in [
            ("app::i2c::transfer", "app"),
            ("<app::Ring>::pop", "app"),
            ("<app::Ring as core::fmt::Debug>::fmt", "app"),
            ("<&app::Ring as core::fmt::Debug>::fmt", "app"),
            ("<[app::Op; 16] as core::ops::index::Index>::index", "core"),
            ("<[u8]>::copy_within", "core"),
            ("<u32 as core::cmp::Ord>::clamp::do_panic::runtime", "core"),
            (
                "<u16 as shrink_wrap::SerializeShrinkWrap>::ser",
                "shrink_wrap",
            ),
            ("_defmt_panic", "_defmt_panic"),
        ] {
            assert_eq!(crate_of(path), name, "{path}");
        }
    }

    #[test]
    fn a_kind_by_the_function_that_panics() {
        for (path, kind) in [
            ("core::panicking::panic_bounds_check", Some(Kind::Bounds)),
            ("core::slice::index::slice_index_fail", Some(Kind::Slice)),
            (
                "core::panicking::panic_const::panic_const_async_fn_resumed",
                Some(Kind::Resumed),
            ),
            (
                "core::panicking::panic_const::panic_const_div_by_zero",
                Some(Kind::Division),
            ),
            ("core::cell::panic_already_borrowed", Some(Kind::Refcell)),
            ("core::option::unwrap_failed", Some(Kind::Unwrap)),
            ("core::panicking::panic_fmt", Some(Kind::Panic)),
            ("_defmt_panic", Some(Kind::Defmt)),
            ("core::fmt::write", None),
            ("app::panic_reset", None),
        ] {
            assert_eq!(Kind::of(path), kind, "{path}");
        }
    }
}
