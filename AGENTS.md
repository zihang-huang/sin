# AGENTS.md

## Repository Overview

- Project: `sin`
- Language: Rust, edition `2024`
- App type: single binary crate with both GUI and CLI entry paths
- Domain: PlayStation 2 memory card manager and save data manager
- Main entry point: `src/main.rs`
- Core modules:
- `src/app.rs`: egui/eframe GUI
- `src/cli.rs`: command-line interface
- `src/memcard.rs`: PS2 memory card image parsing and mutation
- `src/save.rs`: save container import/export logic
- `src/icon.rs`: PS2 icon parsing and rendering
- `src/ps2.rs`: low-level PS2 structures and helpers
- `src/lzari.rs`: compression codec used by save formats

## Agent Instructions

- Keep changes minimal and local.
- Prefer matching existing patterns over introducing new abstractions.
- This repo is a binary crate, not a workspace.
- Tests are inline unit tests inside source modules under `#[cfg(test)]`.
- There is currently no `AGENTS.md` elsewhere in this repo.
- No Cursor rules were found in `.cursor/rules/` or `.cursorrules`.
- No Copilot instructions were found in `.github/copilot-instructions.md`.

## Build Commands

- Build debug binary: `cargo build`
- Build release binary: `cargo build --release`
- Check compilation without linking artifacts: `cargo check`
- Run GUI app: `cargo run`
- Run GUI explicitly: `cargo run -- gui`
- Run CLI help: `cargo run -- help`
- Example CLI directory listing: `cargo run -- <memcard.ps2> dir`
- Example CLI free-space output: `cargo run -- <memcard.ps2> df`
- Example CLI export: `cargo run -- <memcard.ps2> export BASLUS-12345`

## Format And Lint Commands

- Format code: `cargo fmt`
- Check formatting only: `cargo fmt --check`
- Run clippy on the main crate and tests: `cargo clippy --all-targets --all-features`
- This repo currently produces clippy warnings; do not assume `clippy -D warnings` is clean.
- If you touch code, keep it `rustfmt`-compatible even if unrelated files are not perfectly formatted yet.

## Test Commands

- Run all tests: `cargo test`
- List all tests: `cargo test -- --list`
- Run one exact unit test: `cargo test save::tests::psu_round_trip -- --exact`
- Run one test by substring: `cargo test psu_round_trip`
- Run all tests in one module by filter: `cargo test save::tests`
- Run with output visible: `cargo test save::tests::max_round_trip -- --exact --nocapture`

## Known Test Targets

- `icon::tests::parses_icon_sys_names`
- `icon::tests::parses_minimal_icon_model`
- `lzari::tests::lzari_round_trip`
- `memcard::tests::ecc_page_layout_matches_ps2_spare_layout`
- `memcard::tests::indirect_fat_table_skips_reserved_gap`
- `ps2::tests::dirent_round_trip`
- `save::tests::max_round_trip`
- `save::tests::psu_round_trip`
- `save::tests::psu_round_trip_with_multiple_files_and_padding`

## Practical Validation Workflow

- For small logic changes in one module, run the narrowest relevant test first.
- After a passing targeted test, run `cargo test` if the change could affect shared parsing or data layout.
- Run `cargo fmt --check` after edits.
- Run `cargo clippy --all-targets --all-features` for non-trivial changes, but expect pre-existing warnings.
- For GUI-only changes, still run unit tests because app state interacts with save and memory-card code.

## Code Style Guidelines

## Imports

- Group imports in this order:
- standard library imports first
- third-party crate imports second
- local `crate::...` imports last
- Separate groups with a blank line.
- Prefer named imports over glob imports.
- Existing files often let `rustfmt` normalize import ordering; follow that rather than hand-styling.

## Formatting

- Follow `rustfmt` defaults.
- Use 4-space indentation.
- Keep lines readable; let `rustfmt` decide final wrapping.
- Prefer trailing commas in multiline literals and argument lists.
- Use compact expressions when clear, but expand chained logic once it becomes hard to scan.
- Preserve the existing style of `let Some(x) = ... else { ... };` for early exits.

## Types And Data Modeling

- Use `anyhow::Result<T>` for fallible operations across the crate.
- Use concrete integer widths for on-disk and protocol data: `u8`, `u16`, `u32`.
- Use `usize` for in-memory lengths, indexes, offsets, and capacities.
- Small copyable value types should derive `Copy` when that matches existing usage, for example `Tod`.
- Stateful or heap-owning structs typically derive `Clone` or `Default` only when needed.
- Keep parsing structures close to the binary format; avoid unnecessary wrapper types.

## Naming Conventions

- Types and enums: `PascalCase`
- Functions and methods: `snake_case`
- Local variables and fields: `snake_case`
- Constants: `SCREAMING_SNAKE_CASE`
- Test names describe behavior, for example `psu_round_trip_with_multiple_files_and_padding`.
- Use domain-accurate names such as `dirent`, `fat_cluster`, `icon_sys`, and `allocatable_cluster_limit`.

## Error Handling

- Prefer `bail!` for validation failures and unsupported format cases.
- Prefer `anyhow!(...)` or `ok_or_else(|| anyhow!(...))` when converting `Option` into an error.
- Add `with_context(...)` to filesystem reads/writes and other operations where the path matters.
- Error messages in this repo are direct and user-facing; keep them specific.
- Avoid `unwrap()` and `expect()` in non-test code.
- In binary parsing, validate lengths before slicing and return structured errors on truncation.

## Control Flow

- Prefer early returns over deep nesting.
- Use `match` for format dispatch and CLI command dispatch.
- Use iterator helpers when they improve clarity, but plain `for` loops are common and acceptable here.
- Keep helper functions private unless they are reused across modules.

## Comments And Documentation

- Keep comments sparse and only where binary-format logic or UI behavior is non-obvious.
- Do not add redundant comments describing obvious assignments.
- There are currently few doc comments; match the existing style unless adding a public API truly needs explanation.

## Testing Style

- Keep tests in the same file as the implementation under `#[cfg(test)] mod tests`.
- Prefer round-trip tests for binary formats and serializers.
- Build minimal byte fixtures inline when practical.
- `unwrap()` is acceptable in tests when failure should immediately fail the test.
- Name tests after the exact behavior or invariant being checked.

## GUI And CLI Conventions

- The app defaults to GUI mode when no CLI args are provided.
- CLI commands are implemented in `src/cli.rs` and should remain simple and explicit.
- GUI code uses `eframe::egui` directly without extra architectural layers.
- Keep UI state in structs and mutate it directly rather than introducing unnecessary state machines.

## Binary Parsing And Persistence Rules

- Preserve exact file-layout behavior unless the task explicitly requires changing format support.
- Be careful with endianness; this repo uses `byteorder::LittleEndian` for many PS2 structures.
- Respect cluster alignment and padding helpers such as `round_up`.
- Do not silently relax validation for corrupt or truncated files.
- When writing back memory card data, prioritize correctness and explicit bounds checks over cleverness.

## When Making Changes

- Inspect the touched module first; conventions vary slightly between GUI code and binary-format code.
- If a change affects import/export logic, look for a nearby round-trip test to extend.
- If a change affects PS2 layout details, verify integer widths and alignment assumptions carefully.
- If a change only updates agent guidance, do not modify Rust sources unnecessarily.
