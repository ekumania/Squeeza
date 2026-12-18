#!/usr/bin/env python3
r"""Download Ghostscript for Windows and lay it out for bundling with Squeeza.

    python3 scripts/fetch-ghostscript-windows.py x64   # or x86
    python3 scripts/fetch-ghostscript-windows.py x64 --from-installed

Makes src-tauri/binaries/gs-<arch>/ with the console program, its DLL, the
Visual C++ runtime DLLs it needs (taken from the redistributable inside the
Ghostscript installer, so it runs on a PC without that runtime), the license
and a note on where its source is. Ghostscript's Windows build carries its
fonts and init files inside the DLL, so nothing else is needed.

Needs 7z (p7zip-full). The download is checked against Artifex's SHA-512.

--from-installed (Windows only) downloads nothing and needs no 7z: it copies
Ghostscript from an install of this same version (C:\Program Files\gs\gs<ver>
for x64, C:\Program Files (x86)\gs\gs<ver> for x86, or the folder given
after the flag) and the Visual C++ runtime from Windows' own system folder.
"""
import hashlib, os, shutil, struct, subprocess, sys, tempfile, urllib.request
from pathlib import Path

VERSION, TAG = "10.08.1", "gs10081"
RELEASES = f"https://github.com/ArtifexSoftware/ghostpdl-downloads/releases/download/{TAG}"
SOURCE = f"https://github.com/ArtifexSoftware/ghostpdl/tree/{TAG}"
ARCHES = {
    "x64": dict(
        installer="gs10081w64.exe", bits="64", machine=0x8664,
        runtime=["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"],
        sha512="495f06bd98760fc35eb37fc95c1e5934780bed8934cc0180cac58e66464aa09c"
               "92b020ff3d3e622a3ac5db792284444967a59b263c54d5fd364f221295e8852f"),
    "x86": dict(
        installer="gs10081w32.exe", bits="32", machine=0x14C,
        runtime=["vcruntime140.dll", "msvcp140.dll"],
        sha512="7a451cdd6086d7bc8bb7378c1f4363bc8f0cd17eab70d8fb31e2e09bee7999b3"
               "8a7cfef798dcbe5b1cb0f875560c19b0799347dc0a603440cc7e39d08bf603a0"),
}
NOTICE = f"""Ghostscript {VERSION}

Squeeza uses this copy of Ghostscript, unchanged, to compress PDF files.
Ghostscript is Copyright (C) Artifex Software, Inc. and is licensed under the
GNU Affero General Public License version 3 (see COPYING in this folder).
Its source code for this exact version is at
  {SOURCE}
and in the release downloads at
  {RELEASES}

The vcruntime140*.dll and msvcp140.dll files are Microsoft's Visual C++
runtime, which Ghostscript needs, redistributed from the Visual C++
Redistributable that comes inside Ghostscript's own installer.
"""


def sevenzip(archive, into):
    subprocess.run(["7z", "x", "-y", f"-o{into}", str(archive)], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def machine(pe):
    data = pe.read_bytes()
    if data[:2] != b"MZ":
        return None
    at = struct.unpack_from("<I", data, 0x3C)[0]
    return struct.unpack_from("<H", data, at + 4)[0] if data[at:at + 4] == b"PE\0\0" else None


def carve_cabinets(exe, into):
    """The redistributable is a WiX bundle; its payload cabinets sit inside the exe."""
    data, i, n = exe.read_bytes(), 0, 0
    while (i := data.find(b"MSCF\0\0\0\0", i)) >= 0:
        size = struct.unpack_from("<I", data, i + 8)[0]
        if 0 < size <= len(data) - i:
            (into / f"c{n}.cab").write_bytes(data[i:i + size])
            n, i = n + 1, i + size
        else:
            i += 4
    return sorted(into.glob("*.cab"))


def runtime_dlls(redist, arch, work):
    """Unpack cabinets and the MSIs in them until every runtime DLL is found."""
    want, found = {n.lower() for n in arch["runtime"]}, {}
    queue = carve_cabinets(redist, work)
    while queue and want - found.keys():
        archive = queue.pop(0)
        out = archive.with_suffix(archive.suffix + ".d")
        try:
            sevenzip(archive, out)
        except subprocess.CalledProcessError:
            continue
        # The 32-bit redistributable also carries Windows Update packages (the
        # Universal C Runtime for old Windows), thousands of files deep and
        # without the DLLs wanted here: never unpack those any further.
        if (out / "WSUSSCAN.cab").exists():
            continue
        for f in out.rglob("*"):
            if not f.is_file():
                continue
            name = f.name.lower()
            if name.endswith(".msi") or name.endswith(".cab") or "." not in name:
                queue.append(f)
            # MSI streams are named like vcruntime140.dll_amd64; match on the stem.
            for w in want:
                if (name == w or name.startswith(w)) and machine(f) == arch["machine"]:
                    found.setdefault(w, f)
    missing = want - found.keys()
    if missing:
        sys.exit(f"runtime DLLs not found in the redistributable: {sorted(missing)}")
    return found


def from_installed(name, arch, dest, where):
    """Lays out `dest` from an installed Ghostscript and Windows' runtime DLLs."""
    bits = arch["bits"]
    if where is None:
        programs = os.environ.get("ProgramFiles" if name == "x64" else "ProgramFiles(x86)", "")
        where = Path(programs) / "gs" / f"gs{VERSION}"
    where = Path(where)
    exe = where / "bin" / f"gswin{bits}c.exe"
    if not exe.is_file():
        sys.exit(f"no Ghostscript {VERSION} ({name}) at {where}")
    version = subprocess.run([str(exe), "--version"], capture_output=True, text=True).stdout.strip()
    if version != VERSION:
        sys.exit(f"{exe} is Ghostscript {version or '?'}, not {VERSION}")
    # On 64-bit Windows, 32-bit system DLLs live in SysWOW64.
    windir = Path(os.environ.get("SystemRoot", r"C:\Windows"))
    system = windir / ("System32" if name == "x64" else "SysWOW64")
    dlls = {}
    for w in arch["runtime"]:
        f = system / w
        if not f.is_file() or machine(f) != arch["machine"]:
            sys.exit(f"{f}: not found, or not a {name} DLL (is the Visual C++ runtime installed?)")
        dlls[w] = f

    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    for f in [f"gswin{bits}c.exe", f"gsdll{bits}.dll"]:
        shutil.copy2(where / "bin" / f, dest / f)
    for w, f in dlls.items():
        shutil.copy2(f, dest / w)
    shutil.copy2(where / "doc" / "COPYING", dest / "COPYING")
    (dest / "README-Ghostscript.txt").write_text(
        NOTICE.replace("redistributed from the Visual C++\nRedistributable that comes inside Ghostscript's own installer.",
                       "redistributed from the Visual C++\nRedistributable installed on the build machine."),
        newline="\r\n")


def main():
    args = sys.argv[1:]
    if not args or args[0] not in ARCHES or (len(args) > 1 and args[1] != "--from-installed") or len(args) > 3:
        sys.exit(__doc__)
    name, arch = args[0], ARCHES[args[0]]
    dest = Path(__file__).resolve().parent.parent / "src-tauri" / "binaries" / f"gs-{name}"
    if len(args) > 1:
        from_installed(name, arch, dest, args[2] if len(args) > 2 else None)
        for f in sorted(dest.iterdir()):
            print(f"  {f.relative_to(dest.parent.parent.parent)}  {f.stat().st_size:,}")
        return
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        installer = tmp / arch["installer"]
        print(f"downloading {arch['installer']}")
        urllib.request.urlretrieve(f"{RELEASES}/{arch['installer']}", installer)
        if hashlib.sha512(installer.read_bytes()).hexdigest() != arch["sha512"]:
            sys.exit(f"{arch['installer']}: SHA-512 does not match Artifex's published sum")
        sevenzip(installer, tmp / "gs")
        work = tmp / "redist"
        work.mkdir()
        redist = next((tmp / "gs").glob("vcredist_*.exe"))
        dlls = runtime_dlls(redist, arch, work)

        if dest.exists():
            shutil.rmtree(dest)
        dest.mkdir(parents=True)
        bits = arch["bits"]
        for f in [f"gswin{bits}c.exe", f"gsdll{bits}.dll"]:
            shutil.copy2(tmp / "gs" / "bin" / f, dest / f)
        for w, f in dlls.items():
            shutil.copy2(f, dest / w)
        shutil.copy2(tmp / "gs" / "doc" / "COPYING", dest / "COPYING")
        (dest / "README-Ghostscript.txt").write_text(NOTICE, newline="\r\n")
    for f in sorted(dest.iterdir()):
        print(f"  {f.relative_to(dest.parent.parent.parent)}  {f.stat().st_size:,}")


if __name__ == "__main__":
    main()
