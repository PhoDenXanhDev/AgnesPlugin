let mouseData = null;
let mouseScanning = false;
let mouseLastKey = null;
let mouseAutoTimer = null;

const msEl = (id) => document.getElementById(id);
const msShort = (name) => (name || "").replace(/^Gallop\./, "");
const msHandlerText = (h) => {
  const fn = `${msShort(h.class)}.${h.method || "?"}`;
  const parts = [fn];
  if (h.event && h.event !== "click") parts.push(`[${h.event}]`);
  if (h.source === "persistent") parts.push("[prefab]");
  if (h.target && h.target !== h.class) parts.push(`on ${msShort(h.target)}`);
  if (h.closure_this) parts.push(`this=${msShort(h.closure_this)}`);
  if (h.rva) parts.push(h.rva);
  if (h.via && h.via.length) parts.push(`via ${h.via.map((v) => `${msShort(v.class)}.${v.method}`).join(" > ")}`);
  return parts.join(" ");
};
const msOwnerText = (o) => `${msShort(o.class)}.${o.field}`;
const MS_KINDS = {
  view: "Screen change",
  dialog_open: "Opens popup",
  dialog_close: "Closes popup",
  request: "Request",
  sequence: "Sequence",
  dialog_ref: "Related popup",
  callback: "Callback",
};
const msEffectText = (e) =>
  `${MS_KINDS[e.kind] || e.kind}: ${e.label}` +
  (e.args && e.args.length ? ` (${e.args.join(", ")})` : "") +
  (e.later ? " [sau]" : "");
const msTreeText = (nodes, depth = 0) => {
  const lines = [];
  for (const n of nodes || []) {
    const bits = [n.label];
    if (n.kind) bits.push(`[${MS_KINDS[n.kind] || n.kind}]`);
    if (n.args && n.args.length) bits.push(`(${n.args.join(", ")})`);
    if (n.note) bits.push(`— ${n.note}`);
    if (n.indirect) bits.push(`· ${n.indirect} indirect calls`);
    if (n.cold_slots) bits.push(`· ${n.cold_slots} uninitialised metadata slots`);
    if (n.truncated) bits.push("· (truncated)");
    lines.push(`${"  ".repeat(depth)}${depth ? "└ " : ""}${bits.join(" ")}`);
    lines.push(...msTreeText(n.children, depth + 1));
  }
  return lines;
};

const msVisible = () => {
  if (!mouseData) return [];
  const onlyActive = msEl("ms-active").checked;
  const onlyHandled = msEl("ms-handled").checked;
  const onlyEffects = msEl("ms-effects").checked;
  const q = msEl("ms-filter").value.trim().toLowerCase();
  return mouseData.buttons.filter((b) => {
    if (onlyActive && !b.active) return false;
    if (onlyHandled && !(b.handlers && b.handlers.length)) return false;
    if (onlyEffects && !(b.effects && b.effects.length)) return false;
    if (!q) return true;
    const hay = [
      b.label, b.class, b.path, b.canvas,
      ...(b.owners || []).map(msOwnerText),
      ...(b.handlers || []).map(msHandlerText),
      ...(b.effects || []).map(msEffectText),
    ].join(" ").toLowerCase();
    return hay.includes(q);
  });
};

const msRender = () => {
  const rows = msEl("ms-rows");
  rows.textContent = "";
  const list = msVisible();
  msEl("ms-empty").hidden = list.length > 0;
  if (!mouseData) {
    msEl("ms-empty").textContent = "Not scanned yet.";
    return;
  }
  msEl("ms-empty").textContent = "No button matches the filter.";
  for (const b of list) {
    const tr = document.createElement("tr");
    if (!b.active || b.interactable === false) tr.className = "ms-off";

    const idTd = document.createElement("td");
    idTd.textContent = b.id;
    tr.appendChild(idTd);

    const btnTd = document.createElement("td");
    const label = document.createElement("span");
    label.className = "ms-label";
    label.textContent = b.label || "(no text)";
    btnTd.appendChild(label);
    const meta = document.createElement("span");
    meta.className = "ms-sub";
    const flags = [];
    if (!b.active) flags.push("inactive");
    if (b.interactable === false) flags.push("not interactable");
    if (b.enabled === false) flags.push("component disabled");
    meta.textContent = `${msShort(b.class)} · ${b.canvas}${flags.length ? " · " + flags.join(", ") : ""}`;
    btnTd.appendChild(meta);
    tr.appendChild(btnTd);

    const ownTd = document.createElement("td");
    if (b.owners && b.owners.length) {
      for (const o of b.owners) {
        const c = document.createElement("code");
        c.className = "ms-handler";
        c.textContent = msOwnerText(o);
        if (o.declared_in && o.declared_in !== o.class) c.title = `declared in ${o.declared_in}`;
        ownTd.appendChild(c);
      }
    } else {
      ownTd.textContent = "-";
    }
    tr.appendChild(ownTd);

    const hTd = document.createElement("td");
    if (b.handlers && b.handlers.length) {
      for (const h of b.handlers) {
        const box = document.createElement("span");
        box.className = "ms-handler";
        if (h.event && h.event !== "click") {
          const tag = document.createElement("span");
          tag.className = "ms-tag";
          tag.textContent = h.event;
          box.appendChild(tag);
        }
        if (h.source === "persistent") {
          const tag = document.createElement("span");
          tag.className = "ms-tag";
          tag.textContent = "prefab";
          box.appendChild(tag);
        }
        const fn = document.createElement("code");
        fn.textContent = `${msShort(h.class)}.${h.method || "?"}`;
        box.appendChild(fn);
        const sub = document.createElement("span");
        sub.className = "ms-sub";
        const bits = [];
        if (h.target && h.target !== h.class) bits.push(`target ${msShort(h.target)}`);
        if (h.closure_this) bits.push(`this = ${msShort(h.closure_this)}`);
        if (h.rva) bits.push(`RVA ${h.rva}`);
        if (h.via && h.via.length) bits.push(`via ${h.via.map((v) => `${msShort(v.class)}.${v.method}`).join(" › ")}`);
        sub.textContent = bits.join(" · ");
        if (bits.length) box.appendChild(sub);
        hTd.appendChild(box);
      }
    } else {
      hTd.textContent = "-";
    }
    tr.appendChild(hTd);

    const eTd = document.createElement("td");
    if (b.effects && b.effects.length) {
      for (const e of b.effects) {
        const line = document.createElement("span");
        line.className = `ms-effect ms-kind-${e.kind}`;
        line.textContent = msEffectText(e);
        eTd.appendChild(line);
      }
    } else {
      eTd.textContent = b.trace ? "none found" : "-";
    }
    if (b.trace && b.trace.length) {
      const det = document.createElement("details");
      const sum = document.createElement("summary");
      sum.textContent = "Call tree";
      det.appendChild(sum);
      const pre = document.createElement("pre");
      pre.className = "ms-tree";
      pre.textContent = msTreeText(b.trace).join("\n");
      det.appendChild(pre);
      eTd.appendChild(det);
    }
    tr.appendChild(eTd);

    const pTd = document.createElement("td");
    const p = document.createElement("code");
    p.className = "ms-path";
    p.textContent = b.path;
    pTd.appendChild(p);
    tr.appendChild(pTd);

    rows.appendChild(tr);
  }
  const shown = list.length;
  msEl("ms-status").textContent =
    `${shown}/${mouseData.button_count} buttons · ${mouseData.with_handler} with a handler · ` +
    `${mouseData.with_effects || 0} with effects · ` +
    (mouseData.trace_skipped ? `${mouseData.trace_skipped} buttons not traced in time · ` : "") +
    `${mouseData.node_count} node · ${mouseData.elapsed_ms} ms` +
    (mouseData.truncated ? " · truncated" : "");
};

let mouseMapTimer = null;
const msRenderMap = () => {
  const m = (mouseData && mouseData.code_map) || { state: "idle" };
  const box = msEl("ms-map");
  if (m.state === "ready") {
    box.textContent = `Method table: ${m.methods} methods (built in ${Math.round((m.elapsed_ms || 0) / 100) / 10} s).`;
  } else if (m.state === "building") {
    box.textContent =
      `Building the method table: ${m.classes_done || 0}/${m.classes_total || "?"} classes, ${m.methods || 0} methods… ` +
      "the Effects column fills in when done (rescans by itself).";
    if (mouseMapTimer === null) {
      mouseMapTimer = window.setTimeout(() => {
        mouseMapTimer = null;
        mouseScan();
      }, 3000);
    }
  } else if (m.state === "error") {
    box.textContent = `Cannot build the method table: ${m.error || "error"} (scan again to retry).`;
  } else {
    box.textContent = "";
  }
};

const msRenderScreen = () => {
  if (!mouseData) return;
  msRenderMap();
  const screen = (mouseData.screen || []).join(" · ") || "(unknown screen)";
  const dialogs = (mouseData.dialogs || [])
    .map((d) => `#${d.id} ${d.title || "(no title)"} [${d.source}]`)
    .join(", ");
  msEl("ms-screen").textContent =
    `Scanned at ${formatTime(mouseData.captured_ms)} · ${screen}` + (dialogs ? ` · popup: ${dialogs}` : "");
};

const mouseScan = async () => {
  if (mouseScanning) return;
  mouseScanning = true;
  msEl("ms-scan").disabled = true;
  msEl("ms-status").textContent = "Scanning…";
  try {
    const response = await authFetch("/html/mouse/scan", { cache: "no-store" });
    if (!response.ok) {
      let message = `HTTP ${response.status}`;
      try {
        const body = await response.json();
        if (body && body.error) message = body.error;
      } catch (error) {
      }
      throw new Error(message);
    }
    mouseData = await response.json();
    msRenderScreen();
    msRender();
  } catch (error) {
    msEl("ms-status").textContent = `Scan failed: ${error.message}`;
  } finally {
    mouseScanning = false;
    msEl("ms-scan").disabled = false;
  }
};

const msCopyText = () =>
  msVisible()
    .map((b) => {
      const owners = (b.owners || []).map(msOwnerText).join(", ") || "-";
      const handlers = (b.handlers || []).map(msHandlerText).join(" | ") || "-";
      const flags = `${b.active ? "" : " (inactive)"}${b.interactable === false ? " (locked)" : ""}`;
      const effects = (b.effects || []).map(msEffectText).join(" | ") || "-";
      const tree = b.trace && b.trace.length ? "\n" + msTreeText(b.trace, 2).join("\n") : "";
      return `[${b.id}] ${b.label || "(no text)"}${flags}\n  owner: ${owners}\n  handler: ${handlers}\n  effects: ${effects}\n  ${b.canvas}: ${b.path}${tree}`;
    })
    .join("\n");

msEl("ms-scan").addEventListener("click", mouseScan);
msEl("ms-active").addEventListener("change", msRender);
msEl("ms-handled").addEventListener("change", msRender);
msEl("ms-effects").addEventListener("change", msRender);
msEl("ms-filter").addEventListener("input", msRender);
msEl("ms-copy").addEventListener("click", (event) => {
  const head = mouseData ? `${(mouseData.screen || []).join(" · ")}\n` : "";
  copyValue(head + msCopyText(), event.currentTarget);
});
msEl("ms-copy-json").addEventListener("click", (event) =>
  copyValue(JSON.stringify(mouseData || {}, null, 2), event.currentTarget));

const refresh = async () => {
  const status = msEl("status");
  try {
    const response = await authFetch("/html/controller/state?since=999999999", { cache: "no-store" });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const state = await response.json();
    const lines = (state.screen && state.screen.lines) || [];
    const dialogs = (state.dialogs || []).map((d) => d.id);
    status.textContent = lines.join(" · ") || "Connected";
    const key = JSON.stringify([lines, dialogs]);
    if (key !== mouseLastKey) {
      mouseLastKey = key;
      if (msEl("ms-auto").checked) {
        if (mouseAutoTimer !== null) window.clearTimeout(mouseAutoTimer);
        mouseAutoTimer = window.setTimeout(() => {
          mouseAutoTimer = null;
          if (!state.busy) mouseScan();
        }, 1200);
      }
    }
  } catch (error) {
    status.textContent = `Cannot read the state: ${error.message}`;
  }
};
startSession();
