# Squeeza

Drop-in PDF compressor for Windows and macOS.

Drop PDF files (or whole folders) onto the window, see how much each file is expected to shrink, then press **Start**. The gear button opens Settings.

> **Status:** early development. The window, file drop and file list work; compression is not wired up yet.

## Planned features

- Compress many PDFs at once, with a size estimate per file before you start
- Quality presets (low / medium / high) or a custom DPI and JPEG quality
- Target-size mode: "make every file smaller than 5 MB"
- Handles PDFs that mix digital pages and scanned pages
- Keeps the original whenever the compressed file would be bigger

## Build from source

Requirements:

- [Rust](https://rustup.rs) (stable)
- [Node.js](https://nodejs.org) 20+
- Tauri prerequisites for your OS: <https://tauri.app/start/prerequisites/>
- [Ghostscript](https://ghostscript.com/releases/gsdnld.html) 10.x (the compression engine)

```sh
npm install
npm run tauri dev     # run in development
npm run tauri build   # build an installer
```

Run the Rust tests with `cargo test` inside `src-tauri/`.

## License

Squeeza is licensed under the [GNU Affero General Public License v3.0](LICENSE).
It uses [Ghostscript](https://ghostscript.com) by Artifex Software, also licensed under the AGPL-3.0.
