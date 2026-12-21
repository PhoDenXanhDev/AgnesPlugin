const syState = { history: [], gcs: [], lastMs: 0, modules: null, busy: false, perf: null };
const SY_WINDOW_MS = 5 * 60 * 1000;
const syMB = (n) => (n == null ? "—" : `${(n / 1048576).toFixed(n >= 1073741824 ? 0 : 1)} MB`);
const syKv = (id, pairs) => {
  const dl = document.getElementById(id);
  dl.replaceChildren();
  for (const [k, v] of pairs) {
    const dt = document.createElement("dt");
    dt.textContent = k;
    const dd = document.createElement("dd");
    dd.textContent = v;
    dl.append(dt, dd);
  }
};
const SVG_NS = "http://www.w3.org/2000/svg";
const syLine = (svg, points, color, width) => {
  if (points.length < 2) return;
  const path = document.createElementNS(SVG_NS, "polyline");
  path.setAttribute("points", points.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(" "));
  path.setAttribute("fill", "none");
  path.setAttribute("stroke", color);
  path.setAttribute("stroke-width", String(width || 2));
  path.setAttribute("vector-effect", "non-scaling-stroke");
  svg.appendChild(path);
};
const syDrawCharts = () => {
  const now = Date.now();
  const t0 = now - SY_WINDOW_MS;
  const h = syState.history.filter((s) => s.ms >= t0);
  const x = (ms) => ((ms - t0) / SY_WINDOW_MS) * 1000;

  const mem = document.getElementById("sy-mem-chart");
  mem.replaceChildren();
  const max = Math.max(1, ...h.map((s) => Math.max(s.ws, s.private, s.gc_heap))) * 1.08;
  const y = (v) => 220 - (v / max) * 215;
  const step = max > 2147483648 ? 536870912 : 134217728;
  for (let v = step; v < max; v += step) {
    const line = document.createElementNS(SVG_NS, "line");
    line.setAttribute("x1", "0"); line.setAttribute("x2", "1000");
    line.setAttribute("y1", String(y(v))); line.setAttribute("y2", String(y(v)));
    line.setAttribute("stroke", "#e6ebf2");
    line.setAttribute("vector-effect", "non-scaling-stroke");
    mem.appendChild(line);
  }
  for (const g of syState.gcs.filter((g) => g.ms >= t0)) {
    const line = document.createElementNS(SVG_NS, "line");
    line.setAttribute("x1", String(x(g.ms))); line.setAttribute("x2", String(x(g.ms)));
    line.setAttribute("y1", "0"); line.setAttribute("y2", "220");
    line.setAttribute("stroke", "#dc2626");
    line.setAttribute("stroke-opacity", ".5");
    line.setAttribute("vector-effect", "non-scaling-stroke");
    mem.appendChild(line);
  }
  syLine(mem, h.map((s) => [x(s.ms), y(s.ws)]), "#2563eb");
  syLine(mem, h.map((s) => [x(s.ms), y(s.private)]), "#7c3aed");
  syLine(mem, h.filter((s) => s.gc_heap > 0).map((s) => [x(s.ms), y(s.gc_heap)]), "#d97706");
  syLine(mem, h.filter((s) => s.gc_heap > 0).map((s) => [x(s.ms), y(s.gc_used)]), "#059669");

  const cpu = document.getElementById("sy-cpu-chart");
  cpu.replaceChildren();
  const cmax = Math.max(25, ...h.map((s) => s.cpu)) * 1.1;
  syLine(cpu, h.map((s) => [x(s.ms), 90 - (s.cpu / cmax) * 86]), "#0f766e");
  return { max, cmax };
};
const syRenderThreads = (threads) => {
  const onlyNamed = document.getElementById("sy-named-only").checked;
  const tbody = document.getElementById("sy-threads");
  tbody.replaceChildren();
  for (const t of threads) {
    if (onlyNamed && !t.name && !(t.cpu > 0.5)) continue;
    const row = tbody.insertRow();
    if (t.main) row.className = "main";
    else if (t.plugin) row.className = "plugin";
    cell(row, String(t.id));
    cell(row, t.name || "(unnamed)");
    cell(row, t.cpu == null ? "…" : `${t.cpu.toFixed(1)}%`);
    cell(row, `${(t.cpu_total_ms / 1000).toFixed(1)} s`);
    cell(row, String(t.priority));
  }
};
const syRenderPerf = (perf, ms) => {
  if (!perf) return;
  const prev = syState.perf;
  syState.perf = { ms, hooks: Object.fromEntries(perf.hooks.map((h) => [h.name, h])) };
  const secs = prev ? Math.max(0.001, (ms - prev.ms) / 1000) : null;
  const rate = (now, before) => (secs == null || before == null ? "…" : ((now - before) / secs).toFixed(1));
  const tbody = document.getElementById("sy-hooks");
  tbody.replaceChildren();
  for (const h of perf.hooks) {
    const p = prev && prev.hooks[h.name];
    const busyMs = secs == null || !p ? null : (h.total_us - p.total_us) / 1000 / secs;
    const row = tbody.insertRow();
    if (busyMs != null && busyMs >= 5) row.className = "main";
    cell(row, h.name);
    cell(row, rate(h.calls, p && p.calls));
    cell(row, rate(h.work, p && p.work));
    cell(row, busyMs == null ? "…" : busyMs.toFixed(2));
    cell(row, `${(h.max_us / 1000).toFixed(2)} ms`);
    cell(row, h.calls.toLocaleString());
  }
  const w = perf.writes;
  document.getElementById("sy-writes").textContent =
    `JSON file writes (background thread, never blocks the game): ${w.queued.toLocaleString()} queued, ` +
    `${w.written.toLocaleString()} written, ${syMB(w.bytes)}, ${(w.total_us / 1000).toFixed(0)} ms.`;
};
const syRenderModules = () => {
  const tbody = document.getElementById("sy-modules");
  tbody.replaceChildren();
  if (!syState.modules) return;
  const q = document.getElementById("sy-modules-filter").value.trim().toLowerCase();
  const hideWin = document.getElementById("sy-modules-game").checked;
  const shown = syState.modules.filter((m) =>
    (!hideWin || !/\\windows\\/i.test(m.path)) && (!q || `${m.name} ${m.path}`.toLowerCase().includes(q)));
  for (const m of shown) {
    const row = tbody.insertRow();
    cell(row, m.name);
    cell(row, syMB(m.size));
    cell(row, m.base, true);
    cell(row, m.path);
  }
  document.getElementById("sy-modules-status").textContent =
    `${shown.length} / ${syState.modules.length} DLL`;
};
const refreshSystem = async (withModules) => {
  if (syState.busy) return;
  syState.busy = true;
  const status = document.getElementById("sy-status");
  try {
    const qs = `since=${syState.lastMs}${withModules ? "&modules=1" : ""}`;
    const response = await authFetch(`/html/system?${qs}`, { cache: "no-store" });
    const d = await response.json();
    if (!response.ok) throw new Error(d.error || `HTTP ${response.status}`);
    syState.history.push(...(d.history || []));
    syState.gcs.push(...(d.gcs || []));
    if (syState.history.length) syState.lastMs = syState.history[syState.history.length - 1].ms;
    const cut = Date.now() - SY_WINDOW_MS - 10000;
    syState.history = syState.history.filter((s) => s.ms >= cut);
    syState.gcs = syState.gcs.filter((g) => g.ms >= cut);
    if (d.modules) { syState.modules = d.modules; syRenderModules(); }

    const m = d.memory || {};
    document.getElementById("sy-ws").textContent = syMB(m.working_set);
    syKv("sy-mem", [
      ["Private RAM", syMB(m.private)],
      ["Peak RAM", syMB(m.peak_working_set)],
      ["Page fault", (m.page_faults || 0).toLocaleString()],
    ]);
    const g = d.gc;
    document.getElementById("sy-gc").textContent = g ? `${syMB(g.used)} / ${syMB(g.heap)}` : "unreadable";
    const recent = syState.gcs.filter((x) => x.ms >= Date.now() - 60000);
    const lastGc = syState.gcs[syState.gcs.length - 1];
    syKv("sy-gc-kv", [
      ["Free in heap", g ? syMB(g.free) : "—"],
      ["GC runs seen (since monitoring began)",String(d.gc_count)],
      ["GC runs in the last minute", String(recent.length)],
      ["Last GC", lastGc ? `${formatTime(lastGc.ms)} · freed ${syMB(lastGc.freed)}` : "—"],
    ]);
    const last = syState.history[syState.history.length - 1];
    const main = (d.threads || []).find((t) => t.main);
    document.getElementById("sy-cpu").textContent = last ? `${last.cpu.toFixed(1)}%` : "—";
    syKv("sy-cpu-kv", [
      ["Cores", String(d.cpus)],
      ["Unity main thread", main && main.cpu != null ? `${main.cpu.toFixed(1)}% of one core` : "—"],
      ["Threads", String((d.threads || []).length)],
    ]);
    syRenderThreads(d.threads || []);
    syRenderPerf(d.perf, d.ms);
    const { max } = syDrawCharts();
    status.className = "status";
    status.textContent = `Updated ${formatTime(d.ms)} · sampled every ${d.sample_ms} ms · memory axis up to ${syMB(max)}` +
      ` · red mark = one GC (used heap dropped ≥ 512 KB)`;
  } catch (error) {
    status.className = "status error";
    status.textContent = `Cannot read: ${error.message}`;
  } finally {
    syState.busy = false;
  }
};
document.getElementById("sy-modules-load").addEventListener("click", () => refreshSystem(true));
document.getElementById("sy-modules-filter").addEventListener("input", syRenderModules);
document.getElementById("sy-modules-game").addEventListener("change", syRenderModules);
window.setInterval(() => {
  if (document.body.classList.contains("locked") || document.hidden) return;
  if (document.getElementById("panel-system").hidden) return;
  refreshSystem(false);
}, 1000);
