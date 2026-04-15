<p align="center">
  <em>"Sin is our punishment for letting things get out of hand."</em><br />
  <strong>Wakka</strong> <em>(Final Fantasy X)</em>
</p>

<p align="center">
  <img src="sin.png" width="220" alt="sin icon" />
</p>

<h1 align="center">sin</h1>

<p align="center">A PlayStation 2 memory card manager and save data manager with both GUI and CLI workflows.</p>

<p align="center">
  <img src="screenshot.png" width="900" alt="sin screenshot" />
</p>

## Features

- Open and edit PlayStation 2 memory card image files in `.ps2` format.
- Browse saves with title, directory name, modified time, file count, and size.
- Import packaged save formats: `.psu`, `.max`, `.cbs`, `.sps`, and `.xps`.
- Export saves as `.psu`, or as `.max` for single-save exports.
- Delete saves directly from the memory card image.
- Inspect a save's internal files in the GUI.
- Export or replace individual files inside a save.
- Hex-edit file contents and write the changes back to the card image.
- Preview PS2 save icons directly in the app.

## GUI

The GUI is the default mode.

```bash
cargo run
```

You can also launch it explicitly:

```bash
cargo run -- gui
```

How to use it:

1. Click `Open Card` and choose a `.ps2` memory card image.
2. Use `Import Saves` to bring in save exports from `.psu`, `.max`, `.cbs`, `.sps`, or `.xps` files.
3. Select one or more saves from the left panel.
4. Use `Export Saves` to export the selection.
5. Use `Delete Saves` to remove the selected saves from the card.
6. Select exactly one save to inspect its metadata, icon, and internal files.
7. In the file editor, use `Export`, `Replace`, `Apply Hex`, `Save to Card`, and `Revert` as needed.

Notes:

- With one save selected, the export dialog can write either `.psu` or `.max` depending on the filename extension you choose.
- With multiple saves selected, the GUI exports them as `.psu` files into a folder.
- `Save to Card` writes the edited save data back into the opened `.ps2` image.

## CLI

If you pass arguments, `sin` runs in CLI mode.

After building, the commands are:

```bash
sin <memcard.ps2> dir
sin <memcard.ps2> df
sin <memcard.ps2> import <savefile>...
sin <memcard.ps2> export [-m|--max] <dirname> [output]
sin <memcard.ps2> delete <dirname>...
```

You can also run them through Cargo:

```bash
cargo run -- <memcard.ps2> dir
cargo run -- <memcard.ps2> df
cargo run -- <memcard.ps2> import BASLUS-12345.psu
cargo run -- <memcard.ps2> export BASLUS-12345
cargo run -- <memcard.ps2> export --max BASLUS-12345 BASLUS-12345.max
cargo run -- <memcard.ps2> delete BASLUS-12345
```

Command summary:

- `dir`: list saves on the memory card and show remaining free space.
- `df`: show free and total allocatable space.
- `import`: import one or more packaged save files into the card image.
- `export`: export a save by directory name as `.psu` by default, or `.max` with `--max`.
- `delete`: remove one or more saves by directory name.

## Build

This project is a single Rust binary crate.

Requirements:

- A recent Rust toolchain with Cargo.

Build commands:

```bash
cargo build
cargo build --release
```

Useful development commands:

```bash
cargo fmt --check
cargo test
cargo clippy --all-targets --all-features
```

The release binary will be available under `target/release/sin`.
