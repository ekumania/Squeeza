# Squeeza: notes for Claude Code

Squeeza is a PDF compressor for Windows and macOS: Tauri 2 (Rust) + SvelteKit
(Svelte 5, TypeScript), with Ghostscript as the engine. License: AGPL-3.0.

**Before starting work, read [docs/STATUS.md](docs/STATUS.md)**: what is done,
how releases are made, and what is next (the macOS app).

## Working with the owner

- Reply in Thai. Code, comments, commit messages and the README stay in English;
  `docs/STATUS.md` is written in Thai.
- Commit and push only when asked, each time. Tags and GitHub Releases too.
- Never commit Ghostscript binaries, installers or build output:
  `src-tauri/binaries/` and `dist/` are git-ignored on purpose.
- Comparing compression results with other tools (Foxit) is on hold: do not
  bring it up unless asked.

## Checks before a commit

- `npm run check` (svelte-check): 0 errors
- In `src-tauri/`: `cargo test --lib` and `cargo clippy --lib --tests` (no warnings).
  Engine tests run real Ghostscript and are skipped silently if none is found.

## Things that are easy to get wrong

- The version is in three files, kept equal: `package.json`,
  `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`. Zip names and the
  version shown in Settings come from `tauri.conf.json`.
- Every text the app shows lives in `src/lib/i18n.ts`, in an English (default)
  and a Thai table with the same keys. Add new text to both.
- On Windows, Ghostscript cannot open paths outside the ANSI code page (Thai
  file names): always go through `engine::paths`, never pass a path directly.
- Ghostscript is found by `engine::ghostscript::locate`: `SQUEEZA_GS`, then a
  `gs` folder next to the executable, then standard installs (incl. Homebrew), then `PATH`.
- On Windows the files are checked out with CRLF line endings.
