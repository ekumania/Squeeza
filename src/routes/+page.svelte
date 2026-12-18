<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import { revealItemInDir } from "@tauri-apps/plugin-opener";

  type FileKind = "pdf" | "notPdf" | "unreadable";
  type FileEntry = { path: string; name: string; size: number; kind: FileKind };
  type Level = "low" | "medium" | "high";
  /// What the footer picker offers: a preset, the user's own settings, or "no bigger than N MB".
  type Choice = Level | "custom" | "target";
  type Mode =
    | { kind: "level"; level: Level }
    | { kind: "custom"; imageDpi: number; jpegQuality: number }
    | { kind: "target"; bytes: number; split: boolean; splitLevel: Level };
  /// Where compressed files go: `folder` null means next to each original.
  type Output = { folder: string | null; suffix: string };
  type GsInfo = { path: string; version: string | null; chosen: boolean };
  type Part = { output: string; size: number; pages: [number, number]; over: boolean };
  /// `repaired`: the original was damaged and Ghostscript repaired or skipped
  /// what it could not read, so something may be missing.
  type Outcome =
    | { kind: "compressed"; output: string; original: number; compressed: number; repaired: boolean }
    | { kind: "keptOriginal"; original: number; attempted: number }
    | { kind: "alreadySmall"; original: number; target: number }
    | { kind: "targetMissed"; output: string; original: number; compressed: number; target: number; repaired: boolean }
    | {
        kind: "split";
        parts: Part[];
        original: number;
        target: number | null;
        pagesPerPart: number | null;
        repaired: boolean;
      };
  type EngineError = {
    kind:
      | "ghostscriptNotFound"
      | "passwordProtected"
      | "wrongPassword"
      | "damaged"
      | "notPdf"
      | "cancelled"
      | "ghostscript"
      | "io";
    detail?: string;
  };
  type Job =
    | { state: "idle" }
    | { state: "queued"; mode: Mode; output: Output; pagesPerPart: number | null }
    | { state: "running"; page: number; total: number | null; pass: number; passes: number; splitting: boolean }
    | { state: "done"; outcome: Outcome }
    | { state: "failed"; error: EngineError };
  type Estimate = {
    original: number;
    estimated: number;
    exact: boolean;
    pages: number | null;
    scannedPages: number | null;
    jbig2: boolean;
    /// Set when estimated in target mode with splitting (see `splitPlan`).
    splitEstimated: number | null;
    splitOverhead: number | null;
    splitBiggestPage: number | null;
  };
  /// `key` names the settings the estimate is for (see `estKey`).
  type Est =
    | { state: "pending"; key: string }
    | { state: "done"; key: string; value: Estimate }
    | { state: "failed"; key: string; error: EngineError };
  /// `touched`: the user ticked or unticked the file, so estimates no longer change that.
  /// `password`: what the user typed to open a protected file; kept in memory only.
  type Row = FileEntry & { selected: boolean; touched: boolean; job: Job; est: Est | null; password?: string };

  const MB = 1024 * 1024;
  /// Estimates running at once; each is a Ghostscript process.
  const ESTIMATE_PARALLEL = 2;
  /// Below this saving a file is unticked by default.
  const LITTLE_GAIN = 0.05;
  /// Files compressed at once, unless changed in Settings. Ghostscript uses one
  /// core per file; half the cores leaves room for the rest of the machine.
  const DEFAULT_WORKERS = Math.min(4, Math.max(1, Math.floor((navigator.hardwareConcurrency || 2) / 2)));
  const MAX_WORKERS = 8;
  const DEFAULT_SUFFIX = "_compressed";
  const levelName: Record<Level, string> = { low: "บีบน้อย", medium: "บีบกลาง", high: "บีบมาก" };
  const isWindows = navigator.userAgent.includes("Windows");

  /// A number setting from localStorage, or `fallback` when missing or not a number.
  function stored(key: string, fallback: number): number {
    const v = Number(localStorage.getItem(key));
    return localStorage.getItem(key) !== null && Number.isFinite(v) ? v : fallback;
  }

  let rows = $state<Row[]>([]);
  let hovering = $state(false);
  let showSettings = $state(false);
  let recursive = $state(localStorage.getItem("recursive") === "true");
  let choice = $state<Choice>((localStorage.getItem("choice") as Choice) ?? "medium");
  let targetMb = $state(Number(localStorage.getItem("targetMb")) || 5);
  /// Target mode: cut files that cannot get small enough into parts, compressed at `splitLevel`.
  let split = $state(localStorage.getItem("split") === "true");
  let splitLevel = $state<Level>((localStorage.getItem("splitLevel") as Level) ?? "medium");
  /// The "custom" choice: image DPI and JPEG quality set in Settings.
  let customDpi = $state(stored("customDpi", 150));
  let customQuality = $state(stored("customQuality", 75));
  /// Output folder ("" = next to each original) and the suffix added to names.
  let outputFolder = $state(localStorage.getItem("outputFolder") ?? "");
  let suffix = $state(localStorage.getItem("suffix") ?? DEFAULT_SUFFIX);
  /// How many files are compressed at once.
  let workers = $state(stored("workers", DEFAULT_WORKERS));
  /// Cut every result into files of at most `pagesPerPart` pages.
  let pageLimit = $state(localStorage.getItem("pageLimit") === "true");
  let pagesPerPart = $state(stored("pagesPerPart", 50));
  /// The row asking for a password right now, and what is typed so far.
  let askingPassword = $state<string | null>(null);
  let passwordInput = $state("");
  /// Ghostscript picked by hand ("" = the one Squeeza finds by itself).
  let gsChosen = $state(localStorage.getItem("gsChosen") ?? "");
  let gsError = $state<string | null>(null);
  /// Workers taking files off the queue right now.
  let active = 0;
  /// Files queued since the queue was last empty, for the "X/Y" in the footer.
  let batch = $state<string[]>([]);
  let gs = $state<GsInfo | null | undefined>(undefined);
  const gsPath = $derived(gs === undefined ? undefined : (gs?.path ?? null));

  $effect(() => localStorage.setItem("recursive", String(recursive)));
  $effect(() => localStorage.setItem("choice", choice));
  $effect(() => localStorage.setItem("targetMb", String(targetMb)));
  $effect(() => localStorage.setItem("split", String(split)));
  $effect(() => localStorage.setItem("splitLevel", splitLevel));
  $effect(() => localStorage.setItem("customDpi", String(customDpi)));
  $effect(() => localStorage.setItem("customQuality", String(customQuality)));
  $effect(() => localStorage.setItem("outputFolder", outputFolder));
  $effect(() => localStorage.setItem("suffix", suffix));
  $effect(() => localStorage.setItem("workers", String(workers)));
  $effect(() => localStorage.setItem("pageLimit", String(pageLimit)));
  $effect(() => localStorage.setItem("pagesPerPart", String(pagesPerPart)));
  $effect(() => localStorage.setItem("gsChosen", gsChosen));

  const targetValid = $derived(Number.isFinite(targetMb) && targetMb >= 0.05);
  const customValid = $derived(
    Number.isInteger(customDpi) && customDpi >= 36 && customDpi <= 600 &&
      Number.isInteger(customQuality) && customQuality >= 10 && customQuality <= 100,
  );
  const workersValid = $derived(Number.isInteger(workers) && workers >= 1 && workers <= MAX_WORKERS);
  const pagesValid = $derived(Number.isInteger(pagesPerPart) && pagesPerPart >= 1 && pagesPerPart <= 100000);
  /// The page limit as the engine gets it: null for none.
  const pageCap = $derived(pageLimit && pagesValid ? pagesPerPart : null);
  /// The suffix as the engine will use it (`clean_suffix` in Rust).
  const cleanSuffix = $derived(suffix.replace(/[\/\\:*?"<>|\u0000-\u001f]/g, "").replace(/[. ]+$/, ""));
  /// Without a folder of its own, an empty suffix would only give "name (2).pdf" next to the original.
  const outputValid = $derived(outputFolder !== "" || cleanSuffix !== "");
  const output = $derived<Output>({ folder: outputFolder || null, suffix: cleanSuffix });
  /// Whatever blocks Start besides an empty list, as a reason to show.
  const blocker = $derived(
    !gsPath
      ? "ไม่พบ Ghostscript"
      : choice === "target" && !targetValid
        ? "ขนาดเป้าหมายต้องอย่างน้อย 0.05 MB"
        : choice === "custom" && !customValid
          ? "ค่าที่กำหนดเองไม่ถูกต้อง (ดูในหน้าตั้งค่า)"
          : !outputValid
            ? "ต้องมีคำต่อท้ายชื่อไฟล์ เมื่อบันทึกไว้ข้างไฟล์ต้นฉบับ (ดูในหน้าตั้งค่า)"
            : pageLimit && !pagesValid
              ? "จำนวนหน้าต่อไฟล์ไม่ถูกต้อง (ดูในหน้าตั้งค่า)"
              : null,
  );
  const mode = $derived<Mode>(
    choice === "target"
      ? { kind: "target", bytes: Math.round(targetMb * MB), split, splitLevel }
      : choice === "custom"
        ? { kind: "custom", imageDpi: customDpi, jpegQuality: customQuality }
        : { kind: "level", level: choice },
  );

  /// Estimates depend on the preset or custom values; in target mode on the
  /// strongest settings only (and the split level, with splitting on), so
  /// changing the target size does not start new estimates.
  const estKey = $derived(
    mode.kind === "target"
      ? mode.split ? `target-split-${mode.splitLevel}` : "target"
      : mode.kind === "custom"
        ? `custom-${mode.imageDpi}-${mode.jpegQuality}`
        : mode.level,
  );

  /// What target mode with splitting will do with this file, as the engine does
  /// it (`estimate::parts` in Rust): compress once at the split level, and split
  /// that if it is still too big. Only if some page would not fit in a part at
  /// that level, the strongest settings (36 dpi) instead. `medium` says the
  /// split level was used; `parts` is 1 when the file fits whole.
  function splitPlan(v: Estimate, target: number): { parts: number; size: number; medium: boolean } | null {
    if (v.splitEstimated === null || v.splitOverhead === null) return null;
    const overhead = v.splitOverhead;
    if (v.splitEstimated <= target) return { parts: 1, size: v.splitEstimated, medium: true };
    const medium = v.splitBiggestPage !== null && v.splitBiggestPage + overhead <= target * 0.97;
    const size = medium ? v.splitEstimated : v.estimated;
    if (size <= target) return { parts: 1, size, medium };
    const perPart = Math.floor(target * 0.95) - overhead;
    if (perPart <= 0) return null;
    const count = Math.max(2, Math.ceil(Math.max(0, size - overhead) / perPart));
    return { parts: v.pages ? Math.min(count, v.pages) : count, size, medium };
  }

  let estimating = 0;

  /// Starts estimates for files that lack one for the current settings, a few at a time.
  /// Waits while files are being compressed, so the two do not compete for the CPU.
  function pump() {
    if (running) return;
    while (estimating < ESTIMATE_PARALLEL) {
      const key = estKey;
      const row = rows.find((r) => r.kind === "pdf" && r.job.state === "idle" && r.est?.key !== key);
      if (!row) return;
      const path = row.path;
      row.est = { state: "pending", key };
      estimating++;
      invoke<Estimate>("estimate_file", { path, mode, password: row.password ?? null })
        .then((value) => settle(path, key, { state: "done", key, value }))
        .catch((e: EngineError) => settle(path, key, e.kind === "cancelled" ? null : { state: "failed", key, error: e }))
        .finally(() => {
          estimating--;
          pump();
        });
    }
  }

  /// Stores an estimate unless the row has moved on to newer settings meanwhile.
  function settle(path: string, key: string, est: Est | null) {
    const row = rows.find((r) => r.path === path);
    if (!row || row.est?.key !== key) return;
    row.est = est;
    autoSelect(row);
  }

  /// Unticks files that would gain little (or cannot be read), unless the user decided.
  function autoSelect(row: Row) {
    if (row.touched || row.kind !== "pdf" || !row.est || row.est.state === "pending") return;
    if (row.est.state === "failed") {
      row.selected = false;
      return;
    }
    const v = row.est.value;
    row.selected =
      mode.kind === "target" ? v.original > mode.bytes : v.estimated < v.original * (1 - LITTLE_GAIN);
  }

  // New settings: drop estimates in flight for the old ones and start over.
  $effect(() => {
    const key = estKey;
    untrack(() => {
      for (const r of rows) {
        if (r.est?.state === "pending" && r.est.key !== key) invoke("cancel_estimate", { path: r.path });
      }
      pump();
    });
  });

  // A new target size changes which files are already small enough.
  $effect(() => {
    void targetMb;
    untrack(() => rows.forEach(autoSelect));
  });

  type Cell = { text: string; tone?: "ok" | "warn" | "muted"; title?: string };

  function estimateCell(row: Row): Cell {
    const est = row.est;
    if (choice === "custom" && !customValid) return { text: "ค่าที่กำหนดเองไม่ถูกต้อง", tone: "warn" };
    if (!est || est.state === "pending" || est.key !== estKey) return { text: "กำลังประเมิน…", tone: "muted" };
    if (est.state === "failed") return { text: errorLabel[est.error.kind], tone: "warn", title: est.error.detail };
    const v = est.value;
    const notes = [
      v.pages !== null ? `${v.pages} หน้า` + (v.scannedPages ? ` · สแกน ${v.scannedPages} หน้า` : "") : null,
      v.jbig2 ? "ภาพขาวดำในไฟล์บีบแบบ JBIG2 มาแล้ว อาจลดได้น้อย" : null,
      v.exact ? null : "ประมาณจากการบีบตัวอย่างบางหน้า",
    ].filter(Boolean);
    const byPages = pageCap !== null && v.pages !== null && v.pages > pageCap ? Math.ceil(v.pages / pageCap) : 0;
    if (byPages) notes.unshift(`แบ่งเป็นไฟล์ละไม่เกิน ${pageCap} หน้า (~${byPages} ไฟล์)`);
    const title = notes.join("\n");
    const about = v.exact ? "" : "~";
    if (mode.kind === "target") {
      if (v.original <= mode.bytes) return { text: "เล็กพออยู่แล้ว", tone: "muted", title };
      const plan = mode.split ? splitPlan(v, mode.bytes) : null;
      if (plan !== null) {
        const level = levelName[mode.splitLevel];
        const how = plan.medium
          ? `${level}รอบเดียวได้ ~${formatSize(plan.size)}`
          : `มีหน้าที่${level}แล้วยังใหญ่เกินไฟล์ละ ${formatSize(mode.bytes)} จึงบีบแรงสุด ได้ ~${formatSize(plan.size)}`;
        if (plan.parts === 1) {
          return { text: `ไม่เกิน ${formatSize(mode.bytes)} ✓`, tone: "ok", title: [how, title].filter(Boolean).join("\n") };
        }
        const why = `${how} จึงแบ่งเป็นไฟล์ละไม่เกิน ${formatSize(mode.bytes)}`;
        return { text: `แบ่ง ~${plan.parts} ไฟล์ ✂`, title: [why, title].filter(Boolean).join("\n") };
      }
      if (v.estimated <= mode.bytes) return { text: `ไม่เกิน ${formatSize(mode.bytes)} ✓`, tone: "ok", title };
      return { text: `เล็กสุด ~${formatSize(v.estimated)} ⚠`, tone: "warn", title };
    }
    const cut = byPages ? ` ✂${byPages}` : "";
    if (v.estimated >= v.original * (1 - LITTLE_GAIN)) return { text: `ลดได้น้อย${cut}`, tone: "muted", title };
    return { text: `${about}${formatSize(v.estimated)} ${percent(v.original, v.estimated)}${cut}`, title };
  }

  /// The file Squeeza wrote for this outcome (the first part, for a split), if any.
  function written(o: Outcome): { output: string; original: number; compressed: number } | null {
    if (o.kind === "split") {
      return { output: o.parts[0].output, original: o.original, compressed: o.parts.reduce((n, p) => n + p.size, 0) };
    }
    return o.kind === "compressed" || o.kind === "targetMissed" ? o : null;
  }

  /// One line per part, for the tooltip of a split file.
  function partsTitle(o: Extract<Outcome, { kind: "split" }>): string {
    const lines = o.parts.map((p, i) => {
      const pages = p.pages[0] === p.pages[1] ? `หน้า ${p.pages[0]}` : `หน้า ${p.pages[0]}–${p.pages[1]}`;
      return `ไฟล์ที่ ${i + 1}: ${pages} · ${formatSize(p.size)}${p.over ? " ⚠ หน้าเดียวก็เกินขนาด" : ""}`;
    });
    const why = [
      o.target !== null ? `ไฟล์ละไม่เกิน ${formatSize(o.target)}` : null,
      o.pagesPerPart !== null ? `ไฟล์ละไม่เกิน ${o.pagesPerPart} หน้า` : null,
    ].filter(Boolean);
    return [`แบ่ง${why.join(" และ")}`, ...lines, "คลิกเพื่อแสดงไฟล์ในโฟลเดอร์"].join("\n");
  }

  const REPAIRED = "⚠ ไฟล์ต้นฉบับเสียบางส่วน Ghostscript ซ่อมเท่าที่ทำได้ ควรเปิดดูว่าเนื้อหาครบ";

  /// Errors that a password could fix.
  const needsPassword = (e: EngineError) => e.kind === "passwordProtected" || e.kind === "wrongPassword";

  function askPassword(row: Row) {
    askingPassword = row.path;
    passwordInput = "";
  }

  /// Tries the typed password: estimates again with it, and the file can be started.
  function submitPassword(row: Row) {
    if (!passwordInput) return;
    row.password = passwordInput;
    askingPassword = null;
    passwordInput = "";
    row.touched = false;
    if (row.job.state === "failed") row.job = { state: "idle" };
    if (row.est?.state === "pending") invoke("cancel_estimate", { path: row.path });
    row.est = null;
    pump();
  }

  const selected = $derived(rows.filter((r) => r.selected && r.kind === "pdf"));
  const busy = (r: Row) => r.job.state === "queued" || r.job.state === "running";
  /// Something is queued or being compressed.
  const running = $derived(rows.some(busy));
  /// Of the files queued since the queue was last empty, and still in the list
  /// (cancelled ones fall out): how many there are, and how many are finished.
  const progress = $derived.by(() => {
    const inBatch = rows.filter((r) => batch.includes(r.path) && r.job.state !== "idle");
    return {
      total: inBatch.length,
      finished: inBatch.filter((r) => r.job.state === "done" || r.job.state === "failed").length,
    };
  });
  const todo = $derived(selected.filter((r) => r.job.state === "idle" || r.job.state === "failed"));
  const selectedBytes = $derived(selected.reduce((n, r) => n + r.size, 0));
  const saved = $derived(
    rows.reduce((n, r) => {
      const w = r.job.state === "done" ? written(r.job.outcome) : null;
      return w ? n + w.original - w.compressed : n;
    }, 0),
  );

  /// Expected saving over ticked files that are estimated and still to do (preset mode).
  const expectedSaving = $derived(
    mode.kind !== "target"
      ? todo.reduce((n, r) => {
          if (r.est?.state !== "done" || r.est.key !== estKey) return n;
          return n + Math.max(0, r.est.value.original - r.est.value.estimated);
        }, 0)
      : 0,
  );

  /// Queues the ticked files with the current settings. Each file keeps the
  /// settings it was queued with, so changing them while files run affects
  /// only files queued afterwards.
  function start() {
    const runMode = mode;
    const runOutput = output;
    const runPages = pageCap;
    if (!running) batch = [];
    for (const r of todo) {
      r.job = { state: "queued", mode: runMode, output: runOutput, pagesPerPart: runPages };
      if (!batch.includes(r.path)) batch.push(r.path);
    }
    const limit = workersValid ? workers : DEFAULT_WORKERS;
    while (active < limit && rows.some((r) => r.job.state === "queued")) {
      active++;
      work().finally(() => {
        active--;
        if (active === 0) pump(); // files added while compressing still need estimates
      });
    }
  }

  /// Compresses queued files one after another until none is left.
  async function work() {
    for (;;) {
      const row = rows.find((r) => r.job.state === "queued");
      if (!row || row.job.state !== "queued") return;
      const { path, password } = row;
      const { mode: runMode, output: runOutput, pagesPerPart: runPages } = row.job;
      row.job = { state: "running", page: 0, total: null, pass: 1, passes: 1, splitting: false };
      let job: Job;
      try {
        const args = { path, mode: runMode, output: runOutput, pagesPerPart: runPages, password: password ?? null };
        job = { state: "done", outcome: await invoke<Outcome>("compress_file", args) };
      } catch (e) {
        const error = e as EngineError;
        job = error.kind === "cancelled" ? { state: "idle" } : { state: "failed", error };
      }
      // Look the row up again: it may have been removed (and added back) meanwhile.
      const now = rows.find((r) => r.path === path);
      if (now?.job.state === "running") now.job = job;
    }
  }

  function cancelAll() {
    for (const r of rows) {
      if (r.job.state === "queued") r.job = { state: "idle" };
      else if (r.job.state === "running") invoke("cancel_compress", { path: r.path });
    }
  }

  function percent(before: number, after: number): string {
    return `-${Math.round((1 - after / before) * 100)}%`;
  }

  const errorLabel: Record<EngineError["kind"], string> = {
    ghostscriptNotFound: "ไม่พบ Ghostscript",
    passwordProtected: "ไฟล์ติดรหัสผ่าน",
    wrongPassword: "รหัสผ่านไม่ถูกต้อง",
    damaged: "ไฟล์เสีย อ่านไม่ได้",
    notPdf: "ไม่ใช่ไฟล์ PDF",
    cancelled: "ยกเลิกแล้ว",
    ghostscript: "บีบไม่สำเร็จ",
    io: "อ่าน/เขียนไฟล์ไม่ได้",
  };

  async function addPaths(paths: string[]) {
    if (paths.length === 0) return;
    const found = await invoke<FileEntry[]>("collect_files", { paths, recursive });
    const known = new Set(rows.map((r) => r.path));
    const fresh = found
      .filter((f) => !known.has(f.path))
      .map((f): Row => ({ ...f, selected: f.kind === "pdf", touched: false, job: { state: "idle" }, est: null }));
    rows = [...rows, ...fresh];
    pump();
  }

  async function pickFiles() {
    const picked = await open({
      multiple: true,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (picked) await addPaths(Array.isArray(picked) ? picked : [picked]);
  }

  function clearAll() {
    for (const r of rows) if (r.est?.state === "pending") invoke("cancel_estimate", { path: r.path });
    rows = [];
  }

  function remove(row: Row) {
    if (row.job.state === "running") invoke("cancel_compress", { path: row.path });
    if (row.est?.state === "pending") invoke("cancel_estimate", { path: row.path });
    rows = rows.filter((r) => r.path !== row.path);
  }

  function formatSize(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  }

  const kindLabel: Record<FileKind, string> = {
    pdf: "รอประเมิน",
    notPdf: "ไม่ใช่ PDF",
    unreadable: "เปิดไฟล์ไม่ได้",
  };

  /// Uses the Ghostscript at `path` ("" = the one found by itself) and refreshes `gs`.
  async function useGhostscript(path: string) {
    try {
      gs = await invoke<GsInfo | null>("set_ghostscript_path", { path: path || null });
      gsChosen = path;
      gsError = null;
    } catch {
      gsError = `ไฟล์นี้ไม่ใช่ Ghostscript ที่ใช้งานได้: ${path}`;
      gs = await invoke<GsInfo | null>("ghostscript_info");
    }
  }

  async function pickGhostscript() {
    const picked = await open({
      multiple: false,
      directory: false,
      filters: isWindows ? [{ name: "Ghostscript", extensions: ["exe"] }] : undefined,
    });
    if (typeof picked === "string") await useGhostscript(picked);
  }

  async function pickOutputFolder() {
    const picked = await open({ directory: true, multiple: false, defaultPath: outputFolder || undefined });
    if (typeof picked === "string") outputFolder = picked;
  }

  /// "report.pdf" as it would come out with the current output settings.
  const outputExample = $derived(`report${cleanSuffix}.pdf`);

  onMount(() => {
    useGhostscript(gsChosen);
    type ProgressEvent = { path: string; page: number; total: number | null; pass: number; passes: number; splitting: boolean };
    const unlistenProgress = listen<ProgressEvent>("compress-progress", (e) => {
      const { path, page, total, pass, passes, splitting } = e.payload;
      const row = rows.find((r) => r.path === path);
      if (row && row.job.state === "running") row.job = { ...row.job, page, total, pass, passes, splitting };
    });
    const unlisten = getCurrentWebview().onDragDropEvent((event) => {
      const p = event.payload;
      if (p.type === "enter" || p.type === "over") hovering = true;
      else if (p.type === "leave") hovering = false;
      else if (p.type === "drop") {
        hovering = false;
        addPaths(p.paths);
      }
    });
    return () => {
      unlisten.then((f) => f());
      unlistenProgress.then((f) => f());
    };
  });
</script>

<main>
  <header>
    <h1>Squeeza</h1>
    <button class="icon" aria-label="ตั้งค่า" title="ตั้งค่า" onclick={() => (showSettings = true)}>
      <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
        <circle cx="12" cy="12" r="3" />
        <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1.08-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1.08 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
      </svg>
    </button>
  </header>

  {#if gsPath === null}
    <p class="banner">
      ไม่พบ Ghostscript จึงยังบีบอัดไม่ได้ ติดตั้งจาก ghostscript.com แล้วเปิดแอปใหม่
      หรือ <button class="inline" onclick={() => (showSettings = true)}>เลือกไฟล์ Ghostscript เอง</button>
    </p>
  {/if}

  <button class="drop" class:hovering class:compact={rows.length > 0} onclick={pickFiles}>
    <svg viewBox="0 0 24 24" width={rows.length ? 22 : 40} height={rows.length ? 22 : 40} fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
      <path d="M14 2v6h6M12 18v-6M9 15l3 3 3-3" />
    </svg>
    <span class="title">{rows.length ? "ลากไฟล์ PDF มาเพิ่มได้" : "ลากไฟล์ PDF มาวาง"}</span>
    {#if !rows.length}<span class="hint">หรือคลิกเพื่อเลือกไฟล์ · วางได้หลายไฟล์และทั้งโฟลเดอร์</span>{/if}
  </button>

  {#if rows.length}
    <ul class="list">
      {#each rows as row (row.path)}
        {@const result = row.job.state === "done" ? written(row.job.outcome) : null}
        <li class:muted={row.kind !== "pdf"}>
          <input
            type="checkbox"
            bind:checked={row.selected}
            onchange={() => (row.touched = true)}
            disabled={row.kind !== "pdf" || busy(row)}
            aria-label={`เลือก ${row.name}`}
          />
          <span class="name" title={row.path}>{row.name}</span>
          <span class="size">
            {#if result}
              {formatSize(result.original)} → {formatSize(result.compressed)}
            {:else}
              {formatSize(row.size)}
            {/if}
          </span>
          {#if row.kind !== "pdf"}
            <span class="status warn">{kindLabel[row.kind]}</span>
          {:else if row.job.state === "queued"}
            <span class="status">รอคิว</span>
          {:else if askingPassword === row.path}
            <form class="status password" onsubmit={(e) => { e.preventDefault(); submitPassword(row); }}>
              <!-- svelte-ignore a11y_autofocus -->
              <input
                type="password"
                bind:value={passwordInput}
                placeholder="รหัสผ่าน"
                title="ใช้เปิดไฟล์เท่านั้น ไม่บันทึกไว้ · ไฟล์ที่บีบแล้วจะไม่มีรหัสผ่าน"
                aria-label={`รหัสผ่านของ ${row.name}`}
                autofocus
                onkeydown={(e) => e.key === "Escape" && (askingPassword = null)}
              />
              <button class="ghost small" type="submit" disabled={!passwordInput}>เปิด</button>
            </form>
          {:else if row.job.state === "running"}
            <span class="status">
              {#if row.job.splitting}กำลังแบ่ง…{:else if row.job.pass > 1}รอบ {row.job.pass}{/if}
              <progress max={row.job.total ?? 1} value={row.job.total ? row.job.page : undefined}></progress>
            </span>
          {:else if row.job.state === "done" && row.job.outcome.kind === "split" && result}
            {@const o = row.job.outcome}
            {@const over = o.parts.filter((p) => p.over).length}
            {@const bad = over > 0 || o.repaired}
            <button
              class="status link"
              class:ok={!bad}
              class:warn={bad}
              title={(o.repaired ? `${REPAIRED}\n` : "") +
                (over > 0 && o.target !== null ? `${over} ไฟล์เกิน ${formatSize(o.target)} เพราะหน้าเดียวก็ใหญ่กว่านั้น\n` : "") +
                partsTitle(o)}
              onclick={() => revealItemInDir(result.output)}
            >
              {o.parts.length} ไฟล์ {bad ? "⚠" : "✓"}
            </button>
          {:else if row.job.state === "done" && result && (row.job.outcome.kind === "compressed" || row.job.outcome.kind === "targetMissed")}
            {@const o = row.job.outcome}
            {@const missed = o.kind === "targetMissed"}
            <button
              class="status link"
              class:ok={!missed && !o.repaired}
              class:warn={missed || o.repaired}
              title={(o.repaired ? `${REPAIRED}\n` : "") +
                (o.kind === "targetMissed"
                  ? `บีบไม่ถึง ${formatSize(o.target)} ได้เล็กสุดเท่านี้ · คลิกเพื่อแสดงไฟล์ในโฟลเดอร์`
                  : "แสดงไฟล์ในโฟลเดอร์")}
              onclick={() => revealItemInDir(result.output)}
            >
              {percent(result.original, result.compressed)}
              {missed || o.repaired ? "⚠" : "✓"}
            </button>
          {:else if row.job.state === "done" && row.job.outcome.kind === "alreadySmall"}
            <span class="status" title="ไฟล์เล็กกว่าขนาดที่กำหนดอยู่แล้ว จึงไม่ได้บีบ">เล็กพออยู่แล้ว</span>
          {:else if row.job.state === "done"}
            <span class="status" title="ผลลัพธ์ไม่เล็กกว่าต้นฉบับ จึงเก็บไฟล์เดิมไว้">บีบเพิ่มไม่ได้</span>
          {:else if row.job.state === "failed" && needsPassword(row.job.error)}
            <button class="status link warn" title="คลิกเพื่อใส่รหัสผ่าน" onclick={() => askPassword(row)}>
              🔒 {errorLabel[row.job.error.kind]}
            </button>
          {:else if row.job.state === "failed"}
            <span class="status warn" title={row.job.error.detail ?? ""}>{errorLabel[row.job.error.kind]}</span>
          {:else if row.est?.state === "failed" && row.est.key === estKey && needsPassword(row.est.error)}
            <button class="status link warn" title="คลิกเพื่อใส่รหัสผ่าน" onclick={() => askPassword(row)}>
              🔒 {errorLabel[row.est.error.kind]}
            </button>
          {:else}
            {@const cell = estimateCell(row)}
            <span class="status {cell.tone ?? ''}" title={cell.title}>{cell.text}</span>
          {/if}
          <button
            class="icon small"
            aria-label={busy(row) ? `ยกเลิก ${row.name}` : `เอา ${row.name} ออก`}
            onclick={() => remove(row)}>✕</button
          >
        </li>
      {/each}
    </ul>

    <!-- Target mode has more controls than fit beside the buttons: they get a row of their own. -->
    <footer class:wide={choice === "target"}>
      <span class="summary">
        {#if running}
          กำลังบีบ {progress.finished}/{progress.total} ไฟล์
        {:else}
          {selected.length} ไฟล์ · {formatSize(selectedBytes)}
        {/if}
        {#if saved > 0}&nbsp;· ลดไป {formatSize(saved)}{:else if expectedSaving > 0 && !running}&nbsp;· คาดว่าลดได้ ~{formatSize(expectedSaving)}{/if}
      </span>
      {#if running}
        <button class="ghost" onclick={cancelAll}>ยกเลิกทั้งหมด</button>
      {:else}
        <button class="ghost" onclick={clearAll}>ล้างรายการ</button>
      {/if}
      {#if !running || todo.length > 0}
        <div class="mode">
          <select bind:value={choice} aria-label="ระดับการบีบอัด">
            <option value="low">บีบน้อย (คุณภาพสูง)</option>
            <option value="medium">บีบกลาง</option>
            <option value="high">บีบมาก (ไฟล์เล็กสุด)</option>
            <option value="custom">กำหนดเอง ({customDpi} dpi, JPEG {customQuality})</option>
            <option value="target">ไม่เกินขนาดที่กำหนด</option>
          </select>
          {#if choice === "target"}
            <label class="target" class:invalid={!targetValid}>
              <input type="number" min="0.05" step="0.5" bind:value={targetMb} aria-label="ขนาดเป้าหมาย (MB)" />
              MB
            </label>
            <label class="split" title={`ไฟล์ที่บีบแรงสุดแล้วยังเกินขนาด จะ${levelName[splitLevel]}แล้วแบ่งเป็นหลายไฟล์ ไฟล์ละไม่เกินขนาดนี้`}>
              <input type="checkbox" bind:checked={split} />
              แบ่งไฟล์ถ้าบีบไม่ถึง
            </label>
          {/if}
        </div>
        <button class="primary" disabled={todo.length === 0 || blocker !== null} title={blocker ?? undefined} onclick={start}>
          {running ? "เพิ่มเข้าคิว" : "เริ่มบีบอัด"} ({todo.length} ไฟล์)
        </button>
      {/if}
    </footer>
  {/if}

  {#if showSettings}
    <div class="sheet" role="dialog" aria-modal="true" aria-label="ตั้งค่า">
      <header>
        <h1>ตั้งค่า</h1>
        <button class="icon" aria-label="ปิด" onclick={() => (showSettings = false)}>✕</button>
      </header>
      <div class="sections">
        <section>
          <h2>การเพิ่มไฟล์</h2>
          <label class="setting">
            <input type="checkbox" bind:checked={recursive} />
            ค้นหา PDF ในโฟลเดอร์ย่อยด้วย เมื่อวางโฟลเดอร์
          </label>
        </section>

        <section>
          <h2>คุณภาพแบบกำหนดเอง</h2>
          <p class="note">ใช้เมื่อเลือก "กำหนดเอง" ที่แถบล่าง</p>
          <label class="row" class:invalid={!Number.isInteger(customDpi) || customDpi < 36 || customDpi > 600}>
            <span>ความละเอียดภาพ</span>
            <input type="number" min="36" max="600" step="1" bind:value={customDpi} />
            <span class="unit">dpi (36–600)</span>
          </label>
          <label class="row" class:invalid={!Number.isInteger(customQuality) || customQuality < 10 || customQuality > 100}>
            <span>คุณภาพ JPEG</span>
            <input type="range" min="10" max="100" step="1" bind:value={customQuality} />
            <span class="unit">{customQuality}</span>
          </label>
          <p class="note">
            ภาพที่ละเอียดเกิน {customDpi} dpi จะถูกลดลงมา ส่วนภาพขาวดำ (เช่น สแกนตัวหนังสือ) ใช้ {Math.min(600, Math.max(300, customDpi * 2))} dpi
            เพื่อให้ยังอ่านออก · ค่าในระดับสำเร็จรูป: บีบน้อย 300/90, บีบกลาง 150/75, บีบมาก 72/60
          </p>
        </section>

        <section>
          <h2>ไม่เกินขนาดที่กำหนด</h2>
          <label class="setting">
            <input type="checkbox" bind:checked={split} />
            แบ่งเป็นหลายไฟล์ ถ้าบีบแรงสุดแล้วยังเกินขนาด
          </label>
          <label class="row" class:disabled={!split}>
            <span>คุณภาพของไฟล์ที่แบ่ง</span>
            <select bind:value={splitLevel} disabled={!split}>
              <option value="low">บีบน้อย (คุณภาพสูง, ได้หลายไฟล์)</option>
              <option value="medium">บีบกลาง</option>
              <option value="high">บีบมาก (ได้ไฟล์น้อยลง)</option>
            </select>
          </label>
        </section>

        <section>
          <h2>แบ่งตามจำนวนหน้า</h2>
          <label class="setting">
            <input type="checkbox" bind:checked={pageLimit} />
            แบ่งไฟล์ที่มีหน้ามากเป็นหลายไฟล์
          </label>
          <label class="row" class:disabled={!pageLimit} class:invalid={pageLimit && !pagesValid}>
            <span>ไฟล์ละไม่เกิน</span>
            <input type="number" min="1" step="1" bind:value={pagesPerPart} disabled={!pageLimit} />
            <span class="unit">หน้า</span>
          </label>
          <p class="note">
            ใช้ได้กับทุกระดับการบีบ · ถ้าเลือก "ไม่เกินขนาดที่กำหนด" แบบแบ่งไฟล์ด้วย แต่ละไฟล์จะไม่เกินทั้งขนาดและจำนวนหน้า
          </p>
        </section>

        <section>
          <h2>ที่บันทึกไฟล์</h2>
          <label class="setting">
            <input type="radio" name="where" checked={outputFolder === ""} onchange={() => (outputFolder = "")} />
            โฟลเดอร์เดียวกับไฟล์ต้นฉบับ
          </label>
          <div class="setting">
            <input
              type="radio"
              name="where"
              checked={outputFolder !== ""}
              onchange={async (e) => {
                const radio = e.currentTarget;
                await pickOutputFolder();
                radio.checked = outputFolder !== ""; // the dialog may have been cancelled
              }}
              aria-label="โฟลเดอร์ที่เลือก"
            />
            {#if outputFolder}
              <span class="path" title={outputFolder}>{outputFolder}</span>
            {:else}
              <span>โฟลเดอร์ที่เลือก</span>
            {/if}
            <button class="ghost small" onclick={pickOutputFolder}>เลือก…</button>
          </div>
          <label class="row" class:invalid={!outputValid}>
            <span>คำต่อท้ายชื่อไฟล์</span>
            <input type="text" bind:value={suffix} placeholder={DEFAULT_SUFFIX} spellcheck="false" />
            {#if suffix !== DEFAULT_SUFFIX}
              <button class="ghost small" onclick={() => (suffix = DEFAULT_SUFFIX)}>ค่าเดิม</button>
            {/if}
          </label>
          <p class="note" class:warn={!outputValid}>
            {#if outputValid}
              report.pdf → {outputExample} · ไม่เขียนทับไฟล์ที่มีอยู่ ถ้าชื่อซ้ำจะเติม (2)
            {:else}
              ถ้าบันทึกไว้ข้างไฟล์ต้นฉบับ ต้องมีคำต่อท้าย ไม่อย่างนั้นชื่อจะซ้ำกับต้นฉบับ
            {/if}
          </p>
        </section>

        <section>
          <h2>การทำงาน</h2>
          <label class="row" class:invalid={!workersValid}>
            <span>บีบพร้อมกัน</span>
            <input type="number" min="1" max={MAX_WORKERS} step="1" bind:value={workers} />
            <span class="unit">ไฟล์</span>
            {#if workers !== DEFAULT_WORKERS}
              <button class="ghost small" onclick={() => (workers = DEFAULT_WORKERS)}>ค่าเดิม ({DEFAULT_WORKERS})</button>
            {/if}
          </label>
          <p class="note">
            เครื่องนี้มี {navigator.hardwareConcurrency || "?"} คอร์ · ไฟล์ละ 1 คอร์ ใส่มากเกินไปเครื่องจะช้าลง
            · มีผลกับไฟล์ที่เข้าคิวหลังจากนี้
          </p>
        </section>

        <section>
          <h2>Ghostscript</h2>
          {#if gs}
            <p class="path" title={gs.path}>{gs.path}</p>
            <p class="note">
              {gs.version ? `เวอร์ชัน ${gs.version}` : "เปิดใช้ไม่ได้"} · {gs.chosen ? "เลือกเอง" : "หาเจอเอง"}
            </p>
          {:else if gs === null}
            <p class="note warn">ไม่พบ Ghostscript</p>
          {/if}
          {#if gsError}<p class="note warn">{gsError}</p>{/if}
          <div class="setting">
            <button class="ghost small" onclick={pickGhostscript}>
              เลือกไฟล์{isWindows ? " gswin64c.exe / gswin32c.exe" : " gs"} เอง…
            </button>
            {#if gsChosen}
              <button class="ghost small" onclick={() => useGhostscript("")}>ใช้ตัวที่หาเจอเอง</button>
            {/if}
          </div>
        </section>
      </div>
    </div>
  {/if}
</main>

<style>
  :global(:root) {
    --bg: #f7f7f5;
    --fg: #1d1d1f;
    --muted: #6e6e73;
    --line: #d9d9d6;
    --card: #ffffff;
    --accent: #2f6fed;
    --accent-soft: #e6eefe;
    --warn: #b45309;
    --ok: #15803d;
    font-family: system-ui, -apple-system, "Segoe UI", "Noto Sans Thai", sans-serif;
    font-size: 14px;
    color: var(--fg);
    background: var(--bg);
  }
  @media (prefers-color-scheme: dark) {
    :global(:root) {
      --bg: #1c1c1e;
      --fg: #f2f2f7;
      --muted: #98989f;
      --line: #3a3a3c;
      --card: #2c2c2e;
      --accent: #5b8cff;
      --accent-soft: #24324f;
      --warn: #f59e0b;
      --ok: #4ade80;
    }
  }
  :global(body) {
    margin: 0;
  }
  main {
    height: 100vh;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 12px 16px 16px;
    box-sizing: border-box;
    position: relative;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  h1 {
    font-size: 16px;
    font-weight: 600;
    margin: 0;
  }
  button {
    font: inherit;
    color: inherit;
    cursor: pointer;
  }
  .icon {
    border: 0;
    background: none;
    padding: 6px;
    border-radius: 8px;
    color: var(--muted);
    display: grid;
    place-items: center;
  }
  .icon:hover {
    background: var(--line);
    color: var(--fg);
  }
  .icon.small {
    padding: 2px 6px;
    font-size: 12px;
  }
  .drop {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    border: 2px dashed var(--line);
    border-radius: 14px;
    background: var(--card);
    color: var(--muted);
    transition: border-color 0.15s, background 0.15s;
  }
  .drop.compact {
    flex: 0 0 auto;
    flex-direction: row;
    padding: 12px;
  }
  .drop:hover,
  .drop.hovering {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .title {
    font-weight: 600;
  }
  .hint {
    font-size: 12px;
  }
  .list {
    flex: 1;
    overflow-y: auto;
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--card);
  }
  li {
    display: grid;
    grid-template-columns: auto 1fr auto auto auto;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    border-bottom: 1px solid var(--line);
  }
  li:last-child {
    border-bottom: 0;
  }
  li.muted .name,
  li.muted .size {
    color: var(--muted);
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .size,
  .status {
    font-size: 12px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .status.warn {
    color: var(--warn);
  }
  .password {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .password input {
    width: 120px;
    font: inherit;
    padding: 2px 6px;
    border: 1px solid var(--line);
    border-radius: 6px;
  }
  .status.muted {
    color: var(--muted);
    opacity: 0.8;
  }
  .status.ok {
    color: var(--ok);
    font-weight: 600;
  }
  .link {
    border: 0;
    background: none;
    padding: 0;
  }
  .link:hover {
    text-decoration: underline;
  }
  progress {
    width: 72px;
    height: 6px;
    accent-color: var(--accent);
  }
  select {
    font: inherit;
    color: inherit;
    background: var(--card);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 7px 8px;
  }
  .mode {
    flex: 1;
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .target {
    display: flex;
    align-items: center;
    gap: 4px;
    color: var(--muted);
  }
  .target input {
    width: 64px;
    font: inherit;
    color: var(--fg);
    background: var(--card);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 6px 8px;
  }
  .split {
    display: flex;
    align-items: center;
    gap: 4px;
    color: var(--muted);
    white-space: nowrap;
  }
  .target.invalid input {
    border-color: var(--warn);
  }
  .banner {
    margin: 0;
    padding: 8px 12px;
    border-radius: 8px;
    background: var(--accent-soft);
    color: var(--warn);
    font-size: 12px;
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  /* Its own line above the buttons. */
  .summary {
    flex-basis: 100%;
    color: var(--muted);
    font-size: 12px;
  }
  footer.wide .mode {
    flex-basis: 100%;
    flex-wrap: wrap;
  }
  footer.wide .ghost,
  footer.wide .primary {
    order: 1;
  }
  footer.wide .primary {
    margin-left: auto;
  }
  .ghost,
  .primary {
    border-radius: 8px;
    padding: 8px 14px;
  }
  .ghost {
    border: 1px solid var(--line);
    background: none;
  }
  .primary {
    border: 0;
    background: var(--accent);
    color: #fff;
    font-weight: 600;
  }
  .primary:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
  .sheet {
    position: absolute;
    inset: 0;
    background: var(--bg);
    padding: 12px 16px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .sections {
    flex: 1;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 18px;
    padding-bottom: 8px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  h2 {
    font-size: 13px;
    font-weight: 600;
    margin: 0;
  }
  .setting {
    display: flex;
    gap: 8px;
    align-items: center;
    min-width: 0;
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .row > span:first-child {
    min-width: 128px;
  }
  .row input[type="number"],
  .row input[type="text"] {
    font: inherit;
    color: var(--fg);
    background: var(--card);
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 6px 8px;
  }
  .row input[type="number"] {
    width: 72px;
  }
  .row input[type="text"] {
    flex: 1;
    min-width: 0;
  }
  .row input[type="range"] {
    flex: 1;
    accent-color: var(--accent);
  }
  .row.invalid input {
    border-color: var(--warn);
  }
  .row.disabled {
    opacity: 0.5;
  }
  .unit {
    color: var(--muted);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }
  .note {
    color: var(--muted);
    font-size: 12px;
    margin: 0;
  }
  .note.warn {
    color: var(--warn);
  }
  .path {
    margin: 0;
    font-size: 12px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
    flex: 1;
  }
  .ghost.small {
    padding: 4px 10px;
    font-size: 12px;
    white-space: nowrap;
  }
  .inline {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    text-decoration: underline;
    font-size: inherit;
  }
</style>
