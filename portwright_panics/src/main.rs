//! `just fw-panics` runs it on the two released firmwares.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{fs, iter};

use clap::Parser;
use jiff::civil::Date;
use jiff::{Timestamp, tz::TimeZone};
use portwright_panics::elf::{Frame, Image};
use portwright_panics::list::{Difference, Lapsed, List, Locked, updated};
use portwright_panics::places::{Places, Position};

/// Holds every place that can panic in release images of the firmware to a list with a reason for each
///
/// Exit codes: 0 every place is in the list, also when the list has some that are gone; 1 places or reasons are
/// missing in it, or an entry has lapsed; 2 an image or the list can't be read.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// The list, beside the firmware's Cargo.toml and Cargo.lock
    #[arg(long, value_name = "TOML")]
    list: PathBuf,
    /// Write the numbers of the images into the list; new functions go to its end, without a reason
    #[arg(long, conflicts_with = "all")]
    write: bool,
    /// Print every place, in the list or not
    #[arg(long)]
    all: bool,
    /// Hold `expires` of the list to this day instead of today (UTC), such as 2027-03-31
    #[arg(long, value_name = "DAY")]
    today: Option<Date>,
    /// The images, linked with `debug = 2`: a place that several have is one
    #[arg(required = true, value_name = "ELF")]
    images: Vec<PathBuf>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(why) => {
            let causes = iter::successors(why.source(), |&e| e.source());
            let causes: String = causes.map(|e| format!(": {e}")).collect();
            eprintln!("portwright_panics: {why}{causes}");
            ExitCode::from(2)
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{}", .path.display())]
struct At<E: Error + 'static> {
    path: PathBuf,
    source: E,
}

fn at<E: Error + 'static>(path: &Path) -> impl FnOnce(E) -> At<E> {
    let path = path.to_owned();
    move |source| At { path, source }
}

fn run(args: &Args) -> Result<bool, Box<dyn Error>> {
    let mut places = Places::default();
    for path in &args.images {
        let data = fs::read(path).map_err(at(path))?;
        let image = Image::parse(&data).map_err(at(path))?;
        places.add(&image).map_err(at(path))?;
    }
    let source = Source {
        firmware: args.list.parent().unwrap_or(Path::new("")),
    };
    if args.all {
        for (key, positions) in &places.0 {
            println!("{key}");
            source.print(positions);
        }
        return Ok(true);
    }
    let text = fs::read_to_string(&args.list).map_err(at(&args.list))?;
    let list = List::parse(&text).map_err(at(&args.list))?;
    let lock = args.list.with_file_name("Cargo.lock");
    let locked = fs::read_to_string(&lock).map_err(at(&lock))?;
    let locked = Locked::parse(&locked).map_err(at(&lock))?;
    let today = args
        .today
        .unwrap_or_else(|| Timestamp::now().to_zoned(TimeZone::UTC).date());
    let lapsed = list.lapsed(today, &locked);
    let difference = list.compare(&places);
    // first, as an update of a library can bring many places after it
    report_lapsed(&lapsed, &args.list);
    if args.write {
        fs::write(&args.list, updated(&text, &difference)).map_err(at(&args.list))?;
    }
    let is_complete = report(args, &list, &difference, &places, &source);
    Ok(is_complete && lapsed.is_empty())
}

fn report_lapsed(lapsed: &[Lapsed<'_>], list: &Path) {
    for entry in lapsed {
        println!("{entry}");
    }
    if !lapsed.is_empty() {
        println!(
            "Look at each again as its reason says, then set a new `expires` or `version` in {}; `--write` does not",
            list.display()
        );
    }
}

fn report(
    args: &Args,
    list: &List,
    difference: &Difference<'_>,
    places: &Places,
    source: &Source<'_>,
) -> bool {
    for new in &difference.new {
        println!(
            "new: {} in {}: {} in the images, {} in the list",
            new.key.kind,
            new.key.function,
            new.places.len(),
            new.listed
        );
        source.print(new.places);
    }
    for (key, listed, there) in &difference.stale {
        println!("stale: {key}: {there} in the images, {listed} in the list");
    }
    for group in &difference.groups {
        println!("{group}");
    }
    let grown = difference.groups.iter().filter(|g| g.is_refused()).count();
    for entry in &list.without_reason {
        println!("no reason: {entry}");
    }
    let all: usize = places.0.values().map(|positions| positions.len()).sum();
    println!(
        "{all} places can panic: {} functions with new ones, {grown} groups grown, {} stale entries",
        difference.new.len(),
        difference.stale.len(),
    );
    if args.write {
        println!("written: {}", args.list.display());
        return true;
    }
    let is_complete = difference.new.is_empty() && grown == 0 && list.without_reason.is_empty();
    if grown > 0 {
        println!(
            "Compare `just fw-panics --all` before and after to see the new places of a group. If its reason holds for them \
             too, `just fw-panics --write` sets its number"
        );
    }
    if !difference.new.is_empty() || !list.without_reason.is_empty() {
        println!(
            "Rewrite a new place so that it can't panic, or take it in: `just fw-panics --write`, then its reason in {}",
            args.list.display()
        );
    }
    is_complete
}

/// Prints places with paths from the root of the repository.
struct Source<'a> {
    /// The directory of the firmware's Cargo.toml, where its own files are named from.
    firmware: &'a Path,
}

impl Source<'_> {
    fn print(&self, positions: &std::collections::BTreeMap<Position, Vec<Frame>>) {
        for ((file, line, column), chain) in positions {
            match (file.as_str(), line) {
                ("", _) => println!("  somewhere in it: the compiler kept no line"),
                (_, 0) => println!("  {}: the compiler merged its lines", self.path(file)),
                _ => println!("  {}:{line}:{column}", self.path(file)),
            }
            for outer in chain.iter().skip(1) {
                let file = self.path(&outer.file);
                println!("    in {}, {file}:{}", outer.function, outer.line);
            }
        }
    }

    /// `trim-paths` names a file of the firmware from its own directory, one of a crate beside it by the crate's version.
    fn path(&self, file: &str) -> String {
        if let Some(own) = file.strip_prefix("./") {
            return self.firmware.join(own).display().to_string();
        }
        let beside = file
            .strip_prefix("/cargo/deps/")
            .and_then(|f| f.split_once('/'))
            .and_then(|(krate, rest)| Some((krate.rsplit_once('-')?.0, rest)));
        match beside {
            Some((krate, rest)) => format!("{krate}/{rest}"),
            None => file.to_owned(),
        }
    }
}
