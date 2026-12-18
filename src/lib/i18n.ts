// Every piece of text the app shows, in English (the default) and Thai.
// The Thai table must have exactly the keys of the English one.

export type Lang = "en" | "th";

type Level = "low" | "medium" | "high";
type ErrorKind =
  | "ghostscriptNotFound"
  | "passwordProtected"
  | "wrongPassword"
  | "damaged"
  | "notPdf"
  | "cancelled"
  | "ghostscript"
  | "io";
type FileKind = "pdf" | "notPdf" | "unreadable";

const en = {
  /// Shown on the language button and read by screen readers.
  langButton: "Language: English. Switch to Thai",

  levels: { low: "Light", medium: "Medium", high: "Strong" } as Record<Level, string>,
  files: (n: number) => (n === 1 ? "1 file" : `${n} files`),

  // Why Start cannot be pressed
  noGs: "Ghostscript not found",
  targetTooSmall: "The target size must be at least 0.05 MB",
  customInvalid: "The custom settings are not valid (see Settings)",
  suffixNeeded: "Saving next to the originals needs a name suffix (see Settings)",

  // Estimates
  customInvalidShort: "Custom settings not valid",
  estimating: "Estimating…",
  pages: (n: number) => (n === 1 ? "1 page" : `${n} pages`),
  scanned: (n: number) => ` · ${n} scanned`,
  jbig2: "Black-and-white images in this file are already JBIG2-compressed, so there may be little to gain",
  sampled: "Estimated by compressing a sample of pages",
  alreadySmall: "Already small enough",
  alreadyUnder: (size: string) => `Already under the limit (${size}), so it is compressed but not split`,
  onePass: (level: string, size: string) => `${level} in one pass gives ~${size}`,
  strongest: (level: string, limit: string, size: string) =>
    `Some pages are still over ${limit} per file at ${level}, so the strongest settings are used: ~${size}`,
  fits: (limit: string) => `Under ${limit} ✓`,
  splitWhy: (how: string, limit: string) => `${how}, so it will be split into files of up to ${limit}`,
  splitInto: (n: number) => `Split into ~${n} files ✂`,
  smallest: (size: string) => `Smallest ~${size} ⚠`,
  littleGain: "Little to gain",

  // Split results
  page: (n: number) => `Page ${n}`,
  pageRange: (a: number, b: number) => `Pages ${a}–${b}`,
  partLine: (i: number, pages: string, size: string, over: boolean) =>
    `File ${i}: ${pages} · ${size}${over ? " ⚠ this page alone is over the limit" : ""}`,
  splitHeader: (limit: string) => `Split into files of up to ${limit}`,
  clickToShow: "Click to show in folder",
  repaired: "⚠ The original was partly damaged. Ghostscript repaired what it could: check that nothing is missing.",

  errors: {
    ghostscriptNotFound: "Ghostscript not found",
    passwordProtected: "Password protected",
    wrongPassword: "Wrong password",
    damaged: "Damaged, cannot be read",
    notPdf: "Not a PDF file",
    cancelled: "Cancelled",
    ghostscript: "Compression failed",
    io: "Cannot read or write the file",
  } as Record<ErrorKind, string>,
  kinds: { pdf: "Waiting for estimate", notPdf: "Not a PDF", unreadable: "Cannot open" } as Record<FileKind, string>,
  gsInvalid: (path: string) => `This file is not a working Ghostscript: ${path}`,

  // Main window
  settings: "Settings",
  bannerText: "Ghostscript was not found, so nothing can be compressed yet. Install it from ghostscript.com and reopen the app,",
  bannerOr: "or",
  bannerPick: "choose Ghostscript yourself",
  dropFirst: "Drop PDF files here",
  dropMore: "Drop more PDF files here",
  dropHint: "or click to choose files · many files and whole folders welcome",
  select: (name: string) => `Select ${name}`,
  queued: "Queued",
  password: "Password",
  passwordTitle: "Used only to open the file, never saved · the compressed file has no password",
  passwordFor: (name: string) => `Password for ${name}`,
  open: "Open",
  splitting: "Splitting…",
  pass: (n: number) => `Pass ${n}`,
  overTitle: (n: number, limit: string) =>
    `${n === 1 ? "1 file is" : `${n} files are`} over ${limit} because a single page is bigger than that\n`,
  missedTitle: (limit: string) => `Could not get under ${limit}; this is the smallest · click to show in folder`,
  showInFolder: "Show in folder",
  alreadySmallTitle: "The file is already under the target size, so it was not compressed",
  noGain: "No smaller",
  noGainTitle: "The result was not smaller than the original, so the original was kept",
  clickForPassword: "Click to enter the password",
  cancelFile: (name: string) => `Cancel ${name}`,
  removeFile: (name: string) => `Remove ${name}`,

  // Bottom bar
  compressing: (done: number, total: number) => `Compressing ${done}/${total} files`,
  saved: (size: string) => `saved ${size}`,
  expected: (size: string) => `could save ~${size}`,
  cancelAll: "Cancel all",
  clearList: "Clear list",
  levelLabel: "Compression level",
  optLow: "Light (best quality)",
  optMedium: "Medium",
  optHigh: "Strong (smallest file)",
  optCustom: (dpi: number, q: number) => `Custom (${dpi} dpi, JPEG ${q})`,
  optTarget: "No bigger than",
  targetLabel: "Target size (MB)",
  splitToggleTitle: (level: string) =>
    `Files still too big at the strongest settings are compressed at ${level} and split into files no bigger than this`,
  splitToggle: "Split if it won't fit",
  addToQueue: "Add to queue",
  start: "Compress",

  // Settings
  close: "Close",
  addingFiles: "Adding files",
  recursive: "Also look for PDFs in subfolders when a folder is dropped",
  customTitle: "Custom quality",
  customNote: 'Used when "Custom" is chosen in the bottom bar',
  imageRes: "Image resolution",
  jpegQuality: "JPEG quality",
  customExplain: (dpi: number, mono: number) =>
    `Images sharper than ${dpi} dpi are scaled down. Black-and-white images (such as scanned text) keep ${mono} dpi so they stay readable · presets: Light 300/90, Medium 150/75, Strong 72/60`,
  targetTitle: "No bigger than a set size",
  splitSetting: "Split into several files if still too big at the strongest settings",
  splitQuality: "Quality of split files",
  splitLow: "Light (best quality, more files)",
  splitMedium: "Medium",
  splitHigh: "Strong (fewer files)",
  saveTitle: "Where to save",
  sameFolder: "Same folder as the original",
  chosenFolder: "Chosen folder",
  choose: "Choose…",
  suffixLabel: "Name suffix",
  reset: "Default",
  resetTo: (n: number) => `Default (${n})`,
  suffixOk: (example: string) => `report.pdf → ${example} · never overwrites a file; a name already taken gets (2)`,
  suffixMissing: "Saving next to the originals needs a suffix, or the name would be the same as the original's",
  workTitle: "Performance",
  parallel: "Compress at once",
  filesUnit: "files",
  coresNote: (n: number | string) =>
    `This computer has ${n} cores · each file uses one; too many slows the computer down · applies to files queued from now on`,
  gsVersion: (v: string) => `Version ${v}`,
  gsUnusable: "Cannot run",
  gsChosen: "chosen by you",
  gsFound: "found automatically",
  pickGs: (name: string) => `Choose ${name}…`,
  useFound: "Use the one found automatically",
  about: (v: string) => `Squeeza ${v} · licensed under AGPL-3.0`,
};

export type Strings = typeof en;

const th: Strings = {
  langButton: "ภาษา: ไทย เปลี่ยนเป็นภาษาอังกฤษ",

  levels: { low: "บีบน้อย", medium: "บีบกลาง", high: "บีบมาก" },
  files: (n) => `${n} ไฟล์`,

  noGs: "ไม่พบ Ghostscript",
  targetTooSmall: "ขนาดเป้าหมายต้องอย่างน้อย 0.05 MB",
  customInvalid: "ค่าที่กำหนดเองไม่ถูกต้อง (ดูในหน้าตั้งค่า)",
  suffixNeeded: "ต้องมีคำต่อท้ายชื่อไฟล์ เมื่อบันทึกไว้ข้างไฟล์ต้นฉบับ (ดูในหน้าตั้งค่า)",

  customInvalidShort: "ค่าที่กำหนดเองไม่ถูกต้อง",
  estimating: "กำลังประเมิน…",
  pages: (n) => `${n} หน้า`,
  scanned: (n) => ` · สแกน ${n} หน้า`,
  jbig2: "ภาพขาวดำในไฟล์บีบแบบ JBIG2 มาแล้ว อาจลดได้น้อย",
  sampled: "ประมาณจากการบีบตัวอย่างบางหน้า",
  alreadySmall: "เล็กพออยู่แล้ว",
  alreadyUnder: (size) => `ไม่เกินขนาดอยู่แล้ว (${size}) จึงบีบอย่างเดียว ไม่แบ่ง`,
  onePass: (level, size) => `${level}รอบเดียวได้ ~${size}`,
  strongest: (level, limit, size) => `มีหน้าที่${level}แล้วยังใหญ่เกินไฟล์ละ ${limit} จึงบีบแรงสุด ได้ ~${size}`,
  fits: (limit) => `ไม่เกิน ${limit} ✓`,
  splitWhy: (how, limit) => `${how} จึงแบ่งเป็นไฟล์ละไม่เกิน ${limit}`,
  splitInto: (n) => `แบ่ง ~${n} ไฟล์ ✂`,
  smallest: (size) => `เล็กสุด ~${size} ⚠`,
  littleGain: "ลดได้น้อย",

  page: (n) => `หน้า ${n}`,
  pageRange: (a, b) => `หน้า ${a}–${b}`,
  partLine: (i, pages, size, over) => `ไฟล์ที่ ${i}: ${pages} · ${size}${over ? " ⚠ หน้าเดียวก็เกินขนาด" : ""}`,
  splitHeader: (limit) => `แบ่งเป็นไฟล์ละไม่เกิน ${limit}`,
  clickToShow: "คลิกเพื่อแสดงไฟล์ในโฟลเดอร์",
  repaired: "⚠ ไฟล์ต้นฉบับเสียบางส่วน Ghostscript ซ่อมเท่าที่ทำได้ ควรเปิดดูว่าเนื้อหาครบ",

  errors: {
    ghostscriptNotFound: "ไม่พบ Ghostscript",
    passwordProtected: "ไฟล์ติดรหัสผ่าน",
    wrongPassword: "รหัสผ่านไม่ถูกต้อง",
    damaged: "ไฟล์เสีย อ่านไม่ได้",
    notPdf: "ไม่ใช่ไฟล์ PDF",
    cancelled: "ยกเลิกแล้ว",
    ghostscript: "บีบไม่สำเร็จ",
    io: "อ่าน/เขียนไฟล์ไม่ได้",
  },
  kinds: { pdf: "รอประเมิน", notPdf: "ไม่ใช่ PDF", unreadable: "เปิดไฟล์ไม่ได้" },
  gsInvalid: (path) => `ไฟล์นี้ไม่ใช่ Ghostscript ที่ใช้งานได้: ${path}`,

  settings: "ตั้งค่า",
  bannerText: "ไม่พบ Ghostscript จึงยังบีบอัดไม่ได้ ติดตั้งจาก ghostscript.com แล้วเปิดแอปใหม่",
  bannerOr: "หรือ",
  bannerPick: "เลือกไฟล์ Ghostscript เอง",
  dropFirst: "ลากไฟล์ PDF มาวาง",
  dropMore: "ลากไฟล์ PDF มาเพิ่มได้",
  dropHint: "หรือคลิกเพื่อเลือกไฟล์ · วางได้หลายไฟล์และทั้งโฟลเดอร์",
  select: (name) => `เลือก ${name}`,
  queued: "รอคิว",
  password: "รหัสผ่าน",
  passwordTitle: "ใช้เปิดไฟล์เท่านั้น ไม่บันทึกไว้ · ไฟล์ที่บีบแล้วจะไม่มีรหัสผ่าน",
  passwordFor: (name) => `รหัสผ่านของ ${name}`,
  open: "เปิด",
  splitting: "กำลังแบ่ง…",
  pass: (n) => `รอบ ${n}`,
  overTitle: (n, limit) => `${n} ไฟล์เกิน ${limit} เพราะหน้าเดียวก็ใหญ่กว่านั้น\n`,
  missedTitle: (limit) => `บีบไม่ถึง ${limit} ได้เล็กสุดเท่านี้ · คลิกเพื่อแสดงไฟล์ในโฟลเดอร์`,
  showInFolder: "แสดงไฟล์ในโฟลเดอร์",
  alreadySmallTitle: "ไฟล์เล็กกว่าขนาดที่กำหนดอยู่แล้ว จึงไม่ได้บีบ",
  noGain: "บีบเพิ่มไม่ได้",
  noGainTitle: "ผลลัพธ์ไม่เล็กกว่าต้นฉบับ จึงเก็บไฟล์เดิมไว้",
  clickForPassword: "คลิกเพื่อใส่รหัสผ่าน",
  cancelFile: (name) => `ยกเลิก ${name}`,
  removeFile: (name) => `เอา ${name} ออก`,

  compressing: (done, total) => `กำลังบีบ ${done}/${total} ไฟล์`,
  saved: (size) => `ลดไป ${size}`,
  expected: (size) => `คาดว่าลดได้ ~${size}`,
  cancelAll: "ยกเลิกทั้งหมด",
  clearList: "ล้างรายการ",
  levelLabel: "ระดับการบีบอัด",
  optLow: "บีบน้อย (คุณภาพสูง)",
  optMedium: "บีบกลาง",
  optHigh: "บีบมาก (ไฟล์เล็กสุด)",
  optCustom: (dpi, q) => `กำหนดเอง (${dpi} dpi, JPEG ${q})`,
  optTarget: "ไม่เกินขนาดที่กำหนด",
  targetLabel: "ขนาดเป้าหมาย (MB)",
  splitToggleTitle: (level) => `ไฟล์ที่บีบแรงสุดแล้วยังเกินขนาด จะ${level}แล้วแบ่งเป็นหลายไฟล์ ไฟล์ละไม่เกินขนาดนี้`,
  splitToggle: "แบ่งไฟล์ถ้าบีบไม่ถึง",
  addToQueue: "เพิ่มเข้าคิว",
  start: "เริ่มบีบอัด",

  close: "ปิด",
  addingFiles: "การเพิ่มไฟล์",
  recursive: "ค้นหา PDF ในโฟลเดอร์ย่อยด้วย เมื่อวางโฟลเดอร์",
  customTitle: "คุณภาพแบบกำหนดเอง",
  customNote: 'ใช้เมื่อเลือก "กำหนดเอง" ที่แถบล่าง',
  imageRes: "ความละเอียดภาพ",
  jpegQuality: "คุณภาพ JPEG",
  customExplain: (dpi, mono) =>
    `ภาพที่ละเอียดเกิน ${dpi} dpi จะถูกลดลงมา ส่วนภาพขาวดำ (เช่น สแกนตัวหนังสือ) ใช้ ${mono} dpi เพื่อให้ยังอ่านออก · ค่าในระดับสำเร็จรูป: บีบน้อย 300/90, บีบกลาง 150/75, บีบมาก 72/60`,
  targetTitle: "ไม่เกินขนาดที่กำหนด",
  splitSetting: "แบ่งเป็นหลายไฟล์ ถ้าบีบแรงสุดแล้วยังเกินขนาด",
  splitQuality: "คุณภาพของไฟล์ที่แบ่ง",
  splitLow: "บีบน้อย (คุณภาพสูง, ได้หลายไฟล์)",
  splitMedium: "บีบกลาง",
  splitHigh: "บีบมาก (ได้ไฟล์น้อยลง)",
  saveTitle: "ที่บันทึกไฟล์",
  sameFolder: "โฟลเดอร์เดียวกับไฟล์ต้นฉบับ",
  chosenFolder: "โฟลเดอร์ที่เลือก",
  choose: "เลือก…",
  suffixLabel: "คำต่อท้ายชื่อไฟล์",
  reset: "ค่าเดิม",
  resetTo: (n) => `ค่าเดิม (${n})`,
  suffixOk: (example) => `report.pdf → ${example} · ไม่เขียนทับไฟล์ที่มีอยู่ ถ้าชื่อซ้ำจะเติม (2)`,
  suffixMissing: "ถ้าบันทึกไว้ข้างไฟล์ต้นฉบับ ต้องมีคำต่อท้าย ไม่อย่างนั้นชื่อจะซ้ำกับต้นฉบับ",
  workTitle: "การทำงาน",
  parallel: "บีบพร้อมกัน",
  filesUnit: "ไฟล์",
  coresNote: (n) => `เครื่องนี้มี ${n} คอร์ · ไฟล์ละ 1 คอร์ ใส่มากเกินไปเครื่องจะช้าลง · มีผลกับไฟล์ที่เข้าคิวหลังจากนี้`,
  gsVersion: (v) => `เวอร์ชัน ${v}`,
  gsUnusable: "เปิดใช้ไม่ได้",
  gsChosen: "เลือกเอง",
  gsFound: "หาเจอเอง",
  pickGs: (name) => `เลือกไฟล์ ${name} เอง…`,
  useFound: "ใช้ตัวที่หาเจอเอง",
  about: (v) => `Squeeza ${v} · สัญญาอนุญาต AGPL-3.0`,
};

export const strings: Record<Lang, Strings> = { en, th };
