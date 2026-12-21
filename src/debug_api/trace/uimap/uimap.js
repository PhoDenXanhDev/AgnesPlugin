const umState = { index: null, updated: -1, selected: null, snap: null, snapFor: null, busy: false };
const umScreens = () => (umState.index ? umState.index.screens : []);
const umSel = () => umScreens().find((s) => s.key === umState.selected) || null;
const umEdgesFrom = (key) => (umState.index ? umState.index.edges.filter((e) => e.from === key) : []);
const umNumberOf = (screen) => {
  const map = new Map();
  (screen.paths || []).forEach((p, i) => map.set(p.id, i + 1));
  return map;
};
const umNotes = (p, inLatest) => {
  const notes = [];
  if (!p.interactable) notes.push("only seen while locked");
  if (p.max_dupes > 1) notes.push(`×${p.max_dupes} same path (list): needs index / ip`);
  if (inLatest === false) notes.push("not in the latest snapshot");
  return notes;
};
const umStatus = (text, error) => {
  const status = document.getElementById("um-status");
  status.className = error ? "status error" : "status";
  status.textContent = text;
};
const umAllText = () => {
  const idx = umState.index;
  if (!idx) return "";
  const out = [`Agnes UI Map · ${idx.screens.length} screens · ${idx.edges.length} edges · copied at ${new Date().toLocaleString()}`];
  for (const s of idx.screens) {
    const nums = umNumberOf(s);
    out.push("", `== ${s.key}  (${s.captures} snapshots, ${s.paths.length} paths)`);
    s.paths.forEach((p, i) => {
      const labels = p.labels.length ? ` "${p.labels.join("\" | \"")}"` : "";
      const notes = umNotes(p);
      out.push(`  [${i + 1}] ${p.kind}${labels}  ${p.canvas}/${p.path}${notes.length ? `  (${notes.join("; ")})` : ""}`);
    });
    const edges = umEdgesFrom(s.key);
    if (edges.length) {
      out.push("  Leads to:");
      for (const e of edges) {
        const n = nums.get(`${e.canvas}/${e.path}`);
        out.push(`    ${n ? `[${n}] ` : ""}"${e.label || e.path.split("/").pop()}" → ${e.to ?? "?"} · ${(e.summary || []).join("; ")}${e.count > 1 ? ` (×${e.count})` : ""}`);
      }
    }
  }
  return out.join("\n");
};
const umRenderList = () => {
  const list = document.getElementById("um-list");
  const q = document.getElementById("um-filter").value.trim().toLowerCase();
  list.replaceChildren();
  const screens = umScreens().filter((s) => !q || s.key.toLowerCase().includes(q)
    || s.paths.some((p) => p.path.toLowerCase().includes(q) || p.labels.some((l) => l.toLowerCase().includes(q))));
  if (!screens.length) {
    const p = document.createElement("p");
    p.className = "status";
    p.textContent = umScreens().length ? "No screen matches." : "No screens yet. Press \"Start recording\" or \"Snapshot current screen\".";
    list.appendChild(p);
    return;
  }
  for (const s of screens) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `um-item${s.key === umState.selected ? " selected" : ""}`;
    b.textContent = s.key || "(unknown screen)";
    const small = document.createElement("small");
    small.textContent = `${s.paths.length} paths · ${umEdgesFrom(s.key).length} edges · ${s.captures} snapshots · ${formatTime(s.last_ms)}`;
    b.appendChild(small);
    b.addEventListener("click", () => { umState.selected = s.key; umRenderList(); umLoadSelected(); });
    list.appendChild(b);
  }
};
const umRenderDetail = () => {
  const s = umSel();
  document.getElementById("um-title").textContent = s ? s.key || "(unknown screen)" : "Pick a screen";
  const stage = document.getElementById("um-stage");
  const paths = document.getElementById("um-paths");
  const edges = document.getElementById("um-edges");
  paths.replaceChildren();
  edges.replaceChildren();
  if (!s) {
    stage.replaceChildren();
    document.getElementById("um-meta").textContent = "";
    return;
  }
  const nums = umNumberOf(s);
  const snap = umState.snapFor === s.key ? umState.snap : null;
  const latest = new Set();
  const regionNums = new Map();
  if (snap) {
    snap.regions.forEach((r, i) => {
      const n = nums.get(`${r.canvas}/${r.path}`);
      if (n && !["text", "frame"].includes(r.kind)) { regionNums.set(i, n); latest.add(n); }
    });
  }
  renderStage(stage, snap, {
    showText: document.getElementById("um-show-text").checked,
    showFrame: document.getElementById("um-show-frame").checked,
    numbers: regionNums,
  });
  document.getElementById("um-meta").textContent = `${s.captures} snapshots · first ${formatTime(s.first_ms)} · last ${formatTime(s.last_ms)}`
    + (s.window && s.window.width ? ` · window ${s.window.width}×${s.window.height}` : "")
    + (snap ? "" : " · loading snapshot…");
  s.paths.forEach((p, i) => {
    const row = paths.insertRow();
    const inLatest = snap ? latest.has(i + 1) : undefined;
    if (inLatest === false) row.className = "old";
    cell(row, String(i + 1));
    cell(row, p.kind);
    cell(row, p.labels.join(" | "));
    cell(row, `${p.canvas}/${p.path}`, true);
    cell(row, umNotes(p, inLatest).join("; "));
    const td = document.createElement("td");
    const b = document.createElement("button");
    b.className = "copy-btn";
    b.type = "button";
    b.textContent = "Copy target";
    b.title = "JSON {canvas, path, label} to paste into targets.json";
    b.addEventListener("click", () => {
      const t = { canvas: p.canvas, path: p.path };
      if (p.labels.length === 1) t.label = p.labels[0];
      clCopy(JSON.stringify(t), b);
    });
    td.appendChild(b);
    row.appendChild(td);
  });
  for (const e of umEdgesFrom(s.key)) {
    const row = edges.insertRow();
    const n = nums.get(`${e.canvas}/${e.path}`);
    cell(row, n ? String(n) : "—");
    cell(row, e.label || e.path.split("/").pop());
    cell(row, e.to ?? "?");
    cell(row, (e.summary || []).join("; "));
    cell(row, String(e.count));
  }
};
const umLoadSelected = async () => {
  const s = umSel();
  if (!s) { umRenderDetail(); return; }
  const want = `${s.key}#${s.captures}`;
  if (umState.loadedVersion === want) { umRenderDetail(); return; }
  umRenderDetail();
  try {
    const response = await authFetch(`/html/ui-map/screen?stem=${encodeURIComponent(s.stem)}`, { cache: "no-store" });
    const data = await response.json();
    if (!response.ok) throw new Error(data.error || `HTTP ${response.status}`);
    umState.snap = data.snapshot;
    umState.snapFor = s.key;
    umState.loadedVersion = want;
  } catch (error) {
    umStatus(`Cannot load the snapshot: ${error.message}`, true);
  }
  umRenderDetail();
};
const refreshUiMap = async () => {
  if (umState.busy) return;
  umState.busy = true;
  try {
    const response = await authFetch("/html/ui-map", { cache: "no-store" });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const idx = await response.json();
    umState.index = idx;
    document.getElementById("um-record").textContent = idx.recording ? "Stop recording" : "Start recording";
    document.getElementById("um-dir").textContent = `Folder: ${idx.dir}`;
    umStatus(`${idx.recording ? "● Recording" : "Not recording"} · ${idx.screens.length} screens · ${idx.edges.length} edges`);
    if (idx.updated_ms !== umState.updated) {
      umState.updated = idx.updated_ms;
      if (!umState.selected && idx.screens.length) umState.selected = idx.screens[0].key;
      umRenderList();
      umLoadSelected();
    }
  } catch (error) {
    umStatus(`Cannot read the UI Map: ${error.message}`, true);
  } finally {
    umState.busy = false;
  }
};
document.getElementById("um-record").addEventListener("click", async () => {
  try {
    await traceControl("/html/click-log/record", { on: !(umState.index && umState.index.recording) });
    umState.updated = -1;
    refreshUiMap();
  } catch (error) {
    umStatus(`Cannot change the recording state: ${error.message}`, true);
  }
});
document.getElementById("um-capture").addEventListener("click", async () => {
  umStatus("Taking a snapshot…");
  try {
    const data = await traceControl("/html/ui-map/capture", {});
    umState.selected = data.key;
    umState.updated = -1;
    await refreshUiMap();
    umStatus(`Snapshot taken: ${data.key} · ${data.paths} paths`);
  } catch (error) {
    umStatus(`Snapshot failed: ${error.message}`, true);
  }
});
document.getElementById("um-clear").addEventListener("click", async () => {
  if (!window.confirm("Clear the whole UI Map (including the files on disk)?")) return;
  try {
    await traceControl("/html/ui-map/clear", {});
    umState.selected = null;
    umState.snap = null;
    umState.snapFor = null;
    umState.loadedVersion = null;
    umState.updated = -1;
    refreshUiMap();
  } catch (error) {
    umStatus(`Cannot clear: ${error.message}`, true);
  }
});
document.getElementById("um-copy").addEventListener("click", (event) => clCopy(umAllText(), event.currentTarget));
document.getElementById("um-copy-json").addEventListener("click", (event) =>
  clCopy(JSON.stringify(umState.index || {}, null, 2), event.currentTarget));
document.getElementById("um-filter").addEventListener("input", umRenderList);
document.getElementById("um-show-text").addEventListener("change", umRenderDetail);
document.getElementById("um-show-frame").addEventListener("change", umRenderDetail);
window.setInterval(() => {
  if (document.body.classList.contains("locked") || document.hidden) return;
  if (document.getElementById("panel-uimap").hidden) return;
  refreshUiMap();
}, 2000);
