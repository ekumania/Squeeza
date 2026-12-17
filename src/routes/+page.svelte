<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { open } from "@tauri-apps/plugin-dialog";

  type FileKind = "pdf" | "notPdf" | "unreadable";
  type FileEntry = { path: string; name: string; size: number; kind: FileKind };
  type Row = FileEntry & { selected: boolean };

  let rows = $state<Row[]>([]);
  let hovering = $state(false);
  let showSettings = $state(false);
  let recursive = $state(localStorage.getItem("recursive") === "true");

  $effect(() => localStorage.setItem("recursive", String(recursive)));

  const selected = $derived(rows.filter((r) => r.selected && r.kind === "pdf"));
  const selectedBytes = $derived(selected.reduce((n, r) => n + r.size, 0));

  async function addPaths(paths: string[]) {
    if (paths.length === 0) return;
    const found = await invoke<FileEntry[]>("collect_files", { paths, recursive });
    const known = new Set(rows.map((r) => r.path));
    const fresh = found
      .filter((f) => !known.has(f.path))
      .map((f) => ({ ...f, selected: f.kind === "pdf" }));
    rows = [...rows, ...fresh];
  }

  async function pickFiles() {
    const picked = await open({
      multiple: true,
      filters: [{ name: "PDF", extensions: ["pdf"] }],
    });
    if (picked) await addPaths(Array.isArray(picked) ? picked : [picked]);
  }

  function remove(path: string) {
    rows = rows.filter((r) => r.path !== path);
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

  onMount(() => {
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
        <li class:muted={row.kind !== "pdf"}>
          <input
            type="checkbox"
            bind:checked={row.selected}
            disabled={row.kind !== "pdf"}
            aria-label={`เลือก ${row.name}`}
          />
          <span class="name" title={row.path}>{row.name}</span>
          <span class="size">{formatSize(row.size)}</span>
          <span class="status" class:warn={row.kind !== "pdf"}>{kindLabel[row.kind]}</span>
          <button class="icon small" aria-label={`เอา ${row.name} ออก`} onclick={() => remove(row.path)}>✕</button>
        </li>
      {/each}
    </ul>

    <footer>
      <span class="summary">{selected.length} ไฟล์ · {formatSize(selectedBytes)}</span>
      <button class="ghost" onclick={() => (rows = [])}>ล้างรายการ</button>
      <button class="primary" disabled title="ส่วนบีบอัดยังไม่พร้อม">เริ่มบีบอัด ({selected.length} ไฟล์)</button>
    </footer>
  {/if}

  {#if showSettings}
    <div class="sheet" role="dialog" aria-modal="true" aria-label="ตั้งค่า">
      <header>
        <h1>ตั้งค่า</h1>
        <button class="icon" aria-label="ปิด" onclick={() => (showSettings = false)}>✕</button>
      </header>
      <label class="setting">
        <input type="checkbox" bind:checked={recursive} />
        ค้นหา PDF ในโฟลเดอร์ย่อยด้วย เมื่อวางโฟลเดอร์
      </label>
      <p class="todo">ระดับการบีบอัด, ขนาดเป้าหมาย, ที่บันทึกไฟล์ และตัวเลือกอื่นจะตามมาในขั้นถัดไป</p>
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
  footer {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .summary {
    flex: 1;
    color: var(--muted);
    font-size: 12px;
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
  .setting {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .todo {
    color: var(--muted);
    font-size: 12px;
    margin: 0;
  }
</style>
