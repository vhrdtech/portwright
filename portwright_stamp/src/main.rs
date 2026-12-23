use std::process::ExitCode;
use std::{env, fs};

use portwright_boot::image::FLASH_START;
use portwright_stamp::{flash, page, stamp};

const USAGE: &str = "usage: portwright_stamp image ELF | page ELF OUT [--check] | flash ELF OUT";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["image", elf] => image(elf),
        ["page", elf, out] => write_page(elf, out),
        ["page", elf, out, "--check"] => check_page(elf, out),
        ["flash", elf, out] => write_flash(elf, out),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("portwright_stamp: {why}");
            ExitCode::FAILURE
        }
    }
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("reading {path}: {e}"))
}

fn write(path: &str, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| format!("writing {path}: {e}"))
}

fn image(path: &str) -> Result<(), String> {
    let mut elf = read(path)?;
    stamp(&mut elf).map_err(|e| format!("{path}: {e}"))?;
    write(path, &elf)
}

fn write_page(path: &str, out: &str) -> Result<(), String> {
    let elf = read(path)?;
    let (page, info) = page(&elf).map_err(|e| format!("{path}: {e}"))?;
    write(out, page)?;
    println!(
        "boot page {} for layout {}: {out}",
        info.version, info.layout
    );
    Ok(())
}

fn write_flash(path: &str, out: &str) -> Result<(), String> {
    let elf = read(path)?;
    let flash = flash(&elf).map_err(|e| format!("{path}: {e}"))?;
    write(out, &flash)?;
    println!("{} bytes from {FLASH_START:#010x}: {out}", flash.len());
    Ok(())
}

fn check_page(path: &str, out: &str) -> Result<(), String> {
    let elf = read(path)?;
    let (page, _) = page(&elf).map_err(|e| format!("{path}: {e}"))?;
    if read(out)? != page {
        return Err(format!(
            "{out} is not what the source builds: just boot-page"
        ));
    }
    Ok(())
}
