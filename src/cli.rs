use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Result, bail};

use crate::memcard::MemoryCardImage;
use crate::save::SaveFile;

pub fn run(args: Vec<OsString>) -> Result<()> {
    if args.is_empty() {
        print_usage();
        return Ok(());
    }

    let first = args[0].to_string_lossy();
    if matches!(first.as_ref(), "help" | "-h" | "--help") {
        print_usage();
        return Ok(());
    }

    if args.len() < 2 {
        print_usage();
        bail!("expected a memory card path and command");
    }

    let card_path = PathBuf::from(&args[0]);
    let command = args[1].to_string_lossy();
    match command.as_ref() {
        "dir" => cmd_dir(card_path),
        "df" => cmd_df(card_path),
        "import" => cmd_import(card_path, &args[2..]),
        "export" => cmd_export(card_path, &args[2..]),
        "delete" => cmd_delete(card_path, &args[2..]),
        _ => {
            print_usage();
            bail!("unknown command: {}", command)
        }
    }
}

fn cmd_dir(card_path: PathBuf) -> Result<()> {
    let card = MemoryCardImage::open(&card_path)?;
    for save in card.list_all_saves()? {
        let title = format!("{} {}", save.title_line1, save.title_line2)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if title.is_empty() {
            println!(
                "{}\t{} KB\t{}",
                save.dirname,
                save.size_bytes / 1024,
                save.modified
            );
        } else {
            println!(
                "{}\t{}\t{} KB\t{}",
                save.dirname,
                title,
                save.size_bytes / 1024,
                save.modified
            );
        }
    }
    println!("\n{} KB Free", card.free_space_bytes()? / 1024);
    Ok(())
}

fn cmd_df(card_path: PathBuf) -> Result<()> {
    let card = MemoryCardImage::open(&card_path)?;
    let free = card.free_space_bytes()?;
    let total = card.allocatable_space_bytes();
    println!("Free:  {} KB", free / 1024);
    println!("Total: {} KB", total / 1024);
    Ok(())
}

fn cmd_import(card_path: PathBuf, args: &[OsString]) -> Result<()> {
    if args.is_empty() {
        bail!("import requires at least one save file path");
    }

    let mut card = MemoryCardImage::open(&card_path)?;
    for path in args.iter().map(PathBuf::from) {
        let save = SaveFile::from_path(&path)?;
        let dirname = save.dirent.name.clone();
        card.import_save(save)?;
        println!("Imported {} from {}", dirname, path.display());
    }
    Ok(())
}

fn cmd_export(card_path: PathBuf, args: &[OsString]) -> Result<()> {
    if args.is_empty() {
        bail!("export requires a save directory name");
    }

    let mut index = 0_usize;
    let mut max = false;
    if let Some(flag) = args.first() {
        let flag = flag.to_string_lossy();
        if matches!(flag.as_ref(), "-m" | "--max") {
            max = true;
            index += 1;
        }
    }

    let dirname = args
        .get(index)
        .map(|arg| arg.to_string_lossy().to_string())
        .ok_or_else(|| anyhow::anyhow!("export requires a save directory name"))?;
    index += 1;

    let card = MemoryCardImage::open(&card_path)?;
    let save = card.export_save_named(&dirname)?;
    let extension = if max { "max" } else { "psu" };
    let output = args
        .get(index)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("{}.{}", save.export_basename(), extension)));

    let bytes = if max {
        save.save_max()?
    } else {
        save.save_psu()?
    };
    std::fs::write(&output, bytes)?;
    println!("Exported {} to {}", dirname, output.display());
    Ok(())
}

fn cmd_delete(card_path: PathBuf, args: &[OsString]) -> Result<()> {
    if args.is_empty() {
        bail!("delete requires at least one save directory name");
    }

    let mut card = MemoryCardImage::open(&card_path)?;
    for dirname in args.iter().map(|arg| arg.to_string_lossy().to_string()) {
        card.delete_save_named(&dirname)?;
        println!("Deleted {}", dirname);
    }
    Ok(())
}

pub fn print_usage() {
    println!("sin");
    println!("sin <memcard.ps2> dir");
    println!("sin <memcard.ps2> df");
    println!("sin <memcard.ps2> import <savefile>...");
    println!("sin <memcard.ps2> export [-m|--max] <dirname> [output]");
    println!("sin <memcard.ps2> delete <dirname>...");
}
