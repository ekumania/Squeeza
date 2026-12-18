<#
.SYNOPSIS
  Builds a portable Squeeza for Windows: a folder and a zip with Squeeza.exe
  and its own Ghostscript in a "gs" folder beside it. Nothing to install.

.EXAMPLE
  pwsh scripts/build-portable.ps1            # 64-bit
  pwsh scripts/build-portable.ps1 -Arch x86  # 32-bit (needs the i686-pc-windows-msvc Rust target)

  Ghostscript must be laid out first, in src-tauri/binaries/gs-<arch>/:
  python scripts/fetch-ghostscript-windows.py x64                    # download it (needs 7z)
  python scripts/fetch-ghostscript-windows.py x64 --from-installed   # or copy an installed one

  The result goes to dist/Squeeza-<version>-<arch>-portable/ and the .zip of it.
#>
param([ValidateSet("x64", "x86")] [string] $Arch = "x64")

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$gs = Join-Path $root "src-tauri/binaries/gs-$Arch"
$console = if ($Arch -eq "x64") { "gswin64c.exe" } else { "gswin32c.exe" }
if (-not (Test-Path (Join-Path $gs $console))) {
    throw "No Ghostscript in $gs. Run: python scripts/fetch-ghostscript-windows.py $Arch [--from-installed]"
}

$version = (Get-Content (Join-Path $root "src-tauri/tauri.conf.json") -Raw | ConvertFrom-Json).version
$triple = if ($Arch -eq "x64") { "x86_64-pc-windows-msvc" } else { "i686-pc-windows-msvc" }

# Only the program: the gs folder is copied beside it below.
Push-Location $root
try {
    npm run tauri build -- --no-bundle --target $triple
    if ($LASTEXITCODE -ne 0) { throw "tauri build failed ($LASTEXITCODE)" }
} finally {
    Pop-Location
}
$exe = Join-Path $root "src-tauri/target/$triple/release/squeeza.exe"
if (-not (Test-Path $exe)) { throw "the build did not produce $exe" }

$name = "Squeeza-$version-$Arch-portable"
$dist = Join-Path $root "dist"
$out = Join-Path $dist $name
if (Test-Path $out) { Remove-Item $out -Recurse -Force }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item $exe (Join-Path $out "Squeeza.exe")
Copy-Item $gs (Join-Path $out "gs") -Recurse
Copy-Item (Join-Path $root "LICENSE") (Join-Path $out "LICENSE.txt")
$readme = @"
Squeeza $version ($Arch), portable

Unzip anywhere and run Squeeza.exe. Keep the "gs" folder next to it:
it is the Ghostscript that does the compressing.
Settings are kept in %LOCALAPPDATA%\com.ekumania.squeeza.
Needs Microsoft Edge WebView2, which comes with Windows 10 and 11.

แตกไฟล์ไว้ที่ไหนก็ได้ แล้วเปิด Squeeza.exe ได้เลย ไม่ต้องติดตั้ง
ต้องเก็บโฟลเดอร์ "gs" ไว้ข้างกัน เพราะเป็น Ghostscript ที่ใช้บีบไฟล์

Squeeza is free software under the GNU AGPL v3 (LICENSE.txt).
Source: https://github.com/ekumania/Squeeza
Ghostscript's license and source: gs\COPYING, gs\README-Ghostscript.txt
"@
# UTF-8 with BOM, so every Notepad shows the Thai lines.
[IO.File]::WriteAllText((Join-Path $out "README.txt"), $readme.Replace("`r`n", "`n").Replace("`n", "`r`n"), [Text.UTF8Encoding]::new($true))

$zip = "$out.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path $out -DestinationPath $zip
$size = (Get-Item $zip).Length / 1MB
Write-Host ("{0}`n{1} ({2:N1} MB)" -f $out, $zip, $size)
