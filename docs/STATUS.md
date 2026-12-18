# Squeeza: ทำอะไรไปแล้ว และต้องทำอะไรต่อ

อัปเดตล่าสุด: 18 ธ.ค. 2026 (ออก 1.1.0 บน GitHub Releases, repo เป็น public แล้ว)

**สรุปสั้นๆ:** ตัว Windows เสร็จและแจกแล้ว (x64 และ x86, portable มี Ghostscript ในตัว)
ภาษาอังกฤษ/ไทย ดาวน์โหลดได้ที่ <https://github.com/ekumania/Squeeza/releases/latest>
งานใหญ่ถัดไปคือ **ทำแอปบน macOS** (ดู "ต้องทำต่อ")

ไฟล์นี้รวม `plan-step-3.md` และ `todo.md` เดิมไว้ที่เดียว ใช้เป็นจุดเริ่มเมื่อจะทำต่อ
ไม่ว่าจะเป็นเครื่องไหน หรือ session ใหม่ของ Claude Code
(บอกให้อ่าน `docs/STATUS.md` ก่อนเริ่มงาน)

## เริ่มทำต่อบนเครื่องใหม่

```sh
git clone https://github.com/ekumania/Squeeza.git   # หรือ git pull ถ้ามีอยู่แล้ว
cd Squeeza
npm install
npm run tauri dev
```

สิ่งที่ต้องมีในเครื่อง:
- Rust (stable), Node.js 20+
- สิ่งที่ Tauri ต้องใช้ของแต่ละระบบ: <https://tauri.app/start/prerequisites/>
- Ghostscript 10.x เลือกได้ 2 ทาง:
  - ติดตั้งตามปกติ (Windows: `C:\Program Files\gs\...`)
  - หรือรัน `python scripts/fetch-ghostscript-windows.py x64` (ต้องมี `7z` ใน PATH)
    แล้วชี้ `SQUEEZA_GS` ไปที่ `src-tauri\binaries\gs-x64\gswin64c.exe`

ตรวจงานก่อน commit:
- `cargo test --lib` และ `cargo clippy --lib --tests` (ใน `src-tauri/`)
  - เทสต์ engine รันกับ Ghostscript จริง ถ้าหาไม่เจอจะข้ามไปเงียบๆ
  - ตอนนี้ผ่าน 53 ตัว ข้าม 1 ตัว (`report_accuracy` ที่ต้องสั่งรันเอง) (วัดบน Windows)
- `npm run check` (svelte-check)

Build สำหรับ Windows ที่มี Ghostscript ในตัว:

```sh
python scripts/fetch-ghostscript-windows.py x64
npm run tauri build -- --config src-tauri/tauri.windows-x64.conf.json
```

- 32-bit ใช้ `x86` แทน `x64` ทั้งสองบรรทัด
- ไฟล์ติดตั้งจะอยู่ใน `src-tauri/target/release/bundle/nsis/`
- ทำ portable: `pwsh scripts/build-portable.ps1` (ดูขั้นที่ 6)
  - build ด้วย MinGW ต้องใส่ `WebView2Loader.dll` เพิ่ม ส่วน build ด้วย MSVC บน Windows ไม่ต้อง (ฝังใน exe แล้ว)
- build ที่ส่งให้ลองครั้งก่อนทำด้วย MinGW บน Linux
  (`--target x86_64-pc-windows-gnu` / `i686-pc-windows-gnu`, `--bundles nsis`)
  บน Windows ใช้คำสั่งข้างบนได้เลย

## ทำไปแล้ว

### ขั้นที่ 1: ตัวบีบ (`src-tauri/src/engine/`)

- **หา Ghostscript** (`ghostscript.rs` `locate()`) ตามลำดับ:
  1. `SQUEEZA_GS`
  2. โฟลเดอร์ `gs\` ข้าง exe (ตัวที่มากับแอป)
  3. ที่ติดตั้งมาตรฐาน (รวม `Program Files (x86)`)
  4. `PATH`
- **ระดับคุณภาพ** (`mod.rs`):

  | ระดับ | ภาพสี/เทา | ภาพขาวดำ | JPEG |
  |---|---|---|---|
  | ต่ำ (Low) | 300 dpi | 600 dpi | 90 |
  | กลาง (Medium) | 150 dpi | 300 dpi | 75 |
  | สูง (High) | 72 dpi | 300 dpi | 60 |

  บังคับ encode JPEG ใหม่ เพื่อให้ค่าคุณภาพมีผลจริง
- **กันผลผิด**:
  - ถือว่าล้มเหลวถ้ามีหน้าไหนหายไป เพราะ gs จบด้วย exit 0 แม้ไฟล์มีรหัสผ่านหรือเสีย
  - เขียนลงไฟล์ชั่วคราวก่อน
  - ถ้าผลไม่เล็กลงก็เก็บต้นฉบับไว้
  - ลบไฟล์ค้างเมื่อเกิด error หรือกดยกเลิก
- **ชื่อไฟล์ภาษาไทยบน Windows** (`paths.rs`): gs เปิดชื่อนอก ANSI code page ไม่ได้
  จึงส่ง path ที่เปิดได้ให้แทน ไล่ตามลำดับ:
  1. path เดิม ถ้าเป็น ASCII ล้วน
  2. ชื่อสั้นแบบ 8.3
  3. hard link หรือสำเนาในโฟลเดอร์ทำงานที่ชื่อเป็น ASCII

  ไม่ส่งไฟล์ผ่าน stdin เพราะช้ากว่าราว 20 เท่าบน Windows
- **ผลลัพธ์**: เขียนข้างไฟล์ต้นฉบับเป็น `ชื่อ_compressed.pdf` ถ้าชื่อซ้ำจะเติม ` (2)`

### ขั้นที่ 2: โหมด "ไม่เกินขนาด" และการประเมินขนาด

- **ค้นหาขนาด** (`target.rs`, ใช้เมื่อไม่ติ๊กแบ่งไฟล์):
  - รัน gs ได้สูงสุด 5 รอบ (`MAX_PASSES`) ปรับ DPI ระหว่าง 36–300 โดยคุณภาพ JPEG ปรับตาม DPI
  - เดาขนาดจากเส้นโค้ง size = c·dpi^p ที่ลากผ่าน 2 รอบล่าสุด
  - เก็บผลที่คุณภาพสูงสุดซึ่งยังไม่เกินเป้า
  - ถ้าไม่มีรอบไหนถึงเป้า จะเก็บผลที่เล็กที่สุดแล้วแจ้ง `TargetMissed`
- **วิเคราะห์ไฟล์** (`analyze.rs`, ใช้ lopdf): อ่านจำนวนหน้า, ขนาดต่อหน้า, หน้าสแกนและความละเอียด,
  ภาพ JBIG2 และขนาดฟอนต์ที่ฝังไว้
- **ประเมินขนาดก่อนกดเริ่ม** (`estimate.rs`):
  - ไฟล์เล็กบีบทั้งไฟล์ลงไฟล์ชั่วคราว ได้ค่าที่แม่นตรง
  - ไฟล์ใหญ่ (เกิน 40 หน้า และเกิน 15 MB) สุ่มบีบบางหน้า แยกกลุ่มหน้าดิจิทัล, หน้าสแกนที่จะถูกลดความละเอียด
    และหน้าสแกนที่แค่ encode ใหม่
  - หักส่วนคงที่ของไฟล์ (fixed bytes) ออกก่อนคูณอัตราส่วน แล้วบวกกลับครั้งเดียว
    ไม่อย่างนั้นจะประเมินสูงเกินไปมากที่ 36 dpi
  - ความแม่น: ระดับต่ำ/กลาง/สูง คลาดไม่เกิน 0.1% ส่วนที่ 36 dpi คลาดราว −9%
- **หน้าแอป**:
  - แสดง `~X MB -y%` ของแต่ละไฟล์
  - เอาติ๊กออกเองถ้าลดได้ไม่ถึง 5% (ยกเว้นผู้ใช้ติ๊กเอง)
  - ประเมินพร้อมกันครั้งละ 2 ไฟล์ และหยุดรอระหว่างที่กำลังบีบ

### ขั้นที่ 3: คิวบีบพร้อมกัน และแบ่งไฟล์ (PR #1)

- **คิว** (`src/routes/+page.svelte`):
  - บีบพร้อมกัน `WORKERS = clamp(floor(คอร์/2), 1, 4)` ไฟล์ จากคิวเดียวกัน
  - แต่ละไฟล์จำค่าที่ตั้งไว้ตอนเข้าคิว
  - "ยกเลิกทั้งหมด" หยุดทุกไฟล์และไม่ทิ้งไฟล์ชั่วคราว
- **แบ่งไฟล์** (`split.rs`): เมื่ออยู่ในโหมดไม่เกินขนาดและติ๊ก "แบ่งไฟล์ถ้าบีบไม่ถึง" (PR #2 เปลี่ยนเป็นแบบนี้)
  1. บีบกลาง (Medium) รอบเดียว ถ้าไม่เกินเป้า ใช้ไฟล์นั้นเลยโดยไม่แบ่ง
  2. ถ้าเกิน ให้แบ่งไฟล์ Medium เป็น `ชื่อ_compressed_part1.pdf`, `_part2`, …
  3. ถ้ามีหน้าที่หน้าเดียวก็ใหญ่เกิน part ที่ Medium (เช่น สแกนความละเอียดสูง) บีบเพิ่มที่ 36 dpi:
     ถ้าไม่เกินเป้าใช้ทั้งไฟล์ ไม่อย่างนั้นแบ่งไฟล์ 36 dpi แทน
     ตัวนับรอบจะเปลี่ยนจาก 1/2 เป็น 2/3
- **วิธีแบ่ง** (lopdf):
  - ตัดหน้าโดยไม่บีบภาพซ้ำ จึงไม่เสียคุณภาพเพิ่มและเร็ว
  - เดาช่วงหน้าจากขนาดต่อหน้า (เล็งไว้ 97% ของเป้า) แล้วสร้างจริงและวัดขนาด
    ถ้าเกินก็ลดหน้า ถ้าเล็กกว่า 90% ก็เพิ่มหน้า (ไม่เกิน 2 ครั้ง)
  - ถ้าหน้าเดียวก็ยังเกิน จะเก็บไว้และติดธง `over`
  - ส่วนที่ทุก part ต้องมี (overhead) ประมาณจากขนาดฟอนต์ที่ฝังไว้ + 2 KB (`part_overhead`)
    ไม่ใช้ `shared_bytes` เพราะประเมินสูงเกินราว 9 เท่า
  - ลบสิ่งที่อ้างถึงหน้าที่ถูกตัดออก: Outlines, PageLabels, OpenAction, StructTreeRoot,
    MarkInfo, PageMode และลิงก์ที่ชี้ไปหน้าที่ไม่อยู่ในไฟล์นั้น
  - คัดลอกค่าที่หน้าสืบทอดมาลงในหน้าเอง (Resources, MediaBox, CropBox, Rotate)
  - ถ้ายกเลิกหรือเกิด error จะไม่เหลือไฟล์ part ที่ไม่ครบชุด
- **ประเมินจำนวนไฟล์**: `estimate_file` คืน `splitEstimated`, `splitOverhead` และ `splitBiggestPage`
  (ค่าหลังบีบ Medium)
  - หน้าแอปคิดจำนวนไฟล์เองใน `splitPlan` จึงไม่ต้องประเมินใหม่เมื่อแก้ตัวเลข MB
  - สูตร: `parts ≈ ceil((ขนาด − overhead) / (เป้า × 0.95 − overhead))` และไม่เกินจำนวนหน้า
- **หน้าแอป**:
  - ระหว่างประเมิน: `แบ่ง ~N ไฟล์ ✂`
  - ระหว่างบีบ: `กำลังแบ่ง…`
  - เสร็จแล้ว: `N ไฟล์ ✓` หรือ `N ไฟล์ ⚠` ถ้ามี part ที่เกินขนาด
    ชี้เมาส์เห็นช่วงหน้าและขนาดของแต่ละไฟล์ คลิกแล้วเปิดโฟลเดอร์

### Ghostscript ในตัวสำหรับ Windows x64 และ x86 (PR #2)

- `scripts/fetch-ghostscript-windows.py x64|x86`:
  - ดาวน์โหลด Ghostscript 10.08.1 จาก GitHub releases ของ Artifex แล้วตรวจ SHA-512
  - วางไว้ที่ `src-tauri/binaries/gs-<arch>/` ซึ่งไม่ commit เข้า git
  - ในโฟลเดอร์มี: ไฟล์ exe และ DLL ของ gs, Visual C++ runtime ที่ gs ต้องใช้
    (ดึงจาก redistributable ที่มาในตัวติดตั้งของ gs เอง),
    `COPYING` และโน้ตลิงก์ซอร์สโค้ดตามเงื่อนไข AGPL
- `src-tauri/tauri.windows-<arch>.conf.json` ใส่โฟลเดอร์นั้นลงในตัวติดตั้งเป็น `gs\`
- ลองบน PC จริงแล้ว ใช้งานได้ ตัวติดตั้งและ zip ใหญ่ราว 14–16 MB

### ขั้นที่ 4: หน้าตั้งค่า

ค่าทั้งหมดเก็บใน localStorage ของหน้าแอป และส่งไปกับทุกคำสั่ง (ฝั่ง Rust ไม่เก็บค่าเอง
ยกเว้นที่อยู่ Ghostscript ที่เลือกเอง ซึ่งหน้าแอปส่งให้ใหม่ทุกครั้งที่เปิด)

- **คุณภาพแบบกำหนดเอง**: ตัวเลือก "กำหนดเอง" ในแถบล่าง ใช้ DPI (36–600) และคุณภาพ JPEG (10–100) จากหน้าตั้งค่า
  - `Mode::Custom` → `Settings::custom`: ภาพขาวดำใช้ 2 เท่าของ DPI ภาพ แต่อยู่ระหว่าง 300–600
- **คุณภาพของไฟล์ที่แบ่ง**: เลือกบีบน้อย/กลาง/มาก (`Mode::Target { split_level }`, ค่าเดิม Medium)
  - ใช้ทั้งตอนบีบ (`compress_to_target_or_split`) และตอนประเมิน (`estimate_split`)
- **ช่องติ๊ก "แบ่งไฟล์"**: มีทั้งในแถบล่างและในหน้าตั้งค่า (ค่าเดียวกัน)
- **บีบพร้อมกัน**: 1–8 ไฟล์ ค่าเดิมครึ่งหนึ่งของจำนวนคอร์ (ไม่เกิน 4) มีผลกับไฟล์ที่เข้าคิวหลังจากเปลี่ยน
- **ที่บันทึกไฟล์**: ข้างไฟล์ต้นฉบับ หรือโฟลเดอร์ที่เลือก (สร้างให้ถ้ายังไม่มี) และคำต่อท้ายชื่อ (ค่าเดิม `_compressed`)
  - ตัดอักขระที่ใช้ในชื่อไฟล์ไม่ได้ออก (`clean_suffix`)
  - ถ้าบันทึกข้างต้นฉบับ ต้องมีคำต่อท้าย (ปุ่มเริ่มจะกดไม่ได้) และไม่มีทางเขียนทับต้นฉบับ (`same_file`)
  - ชื่อที่กำลังเขียนอยู่ถูกจองไว้ (`Writing` ใน `lib.rs`) ไฟล์ชื่อเดียวกันจากคนละโฟลเดอร์
    ที่บีบพร้อมกันลงโฟลเดอร์เดียวจึงได้ `x_compressed.pdf` กับ `x_compressed (2).pdf`
- **Ghostscript**: แสดงที่อยู่และเวอร์ชัน (`gs --version`), เลือกไฟล์เองได้ และกลับไปใช้ตัวที่หาเจอเองได้
  - ไฟล์ที่ไม่ตอบเวอร์ชันกลับมาจะไม่ถูกรับ
  - แถบเตือน "ไม่พบ Ghostscript" มีลิงก์ไปเลือกเอง
- **ปุ่มเริ่ม**: ชี้เมาส์บอกเหตุผลที่กดไม่ได้

### ขั้นที่ 5: กรณีพิเศษ

- **ฟอร์มในไฟล์ที่ถูกแบ่ง**: แต่ละส่วนเก็บเฉพาะฟิลด์ที่มี widget อยู่บนหน้าของตัวเอง (`prune_form_fields` ใน `split.rs`)
  - ฟิลด์ที่มีลูกหลายหน้าจะเหลือเฉพาะลูกที่อยู่ในส่วนนั้น ถ้าไม่เหลือฟิลด์เลยก็ลบ `/AcroForm` ทิ้ง
- **แบ่งตามจำนวนหน้า**: เคยทำไว้ (ไฟล์ละไม่เกิน N หน้า ทุกโหมด) แล้วเอาออกตามที่ผู้ใช้ขอ
  การแบ่งไฟล์มีแบบเดียว คือแบ่งตามขนาดหลังบีบ ในโหมดไม่เกินขนาดที่กำหนด ไม่จำกัดจำนวนหน้า
  - ระหว่างแบ่ง `Progress.splitting` เป็น true (หน้าแอปแสดง "กำลังแบ่ง…")
- **ไฟล์ที่มีรหัสผ่าน**: แถวขึ้น 🔒 ให้คลิกใส่รหัสผ่าน แล้วประเมินและบีบด้วยรหัสนั้น
  - รหัสอยู่ในหน่วยความจำของแถวเท่านั้น ไม่เก็บลง localStorage
  - `engine::unlock`: Ghostscript เขียนสำเนาที่ไม่มีรหัสไว้ในโฟลเดอร์ชั่วคราว (ไม่ลด DPI, JPEG ผ่านตรง, ภาพอื่น Flate)
    แล้วทุกขั้นอ่านจากสำเนานั้น ลบทิ้งเมื่อเสร็จ ไฟล์ที่ได้จึงไม่มีรหัสผ่าน
  - ไม่ใช้ lopdf ถอดรหัส เพราะอ่าน object stream ของไฟล์ที่เข้ารหัสไม่ได้ (โหลดได้แค่ 1 object)
  - รหัสผิดได้ `Error::WrongPassword`
  - ข้อเสีย: ใช้ Ghostscript เพิ่มอีก 1 รอบทั้งตอนประเมินและตอนบีบ
- **ไฟล์เสียหรือไม่ใช่ PDF**:
  - ไม่มี `%PDF-` ใน 1024 ไบต์แรก (ไฟล์ว่าง, zip ที่ตั้งชื่อ .pdf) → `Error::NotPdf` โดยไม่เรียก Ghostscript
  - gs อ่านไม่ได้เลย ("Couldn't initialise file", ไม่มีหน้าไหนผ่าน, หรือเขียนไฟล์ว่าง) → `Error::Damaged`
  - gs ซ่อมไฟล์ได้ ("This file had errors that were repaired or ignored") → ผลลัพธ์มี `repaired: true`
    หน้าแอปขึ้น ⚠ และบอกให้เปิดดูว่าเนื้อหาครบ
- **ไอคอนแอป**: รูปต้นฉบับอยู่ที่ `src-tauri/icons/source/squeeza-icon.png` (ตัดพื้นขาวรอบนอกเป็นโปร่งใสแล้ว)
  - สร้างไอคอนทุกขนาดด้วย `npm run tauri icon src-tauri/icons/source/squeeza-icon.png`
    แล้วลบโฟลเดอร์ `android` กับ `ios` ที่ได้มาด้วย
- ทดลองในแอปแล้ว: ไฟล์ zip ปลอม, ไฟล์เสีย และไฟล์ติดรหัส (ขึ้นช่องใส่รหัส)
  - ยังไม่ได้ลองใส่รหัสผ่านจริงในแอป (ทดสอบแค่ใน `unlock.rs`)

### ขั้นที่ 6: ตัวแจกแบบ portable

- `scripts/build-portable.ps1 [-Arch x64|x86]`: build เฉพาะโปรแกรม (`tauri build --no-bundle`)
  แล้วจัดโฟลเดอร์ `dist/Squeeza-<version>-<arch>-portable/` พร้อม zip (`dist/` ไม่ commit)
  - ในโฟลเดอร์: `Squeeza.exe`, `gs\` (Ghostscript + Visual C++ runtime), `LICENSE.txt`, `README.txt` (อังกฤษ/ไทย)
  - ต้องมี `src-tauri/binaries/gs-<arch>/` ก่อน
- `fetch-ghostscript-windows.py x64 --from-installed`: ไม่ต้องใช้ 7z และไม่ดาวน์โหลด
  คัดลอกจาก Ghostscript 10.08.1 ที่ติดตั้งในเครื่อง (ตรวจเวอร์ชันให้) และ runtime DLL จาก `System32`/`SysWOW64`
- ลองแล้ว (x64): แตก zip ไปไว้ในโฟลเดอร์ชื่อไทย เปิดแอปได้ หน้าตั้งค่าแสดง Ghostscript จาก `gs\` ข้าง exe
  ประเมินและบีบไฟล์ได้ zip ใหญ่ 15.9 MB
  - ยังไม่ได้ลองบนเครื่องที่ไม่มี Ghostscript และ Visual C++ runtime ติดตั้งอยู่
- x86 (32-bit): `rustup target add i686-pc-windows-msvc` แล้ว `pwsh scripts/build-portable.ps1 -Arch x86`
  - Ghostscript 32-bit ได้จาก `fetch-ghostscript-windows.py x86` (ติดตั้ง 7-Zip ด้วย `winget install 7zip.7zip`
    แล้วใส่ `C:\Program Files\7-Zip` ใน PATH)
  - redistributable 32-bit ที่มากับ gs มี Windows Update package (KB2999226, UCRT ของ Windows เก่า) ไฟล์นับหมื่น
    script จึงข้าม cab ที่มี `WSUSSCAN.cab` ไม่แตกต่อ (ก่อนแก้ แตกวนไปเรื่อยๆ ไม่จบ)
  - ลองแล้ว: exe เป็น 32-bit จริง ใช้ `gs\` ของตัวเอง บีบไฟล์ได้ zip ใหญ่ 15.1 MB
  - ปุ่มเลือก Ghostscript เองเปลี่ยนข้อความเป็น `gswin64c.exe / gswin32c.exe`
- ค่าตั้งของแอปยังเก็บใน `%LOCALAPPDATA%\com.ekumania.squeeza` ไม่ได้อยู่ข้าง exe
- เพื่อนลองตัว x86 บนเครื่องที่ไม่มี Ghostscript ติดตั้ง ใช้ได้ดี (หลังออก 1.0.0)

### เวอร์ชัน 1.1.0: ภาษาอังกฤษ/ไทย

- ภาษาอังกฤษเป็นค่าเริ่มต้น ปุ่ม EN / TH อยู่ซ้ายของปุ่มตั้งค่า กดสลับได้ทันที ไม่ต้องเปิดแอปใหม่
  - จำภาษาที่เลือกไว้ใน `localStorage` (key `lang`) และตั้ง `<html lang>` ตาม
- ข้อความทั้งหมดอยู่ใน `src/lib/i18n.ts`: ตาราง `en` กับ `th` (TypeScript บังคับให้ key ตรงกัน)
  - ข้อความที่มีตัวเลขเป็นฟังก์ชัน เช่น `files(n)` ภาษาอังกฤษแยกเอกพจน์/พหูพจน์
  - เพิ่มข้อความใหม่ในหน้าแอป ต้องเพิ่มทั้งสองตาราง ไม่อย่างนั้น `npm run check` ไม่ผ่าน
- ลองแล้ว (x64 portable): เปิดครั้งแรกเป็นอังกฤษ สลับเป็นไทยแล้วปิดเปิดใหม่ยังเป็นไทย
  สลับตอนมีไฟล์ในรายการแล้วข้อความเปลี่ยนตาม หน้าตั้งค่าเปลี่ยนทั้งหน้า
- ข้อความ error จาก Ghostscript (`detail`) ยังเป็นภาษาอังกฤษตามที่ Ghostscript ส่งมา

### เวอร์ชัน 1.1.1: ไฟล์ที่เล็กกว่าขนาดที่ตั้ง ในโหมดแบ่งไฟล์

- ปัญหา: โหมด "ไม่เกินขนาด" + ติ๊ก "แบ่งไฟล์ถ้าบีบไม่ถึง" ไฟล์ที่เล็กกว่าขนาดที่ตั้งอยู่แล้วไม่ถูกบีบ ขึ้นว่า "เล็กพออยู่แล้ว"
- แก้แล้ว: เมื่อเปิดแบ่งไฟล์ ไฟล์ที่ไม่เกินขนาดอยู่แล้วจะถูกบีบ 1 รอบที่ "คุณภาพของไฟล์ที่แบ่ง" (ค่าเริ่มต้นบีบกลาง) และไม่แบ่ง
  - ถ้าบีบแล้วไม่เล็กลง เก็บไฟล์เดิม (`KeptOriginal` "บีบเพิ่มไม่ได้")
  - engine: `split::compress_to_target_or_split`; หน้าแอป: `smallSplit` / `worthIt` ใช้ `splitEstimated` แสดงขนาดที่คาดไว้และติ๊กไฟล์ให้เอง
- ถ้า**ไม่**ติ๊กแบ่งไฟล์ ยังเหมือนเดิม: ไฟล์ที่เล็กกว่าขนาดอยู่แล้วไม่บีบ ("เล็กพออยู่แล้ว")
- เทสต์ใหม่ 2 ตัวใน `split.rs` รวมเป็น 53 ผ่าน ข้าม 1; ลองในแอปแล้ว (เป้า 12 MB: ไฟล์ 4.7 MB และ 653 KB ถูกบีบเหลือ 28 KB และ 61 KB ไม่มีไฟล์ part)

### แจกบน GitHub Releases

| เวอร์ชัน | commit | สิ่งที่มี |
|---|---|---|
| 1.0.0 | `b95df22` | ตัวแรกที่แจก (ส่ง zip ให้เพื่อนโดยตรง ไม่ได้ขึ้น Releases) |
| 1.1.0 | `dabc48f` (tag `v1.1.0`) | ภาษาอังกฤษ/ไทย, Release แรกบน GitHub |
| 1.1.1 | (ยังไม่ติด tag / ยังไม่ขึ้น Release) | บีบไฟล์ที่เล็กกว่าขนาดที่ตั้งในโหมดแบ่งไฟล์ |

- repo `ekumania/Squeeza` เปลี่ยนเป็น **public** แล้ว ใครก็โหลดได้ไม่ต้องล็อกอิน
  GitHub แนบ Source code (zip/tar.gz) ให้เองทุก Release ตรงตามเงื่อนไข AGPL
- ลิงก์ที่ชี้ตัวล่าสุดเสมอ: <https://github.com/ekumania/Squeeza/releases/latest> (README ใช้ลิงก์นี้)
- วิธีออกเวอร์ชันใหม่ (ตอนนี้ทำมือ):
  1. แก้เลขเวอร์ชันใน `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` ให้ตรงกัน
  2. `pwsh scripts/build-portable.ps1` และ `-Arch x86`
  3. commit, push แล้ว `git tag -a vX.Y.Z -m "Squeeza X.Y.Z"` และ `git push origin refs/tags/vX.Y.Z`
  4. `gh release create vX.Y.Z dist\Squeeza-X.Y.Z-x64-portable.zip dist\Squeeza-X.Y.Z-x86-portable.zip --title "Squeeza X.Y.Z" --notes-file <ไฟล์> --verify-tag`

## ต้องทำต่อ

### แอปบน macOS (งานถัดไป)

ตอนนี้โค้ดเตรียมไว้บางส่วนแล้ว แต่ยังไม่เคย build หรือเปิดบน Mac จริงเลย

มีอยู่แล้ว:
- `engine::ghostscript::locate` หา `gs` ที่ `/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin` และ `PATH`
- `engine::paths` ใช้ path ตรงๆ บน macOS (ปัญหาชื่อไฟล์ภาษาไทยมีแค่บน Windows)
- ปุ่มเลือก Ghostscript เองในหน้าตั้งค่า แสดง `gs` แทน `gswin64c.exe` เมื่อไม่ใช่ Windows

ต้องทำ:
- [ ] **หาเครื่อง build**: Tauri build ตัว macOS จาก Windows ไม่ได้ ต้องใช้ Mac หรือ GitHub Actions (runner `macos-latest`)
- [ ] **ลอง dev บน Mac ก่อน**: `brew install ghostscript` แล้ว `npm run tauri dev` ดูว่าทุกอย่างทำงาน
  - `cargo test --lib` บน Mac (ตอนนี้วัดแค่บน Windows และ Linux)
- [ ] **Ghostscript ในตัว**: Artifex ไม่มีตัวสำเร็จรูปสำหรับ macOS ทางเลือก:
  - ก. ให้ผู้ใช้ติดตั้งเองด้วย Homebrew (ง่ายสุด แต่ผู้ใช้ทั่วไปทำยาก)
  - ข. build Ghostscript จาก source แล้วใส่ไว้ใน `Squeeza.app/Contents/Resources/gs/` (แบบเดียวกับ `gs\` บน Windows)
    ต้องเป็น universal (Apple Silicon + Intel) และไม่พึ่ง library ของ Homebrew
  - แนะนำ ข. เพื่อให้เหมือนตัว Windows คือโหลดแล้วใช้ได้เลย
  - แล้วเพิ่มที่หาใน `locate`: โฟลเดอร์ `Resources/gs` ใน .app ก่อนที่อื่น
- [ ] **แพ็กเป็น .dmg**: `npm run tauri build -- --target universal-apple-darwin` (ได้ .app และ .dmg)
  - ตั้ง `bundle.macOS` ใน `tauri.conf.json` (minimumSystemVersion, ใส่ gs เป็น resource)
  - ไอคอน `icons/icon.icns` มีแล้วจากชุดที่ gen ไว้ ต้องเช็กว่าดูดีบน Dock
- [ ] **Gatekeeper**: แอปที่ไม่ได้ sign + notarize ถูก macOS บล็อก เปิดตรงๆ ไม่ได้
  - sign ต้องมี Apple Developer Program (99 USD/ปี)
  - ถ้ายังไม่ sign: ผู้ใช้ต้องคลิกขวา → Open หรือ System Settings → Privacy & Security → Open Anyway
    ต้องเขียนวิธีนี้ไว้ใน README และหน้า Release
- [ ] **สิ่งที่ต้องลองบน Mac โดยเฉพาะ**:
  - ลากไฟล์และโฟลเดอร์มาวาง, `revealItemInDir` เปิด Finder ถูกที่
  - ชื่อไฟล์ภาษาไทย (macOS เก็บชื่อไฟล์แบบ Unicode NFD อาจทำให้ชื่อไฟล์ที่บีบแล้วหรือการเทียบชื่อเพี้ยน)
  - ไฟล์ติดรหัสผ่าน, ไฟล์เสีย, แบ่งไฟล์, ยกเลิกกลางคัน (ฆ่า process ของ gs บน Unix)
  - หน้าตาแอป: ฟอนต์ไทย, ปุ่ม EN / TH, ขนาดหน้าต่าง, Dark mode
  - ที่เก็บค่าตั้ง (`~/Library/Application Support/com.ekumania.squeeza`)
- [ ] **แนบ .dmg ใน Release** และแก้ README (ส่วน Install บน macOS) กับสถานะใน README

### การแจกจ่ายและ build

- [ ] **เซ็นไฟล์ (code signing)**: ไฟล์ .exe ยังไม่ได้เซ็น Windows จึงขึ้นเตือน SmartScreen
  - บน macOS ต้อง sign และ notarize ด้วย
- [ ] **CI บน GitHub Actions**: ยังไม่มีเลย
  - ควรรันเทสต์, clippy และ svelte-check ทุก PR
  - ควร build zip ของ Windows (และ .dmg ของ macOS) แนบใน GitHub Releases เองเมื่อสร้าง tag แทนการทำมือ
- [ ] **Windows ARM64**: ยังไม่มี build (Ghostscript ไม่มีตัว ARM64 อย่างเป็นทางการ)
  - เครื่อง ARM ใช้ตัว x64 หรือ x86 ผ่าน emulation ได้
- [ ] **อัปเดตอัตโนมัติ** (Tauri updater)
- [x] **เลขเวอร์ชัน**: ตอนนี้ 1.1.1 (1.0.0 คือตัวแรกที่แจก; ตั้งใน `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` ให้ตรงกัน)
  - ชื่อ zip เอามาจาก `tauri.conf.json` และหน้าตั้งค่าแสดงเวอร์ชันด้วย `getVersion()` จากที่เดียวกัน

### เก็บกวาดเล็กๆ

- [x] **README ล้าสมัย**: แก้แล้ว (สถานะ, รายการความสามารถ, วิธีติดตั้งบน Windows และลิงก์ดาวน์โหลดจาก Releases)
- [x] **คอมเมนต์ค้างใน `src/routes/+page.svelte`**: แก้แล้วในขั้นที่ 4
- [x] **เทสต์ ``every_part_fits_and_all_pages_are_kept`` ไม่ผ่านบน Windows**: เทสต์ส่งชื่อไฟล์ภาษาไทยให้ gs ตรงๆ
  แก้ให้ผ่าน ``paths::input`` เหมือนที่ engine ทำ (บน Linux ผ่านมาตลอด)
- [ ] **ความแม่นของการประเมินจำนวนไฟล์ที่แบ่ง**: ตอนนี้วัดแค่กับไฟล์ทดสอบที่สร้างขึ้น
  ควรลองกับ PDF จริงหลายๆ แบบ
