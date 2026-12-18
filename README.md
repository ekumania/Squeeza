# Squeeza

Drop-in PDF compressor for Windows and macOS.

Drop PDF files (or whole folders) onto the window, see how much each file is expected to shrink, then press **Compress**. Compressed files are saved next to the originals as `name_compressed.pdf`; the originals are never changed.

**[⬇ Download the latest version for Windows](https://github.com/ekumania/Squeeza/releases/latest)**

> **Status:** works on Windows (64-bit and 32-bit). A macOS version is planned but not built yet. See [docs/STATUS.md](docs/STATUS.md) for what is done and what is next.

## Features

- Compress many PDFs at once, a few at a time in parallel, with a size estimate per file before you start
- Quality presets (light, medium or strong compression), or your own image resolution and JPEG quality
- Target-size mode: "no file bigger than 5 MB". Squeeza finds the best quality that fits
- Splitting: in target-size mode, a file that is still too big at medium compression is cut into parts (`name_compressed_part1.pdf`, `_part2`, …), each under the size limit
- Handles PDFs that mix digital pages and scanned pages, and file names in Thai or any other language
- Keeps the original whenever the compressed file would be bigger
- English and Thai: switch with the EN / TH button next to Settings
- Windows builds carry their own Ghostscript, so nothing else needs installing

- Opens password-protected PDFs (the password is used only to open the file) and repairs partly damaged ones where Ghostscript can
- Settings: output folder, file name suffix, how many files to compress at once, quality of split files

Planned: a macOS version, signed downloads. See [docs/STATUS.md](docs/STATUS.md).

## Install on Windows

Download from the [latest release](https://github.com/ekumania/Squeeza/releases/latest):

- **64-bit Windows** (almost every PC today): `Squeeza-<version>-x64-portable.zip`
- **32-bit Windows**: `Squeeza-<version>-x86-portable.zip`. This one also runs on 64-bit Windows.

Unzip it anywhere and run `Squeeza.exe`. Nothing needs installing: Ghostscript is in the `gs` folder, so keep that folder next to `Squeeza.exe`. To remove Squeeza, delete the folder.

Squeeza needs Windows 10 or 11 with the Microsoft Edge WebView2 runtime, which Windows 10 and 11 normally already have. The program is not signed yet, so Windows SmartScreen may warn the first time: choose **More info**, then **Run anyway**.

Older versions are on the [releases page](https://github.com/ekumania/Squeeza/releases).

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
`gs\`.

Without 7-Zip, on a Windows PC that has Ghostscript 10.08.1 installed, add
`--from-installed`: the script then copies that install and the Visual C++
runtime from Windows' system folder instead of downloading anything.

### Portable build

```powershell
python scripts/fetch-ghostscript-windows.py x64 --from-installed   # or without the flag, to download
pwsh scripts/build-portable.ps1                                    # -Arch x86 for 32-bit (after: rustup target add i686-pc-windows-msvc)
```

This makes `dist/Squeeza-<version>-x64-portable/` (`Squeeza.exe`, the `gs`
folder, `LICENSE.txt`, `README.txt`) and a zip of it, about 16 MB.

## License

Squeeza is licensed under the [GNU Affero General Public License v3.0](LICENSE).
It uses [Ghostscript](https://ghostscript.com) by Artifex Software, also licensed under the AGPL-3.0.
Windows builds include an unmodified copy of Ghostscript in their `gs` folder, with its license and a link to its source code.
