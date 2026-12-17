# Squeeza

Drop-in PDF compressor for Windows and macOS.

Drop PDF files (or whole folders) onto the window, see how much each file is expected to shrink, then press **Start**. Compressed files are saved next to the originals as `name_compressed.pdf`; the originals are never changed.

> **Status:** works on Windows (x64 and x86, tested on a real PC). macOS builds have not been made or tested yet. There are no published downloads yet: build an installer as described below. See [docs/STATUS.md](docs/STATUS.md) for what is done and what is next.

## Features

- Compress many PDFs at once, a few at a time in parallel, with a size estimate per file before you start
- Quality presets: low, medium or high compression
- Target-size mode: "no file bigger than 5 MB". Squeeza finds the best quality that fits
- Splitting: in target-size mode, a file that is still too big at medium compression is cut into parts (`name_compressed_part1.pdf`, `_part2`, …), each under the size limit
- Handles PDFs that mix digital pages and scanned pages, and file names in Thai or any other language
- Keeps the original whenever the compressed file would be bigger
- Windows builds carry their own Ghostscript, so nothing else needs installing

Planned: custom DPI and JPEG quality, more settings (output folder, quality when splitting), macOS builds, signed installers. See [docs/STATUS.md](docs/STATUS.md).

## Install on Windows

Squeeza needs Windows 10 or 11 with the Microsoft Edge WebView2 runtime, which Windows 10 and 11 normally already have.

- **64-bit Windows**: `Squeeza_<version>_x64-setup.exe`, or the `x64-portable.zip`
- **32-bit Windows**: `Squeeza_<version>_x86-setup.exe`, or the `x86-portable.zip`. These also run on 64-bit Windows.

For the portable zip, unzip it anywhere and run `Squeeza.exe`. Keep the `gs` folder next to it. The installers are not signed yet, so Windows SmartScreen may warn: choose **More info**, then **Run anyway**.

## Build from source

Requirements:

- [Rust](https://rustup.rs) (stable)
- [Node.js](https://nodejs.org) 20+
- Tauri prerequisites for your OS: <https://tauri.app/start/prerequisites/>
- [Ghostscript](https://ghostscript.com/releases/gsdnld.html) 10.x (the compression engine), installed, or fetched for Windows builds as described below

```sh
npm install
npm run tauri dev     # run in development
npm run tauri build   # build an installer
```

Run the Rust tests with `cargo test` inside `src-tauri/`.

### Windows builds with Ghostscript inside

A Windows build can carry its own Ghostscript, so it needs no separate install.
Squeeza looks for it in a `gs` folder next to `Squeeza.exe` first. To build one
(needs Python 3 and 7-Zip's `7z`):

```sh
python3 scripts/fetch-ghostscript-windows.py x64    # or x86 for 32-bit Windows
npm run tauri build -- --config src-tauri/tauri.windows-x64.conf.json
```

The script downloads Ghostscript from Artifex's GitHub releases, checks it, and
puts it in `src-tauri/binaries/gs-x64/` (not committed) with the Visual C++
runtime DLLs it needs and its license. The installer copies that folder to
`gs\`; for a portable copy, put the folder next to `Squeeza.exe` as `gs`.

## License

Squeeza is licensed under the [GNU Affero General Public License v3.0](LICENSE).
It uses [Ghostscript](https://ghostscript.com) by Artifex Software, also licensed under the AGPL-3.0.
Windows builds include an unmodified copy of Ghostscript in their `gs` folder, with its license and a link to its source code.
