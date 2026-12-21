const ctState = { seq: 0, events: [], busy: false, snapTimer: null, snapping: false, last: null, snap: null };
const CT_FLAG_LABELS = {
  now_loading: "Now Loading",
  connecting: "Connecting",
  change_view: "View change",
  change_scene: "Scene change",
  change_hub_view: "Hub tab change",
  lock_all_canvas: "Lock all",
  lock_game_canvas: "Lock game canvas",
};
const CT_EVENT_LABELS = {
  screen: "Screen change", loading_start: "Loading start", loading_end: "Loading end",
  dialog_open: "Popup opened", dialog_close: "Popup closed", toast: "Toast",
  blocked: "Blocked", unblocked: "Unblocked", click: "Click", step: "Career step change",
};
const ctPart = (p) => (p ? `${p.name} (${p.id})` : "—");
const renderCtState = (s) => {
  ctState.last = s;
  ctState.busy = Boolean(s.busy);
  const screen = document.getElementById("ct-screen");
  screen.replaceChildren();
  for (const [label, value] of [
    ["Scene", ctPart(s.screen.scene)],
    ["View", ctPart(s.screen.view)],
    ["Nested", ctPart(s.screen.nested_view)],
    ["Career step", ctPart(s.screen.career_step)],
  ]) {
    if (value === "—" && (label === "Nested" || label === "Career step")) continue;
    const dt = document.createElement("dt");
    dt.textContent = label;
    const dd = document.createElement("dd");
    dd.textContent = value;
    screen.append(dt, dd);
  }
  const verdict = document.getElementById("ct-verdict");
  verdict.textContent = !s.ready
    ? (s.error ? `Not read yet: ${s.error}` : "Reading…")
    : s.busy ? "⏳ Loading: every button is locked"
      : s.blocked ? "⛔ Blocked by a popup"
        : "✅ Ready for input";
  const flags = document.getElementById("ct-flags");
  flags.replaceChildren();
  for (const [key, label] of Object.entries(CT_FLAG_LABELS)) {
    const chip = document.createElement("span");
    chip.className = `ct-flag${s.loading[key] ? " on" : ""}`;
    chip.textContent = label;
    flags.appendChild(chip);
  }
  const overlays = document.getElementById("ct-overlays");
  overlays.replaceChildren();
  for (const d of s.dialogs || []) {
    const row = document.createElement("div");
    row.className = "active-dialog";
    const title = document.createElement("div");
    title.className = "ad-title";
    title.textContent = d.title || "(no title)";
    const meta = document.createElement("div");
    meta.className = "ad-meta";
    meta.textContent = [d.source, [d.left_button, d.center_button, d.right_button].filter(Boolean).join(" · ")]
      .filter(Boolean).join(" · ");
    row.append(title, meta);
    overlays.appendChild(row);
  }
  if (s.last_toast && s.last_toast.age_ms < 10000) {
    const row = document.createElement("div");
    row.className = "active-dialog";
    row.textContent = `Toast (${Math.round(s.last_toast.age_ms / 1000)}s ago): ${s.last_toast.text}`;
    overlays.appendChild(row);
  }
  if (!overlays.childNodes.length) overlays.textContent = "No popup or toast.";
  if (Array.isArray(s.events) && s.events.length) {
    ctState.events.push(...s.events);
    ctState.events = ctState.events.slice(-200);
    const tbody = document.getElementById("ct-events");
    tbody.replaceChildren();
    for (const ev of ctState.events.slice().reverse()) {
      const row = tbody.insertRow();
      cell(row, String(ev.seq));
      cell(row, formatTime(ev.ms));
      cell(row, CT_EVENT_LABELS[ev.kind] || ev.kind);
      const d = ev.detail || {};
      cell(row, d.to !== undefined ? `${d.from || "—"} → ${d.to}`
        : d.title || d.text || d.target || (d.flags || []).join(", "));
    }
    if (s.events.some((e) => e.kind === "click")) ctState.lastInteract = Date.now();
    const changed = s.events.some((e) =>
      ["screen", "step", "dialog_open", "dialog_close", "loading_end", "click"].includes(e.kind));
    if (changed) ctScheduleSnap();
    if (s.events.some((e) => e.kind === "toast")) {
      window.clearTimeout(ctState.toastTimer);
      ctState.toastTimer = window.setTimeout(() => { ctState.toastTimer = null; ctScheduleSnap(); }, 3000);
    }
  }
  ctState.seq = s.seq;
  if (ctState.drawnBusy !== ctState.busy) { ctState.drawnBusy = ctState.busy; ctRenderStage(); }
};
const ctScheduleSnap = () => {
  if (!document.getElementById("ct-auto").checked) return;
  if (ctState.snapping) { ctState.pending = true; return; }
  window.clearTimeout(ctState.snapTimer);
  ctState.snapTimer = window.setTimeout(() => {
    if (ctState.busy) ctScheduleSnap();
    else ctSnapshot();
  }, 700);
};
const ctSnapshot = async () => {
  if (ctState.snapping) return;
  ctState.snapping = true;
  window.clearTimeout(ctState.toastTimer);
  ctState.toastTimer = null;
  const status = document.getElementById("ct-snap-status");
  status.className = "status";
  status.textContent = "Taking a UI snapshot…";
  try {
    const response = await authFetch("/html/controller/snapshot", { cache: "no-store" });
    const data = await response.json();
    if (!response.ok) throw new Error(data.error || `HTTP ${response.status}`);
    ctState.snap = data;
    ctShowHomeCamera(data.home_camera);
    const counts = {};
    for (const r of data.regions) counts[r.kind] = (counts[r.kind] || 0) + 1;
    const win = data.window && data.window.width ? ` · window ${data.window.width}×${data.window.height}` : "";
    status.textContent =
      `Captured at ${formatTime(data.captured_ms)}${win} · ${data.node_count} node · ${data.elapsed_ms} ms · ` +
      Object.entries(counts).map(([k, n]) => `${n} ${k}`).join(", ") + (data.truncated ? " · (truncated)" : "");
    ctRenderStage();
  } catch (error) {
    status.className = "status error";
    status.textContent = `Cannot take a snapshot: ${error.message}`;
  } finally {
    ctState.snapping = false;
    ctState.lastSnapEnd = Date.now();
    if (ctState.pending) { ctState.pending = false; ctScheduleSnap(); }
  }
};
document.getElementById("ct-copy-html").addEventListener("click", async () => {
  const status = document.getElementById("ct-snap-status");
  const stage = document.getElementById("ct-stage");
  if (!ctState.snap) {
    status.className = "status error";
    status.textContent = "No snapshot to copy yet.";
    return;
  }
  const css = [];
  for (const sheet of document.styleSheets) {
    let rules;
    try { rules = sheet.cssRules; } catch (error) { continue; }
    for (const rule of rules) if (rule.cssText.includes(".ct-")) css.push(rule.cssText);
  }
  const body = `<div class="ct-stage-wrap">${stage.outerHTML}</div>`;
  const html = `<!doctype html><html lang="vi"><head><meta charset="utf-8">`
    + `<meta name="viewport" content="width=device-width, initial-scale=1"><title>Controller snapshot</title>`
    + "<sty" + `le>body{margin:16px;background:#fff;font-family:system-ui,sans-serif}${css.join("\n")}</style>`
    + `</head><body>${body}</body></html>`;
  const kb = (n) => `${(n / 1024).toFixed(1)} KB`;
  const bytes = new TextEncoder().encode(html).length;
  const cssBytes = new TextEncoder().encode(css.join("\n")).length;
  let gz = "";
  try {
    const stream = new Blob([html]).stream().pipeThrough(new CompressionStream("gzip"));
    gz = ` · gzip ≈ ${kb((await new Response(stream).arrayBuffer()).byteLength)}`;
  } catch (error) {
  }
  const jsonBytes = new TextEncoder().encode(JSON.stringify(ctState.snap)).length;
  const sizes = `HTML ${kb(bytes)} (CSS ${kb(cssBytes)}, ${stage.querySelectorAll("*").length} elements)${gz}`
    + ` · original snapshot JSON ${kb(jsonBytes)}`;
  try {
    await navigator.clipboard.writeText(html);
    status.className = "status";
    status.textContent = `HTML copied: ${sizes}`;
  } catch (error) {
    status.className = "status error";
    status.textContent = `Copy failed (${error.message}). ${sizes}`;
  }
});
const CT_CAMERA_LABELS = { left: "Left (Jukebox)", center: "Center", right: "Right" };
const ctShowHomeCamera = (area) => {
  const box = document.getElementById("ct-home");
  box.hidden = !area;
  if (area) document.getElementById("ct-home-area").textContent = `Camera: ${CT_CAMERA_LABELS[area] || area}`;
};
document.getElementById("ct-home").addEventListener("click", async (event) => {
  const button = event.target.closest("button[data-dir]");
  if (!button) return;
  const status = document.getElementById("ct-snap-status");
  ctState.lastInteract = Date.now();
  status.className = "status";
  status.textContent = "Swiping the camera…";
  try {
    const data = await traceControl("/html/controller/home-swipe", { dir: Number(button.dataset.dir) });
    ctShowHomeCamera(data.area);
    status.textContent = `Swiped, camera: ${CT_CAMERA_LABELS[data.area] || data.area || "?"}. Taking a new snapshot…`;
    ctScheduleSnap();
  } catch (error) {
    status.className = "status error";
    status.textContent = `Swipe failed: ${error.message}`;
  }
});
const ctScroll = new Map();
const ctAct = async (r, kind, value) => {
  const status = document.getElementById("ct-snap-status");
  const names = r.path.split("/").slice(1);
  if (!Array.isArray(r.ip) || names.length !== r.ip.length) {
    status.className = "status error";
    status.textContent = "This area has no path to act on (take a new snapshot).";
    return;
  }
  ctState.lastInteract = Date.now();
  status.className = "status";
  status.textContent = `${kind}:${r.label || names[names.length - 1]}…`;
  try {
    const body = { canvas: r.canvas, ip: r.ip, names, kind };
    if (value !== undefined) body.value = value;
    const data = await traceControl("/html/controller/action", body);
    status.textContent = `${kind} done: ${data.done}. Taking a new snapshot…`;
    ctScheduleSnap();
  } catch (error) {
    status.className = "status error";
    status.textContent = `${kind} failed: ${error.message}`;
  }
};
const renderStage = (stage, snap, opts) => {
  const { showText = true, showFrame = true, busy = false, onAct = null, scroll = null, numbers = null } = opts || {};
  if (scroll) for (const el of stage.querySelectorAll(".ct-clip")) scroll.set(el.dataset.key, [el.scrollLeft, el.scrollTop]);
  stage.replaceChildren();
  if (snap) {
    const layout = snap.layout || {};
    const clips = snap.clips || [];
    const inter = (a, b) => {
      if (!a || !b) return null;
      const x0 = Math.max(a[0], b[0]), y0 = Math.max(a[1], b[1]);
      const x1 = Math.min(a[0] + a[2], b[0] + b[2]), y1 = Math.min(a[1] + a[3], b[1] + b[3]);
      return x1 > x0 && y1 > y0 ? [x0, y0, x1 - x0, y1 - y0] : null;
    };
    const rectOf = (o) => [o.x, o.y, o.w, o.h];
    const areaRect = (name) => (Array.isArray(layout[name]) ? layout[name] : [0, 0, 1, 1]);
    const visRect = (r) => {
      let v = inter(rectOf(r), areaRect(r.area));
      if (v && r.clip != null && clips[r.clip]) v = inter(v, rectOf(clips[r.clip]));
      return v;
    };
    const place = (el, rect, base) => {
      const [bx, by, bw, bh] = base;
      el.style.left = `${(((rect[0] - bx) / bw) * 100).toFixed(3)}%`;
      el.style.top = `${(((rect[1] - by) / bh) * 100).toFixed(3)}%`;
      el.style.width = `${((rect[2] / bw) * 100).toFixed(3)}%`;
      el.style.height = `${((rect[3] / bh) * 100).toFixed(3)}%`;
    };
    const STAGE = [0, 0, 1, 1];
    for (const [key, label] of [["left", "Left strip"], ["game", "Game UI"], ["side", "Side buttons"],
      ["full", "Landscape (whole window)"]]) {
      const a = layout[key];
      if (!Array.isArray(a) || a[2] <= 0) continue;
      const box = document.createElement("div");
      box.className = `ct-area ${key}`;
      place(box, a, STAGE);
      const tag = document.createElement("span");
      tag.className = "ct-area-tag";
      tag.textContent = label;
      box.appendChild(tag);
      stage.appendChild(box);
    }
    const made = new Map();
    const container = (cid) => {
      if (cid == null || !clips[cid]) return { el: stage, base: STAGE };
      if (made.has(cid)) return made.get(cid);
      const c = clips[cid];
      const parent = container(c.parent);
      const el = document.createElement("div");
      el.className = "ct-clip";
      el.dataset.key = `${c.canvas}:${cid}`;
      const base = rectOf(c);
      place(el, base, parent.base);
      parent.el.appendChild(el);
      const sc = c.scroll;
      if (sc && (sc.vertical || sc.horizontal) && !busy && onAct) {
        const bar = document.createElement("div");
        bar.className = `ct-scrollbar ${sc.vertical ? "v" : "h"}`;
        place(bar, base, parent.base);
        const steps = sc.vertical
          ? [["⤒", -100, "To start"], ["▲", -1, "Page up"], ["▼", 1, "Page down"], ["⤓", 100, "To end"]]
          : [["⇤", -100, "To start"], ["◀", -1, "Page left"], ["▶", 1, "Page right"], ["⇥", 100, "To end"]];
        for (const [text, pages, title] of steps) {
          const b = document.createElement("button");
          b.type = "button";
          b.textContent = text;
          b.title = `${title} (scrolls in the game)`;
          b.addEventListener("click", (event) => {
            event.stopPropagation();
            onAct({ ...sc, label: sc.path.split("/").pop() }, "scroll", pages);
          });
          bar.appendChild(b);
        }
        if (typeof sc.pos === "number") {
          const pos = document.createElement("span");
          pos.textContent = `${Math.round((sc.vertical ? 1 - sc.pos : sc.pos) * 100)}%`;
          bar.appendChild(pos);
        }
        parent.el.appendChild(bar);
      }
      const entry = { el, base };
      made.set(cid, entry);
      return entry;
    };
    const isBigTap = (r) => {
      if (r.label || !["button", "selectable"].includes(r.kind)) return false;
      const a = areaRect(r.area);
      const v = visRect(r);
      return Boolean(v) && a[2] * a[3] > 0 && (v[2] * v[3]) / (a[2] * a[3]) >= 0.6;
    };
    const isBlocker = (r) => isBigTap(r) && /InputBlock|Blocker/i.test(r.path.split("/").pop());
    const blockers = [];
    snap.regions.forEach((r, i) => { if (isBlocker(r)) blockers.push(i); });
    const panelFor = (bi) => {
      const b = visRect(snap.regions[bi]);
      const next = blockers.find((j) => j > bi) ?? snap.regions.length;
      let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
      for (let j = bi + 1; j < next; j++) {
        const r = snap.regions[j];
        if (r.canvas !== snap.regions[bi].canvas) continue;
        const v = visRect(r);
        if (!v) continue;
        x0 = Math.min(x0, v[0]); y0 = Math.min(y0, v[1]);
        x1 = Math.max(x1, v[0] + v[2]); y1 = Math.max(y1, v[1] + v[3]);
      }
      if (!Number.isFinite(x0)) return null;
      const pad = 0.004;
      return inter([x0 - pad, y0 - pad, x1 - x0 + 2 * pad, y1 - y0 + 2 * pad], b);
    };
    const lastBlockerOf = {};
    for (const i of blockers) lastBlockerOf[snap.regions[i].area] = i;
    snap.regions.forEach((r, i) => {
      if (r.w <= 0 || r.h <= 0) return;
      if (isBlocker(r)) {
        const veil = document.createElement("div");
        veil.className = "ct-r blocker";
        place(veil, visRect(r), STAGE);
        veil.title = `Popup blocker · ${r.canvas}/${r.path}`;
        stage.appendChild(veil);
        const p = panelFor(i);
        if (p) {
          const panel = document.createElement("div");
          panel.className = "ct-r panel";
          place(panel, p, STAGE);
          stage.appendChild(panel);
        }
        return;
      }
      if (r.kind === "text" && !showText) return;
      if (r.kind === "frame" && !showFrame) return;
      if (r.clip == null && !visRect(r)) return;
      const covered = lastBlockerOf[r.area] !== undefined && i < lastBlockerOf[r.area];
      const isAct = !["text", "frame"].includes(r.kind);
      const usable = isAct && r.interactable && !covered && !busy && Boolean(onAct);
      const el = document.createElement("div");
      el.className = `ct-r ${isAct ? `act ${r.kind}` : r.kind}${isAct && !r.interactable ? " off" : ""}`
        + (covered ? " covered" : "") + (usable ? " usable" : "") + (isBigTap(r) ? " tap" : "");
      const { el: parent, base } = container(r.clip);
      place(el, isBigTap(r) && r.clip == null ? visRect(r) : rectOf(r), base);
      const areaLabel = { side: "side buttons", game: "game", left: "left strip", full: "whole window" }[r.area] || r.area;
      el.title = `${r.kind} · ${areaLabel}${covered ? " · covered by a popup" : ""}${isAct && !r.interactable ? " · locked" : ""}`
        + ` · ${r.canvas}/${r.path}${r.label ? `\n${r.label}` : ""}`;
      const plain = r.label || (isAct ? r.path.split("/").pop().replace(/\(Clone\)$/, "") : "");
      const num = numbers && numbers.get(i);
      const name = num ? `[${num}] ${plain}` : plain;
      if (num) el.title = `[${num}] ${el.title}`;
      if (isAct && !r.label) el.classList.add("noname");
      if (r.kind === "slider") {
        const range = document.createElement("input");
        range.type = "range";
        range.min = r.min ?? 0;
        range.max = r.max ?? 1;
        range.step = r.whole ? 1 : "any";
        range.value = r.value ?? 0;
        range.disabled = !usable;
        range.title = `${el.title}\nValue: ${r.value}`;
        range.addEventListener("change", () => onAct(r, "set_value", Number(range.value)));
        el.appendChild(range);
      } else if (r.kind === "input") {
        const box = document.createElement("input");
        box.type = "text";
        box.value = r.text ?? "";
        box.placeholder = name;
        box.disabled = !usable;
        box.addEventListener("keydown", (e) => { if (e.key === "Enter") box.blur(); });
        box.addEventListener("change", () => onAct(r, "set_text", box.value));
        el.appendChild(box);
      } else if (r.kind === "toggle") {
        const mark = r.radio ? (r.is_on ? "◉" : "○") : (r.is_on ? "☑" : "☐");
        el.textContent = `${mark} ${name}`;
        if (r.is_on) el.classList.add("on");
        if (usable) el.addEventListener("click", () => onAct(r, "toggle"));
      } else {
        if (r.kind !== "frame") el.textContent = isBigTap(r) ? `👆 Full-screen tap ${name}` : name;
        if (usable) el.addEventListener("click", () => onAct(r, "click"));
      }
      parent.appendChild(el);
    });
    if (scroll) {
      for (const el of stage.querySelectorAll(".ct-clip")) {
        const pos = scroll.get(el.dataset.key);
        if (pos) { el.scrollLeft = pos[0]; el.scrollTop = pos[1]; }
      }
    }
  }
};
const ctRenderStage = () => {
  const stage = document.getElementById("ct-stage");
  renderStage(stage, ctState.snap, {
    showText: document.getElementById("ct-show-text").checked,
    showFrame: document.getElementById("ct-show-frame").checked,
    busy: ctState.busy,
    onAct: ctAct,
    scroll: ctScroll,
  });
  if (ctState.busy) {
    const veil = document.createElement("div");
    veil.className = "ct-loading";
    const flags = ctState.last ? Object.keys(CT_FLAG_LABELS).filter((k) => ctState.last.loading[k]) : [];
    veil.textContent = `LOADING… (${flags.map((k) => CT_FLAG_LABELS[k]).join(", ")})`;
    stage.appendChild(veil);
  }
};
const refreshController = async () => {
  try {
    const response = await authFetch(`/html/controller/state?since=${ctState.seq}`, { cache: "no-store" });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const s = await response.json();
    if (s.seq < ctState.seq) { ctState.seq = 0; ctState.events = []; }
    renderCtState(s);
  } catch (error) {
    document.getElementById("ct-verdict").textContent = `Cannot read the state: ${error.message}`;
  }
};
document.getElementById("ct-snap").addEventListener("click", ctSnapshot);
document.getElementById("ct-show-text").addEventListener("change", ctRenderStage);
document.getElementById("ct-show-frame").addEventListener("change", ctRenderStage);
let ctTimer = null;
const ctTick = () => {
  if (document.body.classList.contains("locked")) return;
  if (document.getElementById("panel-controller").hidden) return;
  refreshController();
  if (!ctState.snap && !ctState.snapping && ctState.last && ctState.last.ready && !ctState.busy
      && document.getElementById("ct-auto").checked) ctSnapshot();
};
ctTimer = window.setInterval(ctTick, 700);
const CT_REALTIME_MIN_MS = 400;
const ctRealtimeMs = () => {
  const v = Number(document.getElementById("ct-realtime-ms").value);
  return Number.isFinite(v) ? Math.max(CT_REALTIME_MIN_MS, v) : 500;
};
document.getElementById("ct-realtime-ms").addEventListener("change", (event) => {
  event.target.value = String(ctRealtimeMs());
});
window.setInterval(() => {
  const box = document.getElementById("ct-realtime");
  if (!box || !box.checked || document.hidden) return;
  const now = Date.now();
  if (ctState.snapping || ctState.pending || ctState.busy) return;
  if (now - (ctState.lastInteract || 0) < 3000) return;
  if (now - (ctState.lastSnapEnd || 0) < ctRealtimeMs()) return;
  ctSnapshot();
}, 100);
