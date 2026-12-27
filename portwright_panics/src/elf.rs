//! A linked image of the firmware: its instructions, its functions, and the source of each address.

use std::collections::{BTreeMap, HashMap};

use addr2line::gimli;
use object::elf::{SHF_EXECINSTR, STT_FUNC};
use object::read::elf::{ElfFile32, FileHeader, SectionHeader, Sym};
use object::{LittleEndian, Object, ObjectSection};

use crate::thumb::Code;

type Reader<'a> = gimli::EndianSlice<'a, gimli::LittleEndian>;

/// Why an image can't be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a 32 bit Arm image")]
    Elf(#[from] object::Error),
    #[error("not an image for Arm")]
    Machine,
    #[error("its debug information can't be read")]
    Dwarf(#[from] gimli::Error),
    #[error("no debug information: its profile needs `debug = 2`")]
    NoDwarf,
    #[error(
        "no function of `core::panicking`: a build with `panic = \"immediate-abort\"` can't be checked"
    )]
    NoPanics,
}

/// A function in the source that an address belongs to, and the line in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Its path without generic arguments and closures: `app::i2c::transfer`.
    pub function: String,
    /// The file as the debug information has it.
    pub file: String,
    /// 0 where the compiler merged several lines into one instruction.
    pub line: u32,
    pub column: u32,
}

pub struct Image<'d> {
    pub code: Code,
    /// The path of each function, by its address.
    pub functions: BTreeMap<u32, String>,
    /// Where the linker's helpers for a long way go, by the address of the helper.
    pub thunks: HashMap<u32, u32>,
    dwarf: addr2line::Context<Reader<'d>>,
}

impl<'d> Image<'d> {
    pub fn parse(data: &'d [u8]) -> Result<Self, Error> {
        let elf = ElfFile32::<LittleEndian>::parse(data)?;
        let endian = LittleEndian;
        if elf.elf_header().e_machine(endian) != object::elf::EM_ARM {
            return Err(Error::Machine);
        }
        let symbols = elf.elf_symbol_table();
        let mut raw = BTreeMap::new();
        // `$t` starts instructions, `$d` data, up to the next of them
        let mut marks: Vec<(usize, u32, bool)> = Vec::new();
        for symbol in symbols.iter() {
            let name = String::from_utf8_lossy(symbols.symbol_name(endian, symbol)?);
            let at = symbol.st_value(endian);
            if symbol.st_type() == STT_FUNC {
                raw.insert(at & !1, name.into_owned());
            } else if name.starts_with("$t") || name.starts_with("$d") {
                let section = usize::from(symbol.st_shndx(endian));
                marks.push((section, at, name.starts_with("$t")));
            }
        }
        marks.sort_unstable();
        let mut code = Code::default();
        for section in elf.sections() {
            let header = section.elf_section_header();
            if header.sh_flags(endian) & SHF_EXECINSTR == 0 {
                continue;
            }
            let bytes = section.data()?;
            let start = header.sh_addr(endian);
            let of_section: Vec<_> = marks
                .iter()
                .filter(|(index, ..)| *index == section.index().0)
                .collect();
            for (i, &&(_, at, is_code)) in of_section.iter().enumerate() {
                let end = of_section.get(i + 1).map_or(bytes.len(), |(_, next, _)| {
                    next.saturating_sub(start) as usize
                });
                let from = at.saturating_sub(start) as usize;
                if is_code && let Some(part) = bytes.get(from..end) {
                    code.add(part, at, |to| raw.contains_key(&to));
                }
            }
        }

        let mut has_lines = false;
        let dwarf = gimli::Dwarf::load(|id| -> Result<Reader<'d>, gimli::Error> {
            let section = elf.section_by_name(id.name());
            let bytes = section.and_then(|s| s.data().ok()).unwrap_or_default();
            has_lines |= id == gimli::SectionId::DebugLine && !bytes.is_empty();
            Ok(gimli::EndianSlice::new(bytes, gimli::LittleEndian))
        })?;
        if !has_lines {
            return Err(Error::NoDwarf);
        }

        let by_name: HashMap<&str, u32> = raw.iter().map(|(at, name)| (&**name, *at)).collect();
        let thunks = raw
            .iter()
            .filter_map(|(at, name)| {
                let (_, target) = name.split_once("Thunk_")?;
                Some((*at, *by_name.get(target)?))
            })
            .collect();
        Ok(Image {
            code,
            thunks,
            functions: raw.iter().map(|(at, name)| (*at, path(name))).collect(),
            dwarf: addr2line::Context::from_dwarf(dwarf)?,
        })
    }

    /// The function whose instructions `at` is among.
    pub fn function_at(&self, at: u32) -> Option<(u32, &str)> {
        let (start, name) = self.functions.range(..=at).next_back()?;
        Some((*start, name))
    }

    /// The functions `at` was inlined through, the innermost first, the one that has a symbol last.
    pub fn frames(&self, at: u32) -> Result<Vec<Frame>, Error> {
        let mut frames = self.dwarf.find_frames(u64::from(at)).skip_all_loads()?;
        let mut found = Vec::new();
        while let Some(frame) = frames.next()? {
            let name = frame.function.as_ref().and_then(|f| f.raw_name().ok());
            let place = frame.location.as_ref();
            found.push(Frame {
                function: name.map(|n| path(&n)).unwrap_or_default(),
                file: place.and_then(|l| l.file).unwrap_or_default().to_owned(),
                line: place.and_then(|l| l.line).unwrap_or_default(),
                column: place.and_then(|l| l.column).unwrap_or_default(),
            });
        }
        Ok(found)
    }
}

/// The path of the function with the symbol `raw`, without what an edit elsewhere in it changes: its generic
/// arguments and the numbers of its closures. An `async fn` is a closure of its own function, so that goes too.
fn path(raw: &str) -> String {
    let name = format!("{:#}", rustc_demangle::demangle(raw));
    let mut out = String::with_capacity(name.len());
    let mut rest = name.as_str();
    while let Some(c) = rest.chars().next() {
        let after_name = out.ends_with(|p: char| p.is_alphanumeric() || p == '_' || p == ':');
        let skipped = match c {
            '<' if after_name => brackets(rest, '<', '>'),
            '{' => brackets(rest, '{', '}'),
            _ => None,
        };
        if let Some(n) = skipped {
            out.truncate(out.trim_end_matches(':').len());
            rest = &rest[n..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// The length of what stands in brackets at the start of `text`, with them. The `>` of a `->` closes nothing.
fn brackets(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0u32;
    let mut last = ' ';
    for (i, c) in text.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close && last != '-' {
            depth -= 1;
            if depth == 0 {
                return Some(i + c.len_utf8());
            }
        }
        last = c;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_without_what_an_edit_beside_it_changes() {
        for (name, short) in [
            ("app::i2c::transfer::{closure#0}", "app::i2c::transfer"),
            (
                "app::run::<fn() -> u8>::{closure#1}::{closure#0}",
                "app::run",
            ),
            ("<app::Ring<u8, 3>>::pop", "<app::Ring>::pop"),
            (
                "<app::Ring<u8> as core::fmt::Debug>::fmt",
                "<app::Ring as core::fmt::Debug>::fmt",
            ),
            ("app::{closure#0}::inner", "app::inner"),
            ("main", "main"),
        ] {
            assert_eq!(path(name), short);
        }
    }
}
