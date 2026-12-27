//! The list of the places that are accepted, `panics.toml`, and what an image has against it.
//!
//! An entry names a function, a kind and how many places of that kind are written in the function, so it stays right
//! when code moves. A group accepts all places of a crate, of a kind, or both, also those to come.

use std::collections::BTreeMap;
use std::fmt;

use crate::elf::Frame;
use crate::places::{Key, Kind, Places, Position, crate_of};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a list of places")]
    Toml(#[from] toml::de::Error),
    #[error("`{0}` is not `<function> <kind>` or `<function> <kind> <count>`")]
    Entry(String),
    #[error("`{0}` is in the list twice")]
    Twice(Key),
    #[error("a group needs a `crate`, a `kind`, or both")]
    EmptyGroup,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    group: Vec<Group>,
    #[serde(default)]
    accept: Vec<Accept>,
}

/// Places that one reason covers, whatever their number.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    #[serde(rename = "crate")]
    of_crate: Option<String>,
    kind: Option<Kind>,
    reason: String,
}

impl Group {
    fn covers(&self, key: &Key) -> bool {
        self.kind.is_none_or(|kind| kind == key.kind)
            && self
                .of_crate
                .as_deref()
                .is_none_or(|name| name == crate_of(&key.function))
    }
}

impl fmt::Display for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the group")?;
        if let Some(name) = &self.of_crate {
            write!(f, " of the crate {name}")?;
        }
        if let Some(kind) = self.kind {
            write!(f, " of the kind {kind}")?;
        }
        Ok(())
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Accept {
    reason: String,
    places: Vec<String>,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.function, self.kind)
    }
}

/// An entry as it stands in the list.
fn entry(key: &Key, count: usize) -> String {
    match count {
        1 => key.to_string(),
        _ => format!("{key} {count}"),
    }
}

fn parse_entry(text: &str) -> Option<(Key, usize)> {
    let (rest, last) = text.rsplit_once(' ')?;
    let (function, kind, count) = match last.parse() {
        Ok(count) => {
            let (function, kind) = rest.rsplit_once(' ')?;
            (function, kind, count)
        }
        Err(_) => (rest, last, 1),
    };
    let key = Key {
        function: function.to_owned(),
        kind: Kind::parse(kind)?,
    };
    (count > 0).then_some((key, count))
}

#[derive(Debug, Default)]
pub struct List {
    groups: Vec<Group>,
    accepted: BTreeMap<Key, usize>,
    /// Entries and groups without a reason.
    pub without_reason: Vec<String>,
}

/// A function with more places of a kind than the list has.
#[derive(Debug, PartialEq, Eq)]
pub struct New<'a> {
    pub key: &'a Key,
    pub listed: usize,
    /// All its places of that kind: which of them is the new one, a count can't say.
    pub places: &'a BTreeMap<Position, Vec<Frame>>,
}

/// What differs between an image and the list.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Difference<'a> {
    pub new: Vec<New<'a>>,
    /// Entries with more places than there are, with the number there is.
    pub stale: Vec<(&'a Key, usize, usize)>,
    pub stale_groups: Vec<&'a Group>,
}

impl List {
    pub fn parse(text: &str) -> Result<Self, Error> {
        let file: File = toml::from_str(text)?;
        let mut list = List::default();
        for group in file.group {
            if group.of_crate.is_none() && group.kind.is_none() {
                return Err(Error::EmptyGroup);
            }
            if group.reason.trim().is_empty() {
                list.without_reason.push(group.to_string());
            }
            list.groups.push(group);
        }
        for accept in file.accept {
            for text in accept.places {
                let (key, count) = parse_entry(&text).ok_or(Error::Entry(text))?;
                if accept.reason.trim().is_empty() {
                    list.without_reason.push(key.to_string());
                }
                if list.accepted.contains_key(&key) {
                    return Err(Error::Twice(key));
                }
                list.accepted.insert(key, count);
            }
        }
        Ok(list)
    }

    /// Holds `found` to the list. A place that a group covers needs no entry; one it has counts all the same.
    pub fn compare<'a>(&'a self, found: &'a Places) -> Difference<'a> {
        let mut difference = Difference::default();
        for (key, places) in &found.0 {
            let listed = self.accepted.get(key).copied().unwrap_or_default();
            if places.len() > listed && !self.groups.iter().any(|g| g.covers(key)) {
                difference.new.push(New {
                    key,
                    listed,
                    places,
                });
            }
        }
        for (key, &listed) in &self.accepted {
            let there = found.0.get(key).map_or(0, BTreeMap::len);
            if there < listed {
                difference.stale.push((key, listed, there));
            }
        }
        difference.stale_groups = self
            .groups
            .iter()
            .filter(|g| !found.0.keys().any(|key| g.covers(key)))
            .collect();
        difference
    }
}

/// `text`, a list, with the numbers of `difference`: stale entries lowered or taken out, new places of a listed
/// function added to its entry, and functions that are not listed at the end, for a reason to be filled in.
pub fn updated(text: &str, difference: &Difference<'_>) -> String {
    let mut counts: BTreeMap<&Key, usize> = BTreeMap::new();
    counts.extend(difference.stale.iter().map(|&(key, _, there)| (key, there)));
    counts.extend(difference.new.iter().map(|new| (new.key, new.places.len())));
    let mut out = String::new();
    for line in text.lines() {
        let listed = line
            .trim()
            .strip_prefix('"')
            .and_then(|l| l.trim_end_matches(',').strip_suffix('"'))
            .and_then(parse_entry);
        match listed.and_then(|(key, _)| Some((*counts.get(&key)?, key))) {
            Some((0, _)) => {}
            Some((count, key)) => out += &format!("    \"{}\",\n", entry(&key, count)),
            None => out += &format!("{line}\n"),
        }
    }
    let unlisted: Vec<_> = difference.new.iter().filter(|n| n.listed == 0).collect();
    if !unlisted.is_empty() {
        out += "\n[[accept]]\nreason = \"\"\nplaces = [\n";
        for new in unlisted {
            out += &format!("    \"{}\",\n", entry(new.key, new.places.len()));
        }
        out += "]\n";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"
[[group]]
kind = "resumed"
reason = "the executor drops a finished task"

[[group]]
crate = "smoltcp"
reason = "a library of others"

[[accept]]
reason = "`check_ops` limits both"
places = [
    "app::i2c::transfer bounds 2",
    "<app::Ring as app::Queue>::pop bounds",
]
"#;

    fn found(places: &[(&str, Kind, &[u32])]) -> Places {
        let one = |&(function, kind, lines): &(&str, Kind, &[u32])| {
            let key = Key {
                function: function.to_owned(),
                kind,
            };
            let at = |&line| (("./src/i2c.rs".to_owned(), line, 9), Vec::new());
            (key, lines.iter().map(at).collect())
        };
        Places(places.iter().map(one).collect())
    }

    const AS_LISTED: [(&str, Kind, &[u32]); 4] = [
        ("app::i2c::transfer", Kind::Bounds, &[10, 20]),
        ("<app::Ring as app::Queue>::pop", Kind::Bounds, &[5]),
        ("app::led::run", Kind::Resumed, &[1]),
        ("<smoltcp::Socket>::poll", Kind::Unwrap, &[1, 2, 3]),
    ];

    #[test]
    fn code_that_moves_changes_nothing() {
        let list = List::parse(LIST).unwrap();
        assert!(list.without_reason.is_empty());
        let mut places = AS_LISTED;
        assert_eq!(list.compare(&found(&places)), Difference::default());
        places[0].2 = &[110, 95];
        assert_eq!(list.compare(&found(&places)), Difference::default());
    }

    #[test]
    fn a_new_place_is_told() {
        let list = List::parse(LIST).unwrap();
        let mut places = AS_LISTED.to_vec();
        places[0].2 = &[10, 15, 20];
        places.push(("app::i2c::transfer", Kind::Slice, &[30]));
        let found = found(&places);
        let difference = list.compare(&found);
        let new: Vec<_> = difference
            .new
            .iter()
            .map(|n| (n.key.to_string(), n.listed, n.places.len()))
            .collect();
        assert_eq!(
            new,
            [
                ("app::i2c::transfer bounds".to_owned(), 2, 3),
                ("app::i2c::transfer slice".to_owned(), 0, 1),
            ],
            "one more in a listed function, and another kind there"
        );
        assert!(difference.stale.is_empty());
    }

    #[test]
    fn a_place_that_is_gone_is_stale() {
        let list = List::parse(LIST).unwrap();
        let found = found(&[("app::i2c::transfer", Kind::Bounds, &[10])]);
        let difference = list.compare(&found);
        assert!(difference.new.is_empty());
        let stale: Vec<_> = difference
            .stale
            .iter()
            .map(|(key, listed, there)| (key.to_string(), *listed, *there))
            .collect();
        assert_eq!(
            stale,
            [
                ("<app::Ring as app::Queue>::pop bounds".to_owned(), 1, 0),
                ("app::i2c::transfer bounds".to_owned(), 2, 1),
            ]
        );
        assert_eq!(difference.stale_groups.len(), 2);
    }

    #[test]
    fn an_update_leaves_only_the_reasons_to_write() {
        let list = List::parse(LIST).unwrap();
        let found = found(&[
            ("app::i2c::transfer", Kind::Bounds, &[10, 15, 20]),
            ("app::i2c::transfer", Kind::Slice, &[30, 31]),
            ("app::led::run", Kind::Resumed, &[1]),
            ("smoltcp::poll", Kind::Unwrap, &[1]),
        ]);
        let text = updated(LIST, &list.compare(&found));
        let list = List::parse(&text).unwrap();
        assert_eq!(list.compare(&found), Difference::default(), "{text}");
        assert_eq!(list.without_reason, ["app::i2c::transfer slice"]);
        assert!(text.contains("`check_ops` limits both"), "{text}");
    }

    #[test]
    fn a_list_with_a_mistake_is_refused() {
        for text in [
            "[[group]]\nreason = \"all\"",
            "[[accept]]\nreason = \"\"\nplaces = [\"app::run\"]",
            "[[accept]]\nreason = \"\"\nplaces = [\"app::run bounds 0\"]",
            "[[accept]]\nreason = \"\"\nplaces = [\"app::run bounds\", \"app::run bounds 2\"]",
            "[[accept]]\nplaces = []",
        ] {
            assert!(List::parse(text).is_err(), "{text}");
        }
    }
}
