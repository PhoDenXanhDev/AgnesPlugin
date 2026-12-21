let dtSelectedId = null;
let dtSelectedJson = "";
let dtSignature = "";
const setDtStatus = (text, error) => {
  const el = document.getElementById("dt-status");
  el.className = error ? "status error" : "status";
  el.textContent = text;
};
const dtComps = (node) => (Array.isArray(node.components) ? node.components : []);
const dtKind = (node) => {
  for (const c of dtComps(node)) {
    if (c.interactable === undefined || typeof c.type !== "string") continue;
    if (c.type.includes("InputField")) return { kind: "input", comp: c };
    if (c.type.includes("Toggle") && typeof c.is_on === "boolean") return { kind: "toggle", comp: c };
    if (c.type.includes("Slider") && typeof c.value === "number") return { kind: "slider", comp: c };
    if (c.type.includes("Button")) return { kind: "button", comp: c };
  }
  return null;
};
let dtSelectedOpen = false;
const dtOpenById = new Map();
const DT_DANGER = /delete|purchase|buy|confirm|transfer|reset|remove|xóa|xác nhận|削除|購入|確認|リセット/i;
const dtMakeActionable = (el, kind, path, names, label) => {
  if (!dtSelectedOpen || kind.comp.interactable === false || !path.length) return;
  el.classList.add("dt-act");
  el.tabIndex = 0;
  el.setAttribute("role", "button");
  const name = label || names[names.length - 1];
  const run = (event) => {
    event.stopPropagation();
    if (kind.kind === "input") {
      const text = window.prompt(`Text for "${name}":`, kind.comp.text || "");
      if (text !== null) dtDoAction("set_text", path, names, name, text);
    } else if (kind.kind === "slider") {
      const { min = 0, max = 1, value = 0, whole_numbers: whole } = kind.comp;
      const input = window.prompt(
        `Value for "${name}" (${min} to ${max}${whole ? ", whole number" : ""}):`, String(value));
      if (input === null) return;
      const number = Number(input.replace(",", "."));
      if (!Number.isFinite(number)) {
        setDtStatus(`"${input}" is not a number.`, true);
        return;
      }
      dtDoAction("set_value", path, names, name, number);
    } else {
      dtDoAction(kind.kind === "toggle" ? "toggle" : "click", path, names, name);
    }
  };
  el.addEventListener("click", run);
  el.addEventListener("keydown", (event) => {
    if (event.key === "Enter" || event.key === " ") { event.preventDefault(); run(event); }
  });
};
let dtActionBusy = false;
const DT_VERB = { click: "click", toggle: "toggle", set_text: "set text", set_value: "set value" };
const dtDoAction = async (kind, path, names, label, value) => {
  if (dtActionBusy || dtSelectedId === null) return;
  const text = (label || "").trim();
  if (kind === "click" && (DT_DANGER.test(text) || DT_DANGER.test(names.join("/")))) {
    if (!window.confirm(`Press "${text}" in the game?\nThis may not be undoable.`)) return;
  }
  dtActionBusy = true;
  const fromId = dtSelectedId;
  const verb = DT_VERB[kind] || kind;
  setDtStatus(`${verb} "${text}"…`);
  try {
    const body = { id: fromId, kind, path, names };
    if (value !== undefined) body.value = value;
    const data = await traceControl("/html/dialog-trace/action", body);
    setDtStatus(`${verb} done: ${data.done}. Capturing again…`);
    for (let attempt = 0; attempt < 8; attempt++) {
      await new Promise((resolve) => window.setTimeout(resolve, 500));
      const response = await authFetch("/html/dialog-trace", { cache: "no-store" });
      if (!response.ok) continue;
      const list = await response.json();
      renderDialogTrace(list);
      const next = (list.records || []).filter((r) => r.id > fromId && r.action).pop();
      if (next) {
        await showDtDetail(next.id);
        setDtStatus(`${verb} done: ${data.done}. New capture #${next.id}.`);
        break;
      }
    }
  } catch (error) {
    setDtStatus(`Action failed: ${error.message}`, true);
  } finally {
    dtActionBusy = false;
  }
};
const dtVisible = (node) => node && node.active !== false && node.name !== "InputBlock";
const dtHasContent = (node) => {
  if (!dtVisible(node)) return false;
  if (node.__has !== undefined) return node.__has;
  const own = dtKind(node) || dtComps(node).some((c) => typeof c.text === "string" && c.text.trim());
  node.__has = Boolean(own) || (node.children || []).some(dtHasContent);
  return node.__has;
};
let dtDefaultColor = "";
const dtRawColor = (rgba) => {
  if (!Array.isArray(rgba) || rgba.length < 3) return "";
  const [r, g, b] = rgba.map((v) => Math.max(0, Math.min(1, Number(v) || 0)));
  if (Math.max(r, g, b) - Math.min(r, g, b) < 0.18) return "";
  return `rgb(${Math.round(r * 255)}, ${Math.round(g * 255)}, ${Math.round(b * 255)})`;
};
const dtCssColor = (rgba) => {
  const color = dtRawColor(rgba);
  return color === dtDefaultColor ? "" : color;
};
const dtPickDefaultColor = (tree) => {
  const counts = new Map();
  const visit = (node) => {
    if (!dtVisible(node)) return;
    for (const c of dtComps(node)) {
      if (typeof c.text === "string" && c.text.trim()) {
        const color = dtRawColor(c.color);
        counts.set(color, (counts.get(color) || 0) + 1);
      }
    }
    (node.children || []).forEach(visit);
  };
  visit(tree);
  let best = "";
  let max = 0;
  for (const [color, n] of counts) if (n > max) [best, max] = [color, n];
  return best;
};
const dtRichText = (text, baseColor) => {
  const span = document.createElement("span");
  span.className = "dt-f-text";
  if (baseColor) span.style.color = baseColor;
  const stack = [];
  const re = /<(\/?)([a-zA-Z]+)(?:=([^>]*))?>/g;
  let last = 0;
  const push = (s) => {
    if (!s) return;
    const part = document.createElement("span");
    part.textContent = s;
    if (stack.length) part.style.color = stack[stack.length - 1];
    span.appendChild(part);
  };
  for (let m; (m = re.exec(text));) {
    push(text.slice(last, m.index));
    last = re.lastIndex;
    if (m[2].toLowerCase() !== "color") continue;
    if (m[1]) stack.pop();
    else {
      const value = (m[3] || "").replace(/["']/g, "").trim();
      stack.push(/^#?[0-9a-fA-F]{3,8}$/.test(value) ? (value.startsWith("#") ? value : `#${value}`) : value);
    }
  }
  push(text.slice(last));
  return span;
};
const dtFmt = (n) => (Number.isInteger(n) ? String(n) : Number(n).toFixed(2));
const dtPathOk = (idx) => idx.every((i) => Number.isInteger(i));
const dtRender = (node, path, idx = [], names = []) => {
  if (!dtHasContent(node)) return null;
  const here = path ? `${path}/${node.name}` : node.name;
  const kind = dtKind(node);
  const texts = dtComps(node).filter((c) => typeof c.text === "string" && c.text.trim() && !(c.interactable !== undefined && c.type.includes("InputField")));
  const children = (node.children || [])
    .map((c) => dtRender(c, here, [...idx, c.i], [...names, c.name]))
    .filter(Boolean);
  if (!kind && !texts.length && children.length === 1) return children[0];
  const el = document.createElement("div");
  el.className = "dt-f-node";
  el.title = here;
  const types = dtComps(node).map((c) => c.type || "");
  if (types.some((t) => t.includes("HorizontalLayoutGroup"))) el.classList.add("row");
  else if (types.some((t) => t.includes("GridLayoutGroup"))) el.classList.add("grid");
  if (kind && (kind.kind === "button" || kind.kind === "toggle")) {
    el.classList.add("dt-f-btn");
    if (kind.comp.interactable === false) el.classList.add("off");
    if (kind.kind === "toggle") {
      const box = document.createElement("span");
      box.className = "dt-f-tag";
      box.textContent = kind.comp.is_on ? "☑ ON" : "☐ OFF";
      el.appendChild(box);
    }
  }
  if (kind && kind.kind === "input") {
    el.classList.add("dt-f-input");
    const value = typeof kind.comp.text === "string" && kind.comp.text ? kind.comp.text : " ";
    el.appendChild(dtRichText(value, ""));
  }
  for (const c of texts) el.appendChild(dtRichText(c.text, dtCssColor(c.color)));
  for (const child of children) el.appendChild(child);
  if (kind && kind.kind === "slider") {
    el.classList.add("dt-f-input");
    const { min = 0, max = 1, value = 0 } = kind.comp;
    const tag = document.createElement("span");
    tag.className = "dt-f-tag";
    tag.textContent = `⟷ ${dtFmt(value)} (${dtFmt(min)}–${dtFmt(max)})`;
    el.appendChild(tag);
  }
  if (kind && dtPathOk(idx)) {
    dtMakeActionable(el, kind, idx, names, el.textContent.replace(/[☑☐]\s*(ON|OFF)/, "").trim());
  }
  if (kind && kind.kind === "button" && !el.textContent.trim()) {
    const sprite = dtComps(node).map((c) => c.sprite).find(Boolean);
    const tag = document.createElement("span");
    tag.className = "dt-f-tag";
    tag.textContent = `[${sprite || node.name}]`;
    el.appendChild(tag);
  }
  return el;
};
const renderDialogForm = (data) => {
  const host = document.getElementById("dt-form");
  host.replaceChildren();
  const frame = document.createElement("div");
  frame.className = "dt-f-frame";
  const head = document.createElement("div");
  head.className = "dt-f-head";
  head.textContent = [data.dialog_class, data.contents_class].filter(Boolean).join(" · ");
  frame.appendChild(head);
  dtDefaultColor = data.tree ? dtPickDefaultColor(data.tree) : "";
  const body = data.tree ? dtRender(data.tree, "") : null;
  if (body) frame.appendChild(body);
  else {
    const empty = document.createElement("p");
    empty.className = "dt-f-tag";
    empty.textContent = "No visible text, button or input.";
    frame.appendChild(empty);
  }
  host.appendChild(frame);
};
const collectNodeTexts = (node, out) => {
  if (!dtVisible(node)) return;
  for (const c of dtComps(node)) if (typeof c.text === "string" && c.text.trim()) out.push(c.text.trim());
  for (const child of node.children || []) collectNodeTexts(child, out);
};
const dtRectOk = (r) => Array.isArray(r) && r.length === 4 && r[2] - r[0] > 1e-6 && r[3] - r[1] > 1e-6;
const renderDialogLayout = (data) => {
  const host = document.getElementById("dt-layout");
  host.replaceChildren();
  const items = [];
  const intersect = (a, b) => {
    const r = [Math.max(a[0], b[0]), Math.max(a[1], b[1]), Math.min(a[2], b[2]), Math.min(a[3], b[3])];
    return r[2] > r[0] && r[3] > r[1] ? r : null;
  };
  const area = (r) => (r[2] - r[0]) * (r[3] - r[1]);
  const visit = (node, path, inButton, mask, idx = [], names = []) => {
    if (!dtVisible(node)) return;
    const here = path ? `${path}/${node.name}` : node.name;
    const kind = dtKind(node);
    let rect = dtRectOk(node.rect) ? node.rect : null;
    if (rect && mask) {
      const clipped = intersect(rect, mask);
      if (!clipped || area(clipped) < area(rect) * 0.5) rect = null;
      else rect = clipped;
    }
    const isMask = dtComps(node).some((c) => /(^|\.)(RectMask2D|Mask)$/.test(c.type || ""));
    const childMask = isMask && dtRectOk(node.rect) ? (mask ? intersect(mask, node.rect) : node.rect) : mask;
    if (isMask && mask && !childMask) return;
    const off = (kind && kind.comp.interactable === false) || inButton === "off";
    if (rect && kind) {
      items.push({ type: kind.kind, rect, path: here, off: kind.comp.interactable === false, kind, idx, names, node });
    }
    for (const c of dtComps(node)) {
      if (!rect) continue;
      if (typeof c.text === "string" && c.text.trim() && !(kind && kind.kind === "input" && c === kind.comp)) {
        items.push({ type: "text", rect, path: here, comp: c, off });
      } else if (kind && kind.kind === "input" && c === kind.comp && c.text) {
        items.push({ type: "text", rect, path: here, comp: { ...c, align: 3 }, off });
      } else if ((c.sprite || c.texture) && !kind) {
        items.push({ type: "panel", rect, path: here, label: c.sprite || c.texture });
      }
    }
    const nextInButton = kind && kind.kind === "button" ? (kind.comp.interactable === false ? "off" : "on") : inButton;
    for (const child of node.children || []) {
      visit(child, here, nextInButton, childMask, [...idx, child.i], [...names, child.name]);
    }
  };
  if (data.tree) visit(data.tree, "", null, null);
  const content = items.filter((i) => i.type !== "panel");
  if (!content.length) {
    const p = document.createElement("p");
    p.className = "dt-f-tag";
    p.textContent = "This capture has no positions (taken by an older plugin) or nothing visible.";
    host.appendChild(p);
    return;
  }
  let [bx0, by0, bx1, by1] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const i of content) {
    bx0 = Math.min(bx0, i.rect[0]); by0 = Math.min(by0, i.rect[1]);
    bx1 = Math.max(bx1, i.rect[2]); by1 = Math.max(by1, i.rect[3]);
  }
  const panels = items.filter((i) => i.type === "panel" &&
    i.rect[2] - i.rect[0] <= (bx1 - bx0) * 1.25 && i.rect[3] - i.rect[1] <= (by1 - by0) * 1.25);
  for (const p of panels) {
    bx0 = Math.min(bx0, p.rect[0]); by0 = Math.min(by0, p.rect[1]);
    bx1 = Math.max(bx1, p.rect[2]); by1 = Math.max(by1, p.rect[3]);
  }
  const pad = Math.max(bx1 - bx0, by1 - by0) * 0.02;
  bx0 -= pad; by0 -= pad; bx1 += pad; by1 += pad;
  const width = Math.min(760, Math.max(320, host.clientWidth - 40 || 760));
  const scale = width / (bx1 - bx0);
  let unit = Infinity;
  for (const i of content) {
    if (i.type === "text" && i.comp.font_size > 0) unit = Math.min(unit, (i.rect[3] - i.rect[1]) / (i.comp.font_size * 1.3));
  }
  const stage = document.createElement("div");
  stage.className = "dt-l-stage";
  stage.style.width = `${width}px`;
  stage.style.height = `${(by1 - by0) * scale}px`;
  const place = (el, r) => {
    el.style.left = `${(r[0] - bx0) * scale}px`;
    el.style.top = `${(by1 - r[3]) * scale}px`;
    el.style.width = `${(r[2] - r[0]) * scale}px`;
    el.style.height = `${(r[3] - r[1]) * scale}px`;
  };
  const justify = ["flex-start", "center", "flex-end"];
  const textEls = [];
  for (const item of [...panels, ...items.filter((i) => i.type !== "panel")]) {
    const el = document.createElement("div");
    el.title = item.path;
    place(el, item.rect);
    if (item.type === "panel") el.className = "dt-l-item dt-l-panel";
    else if (item.type === "button" || item.type === "toggle") {
      el.className = `dt-l-item dt-l-btn${item.off ? " off" : ""}`;
      if (item.type === "toggle") {
        const box = document.createElement("span");
        box.className = "dt-l-check";
        box.textContent = item.kind.comp.is_on ? "☑" : "☐";
        el.appendChild(box);
      }
      if (dtPathOk(item.idx)) {
        const label = [];
        collectNodeTexts(item.node, label);
        dtMakeActionable(el, item.kind, item.idx, item.names, label.join(" "));
      }
    }
    else if (item.type === "input" || item.type === "slider") {
      el.className = "dt-l-item dt-l-input";
      if (item.type === "slider") {
        const { min = 0, max = 1, value = 0 } = item.kind.comp;
        const fill = document.createElement("span");
        fill.className = "dt-l-fill";
        fill.style.width = `${Math.max(0, Math.min(1, (value - min) / ((max - min) || 1))) * 100}%`;
        const tag = document.createElement("span");
        tag.className = "dt-l-check";
        tag.textContent = dtFmt(value);
        el.append(fill, tag);
      }
      if (dtPathOk(item.idx)) {
        dtMakeActionable(el, item.kind, item.idx, item.names, item.names[item.names.length - 1]);
      }
    }
    else {
      el.className = `dt-l-item dt-l-text${item.off ? " off" : ""}`;
      const align = Number.isInteger(item.comp.align) ? item.comp.align : 4;
      el.style.justifyContent = justify[align % 3];
      el.style.textAlign = ["left", "center", "right"][align % 3];
      el.style.alignItems = justify[Math.floor(align / 3)] || "center";
      const px = item.comp.font_size > 0 && Number.isFinite(unit)
        ? item.comp.font_size * unit * scale
        : Math.min(16, (item.rect[3] - item.rect[1]) * scale * 0.7);
      el.style.fontSize = `${Math.max(6, Math.min(40, px))}px`;
      el.appendChild(dtRichText(item.comp.text, dtCssColor(item.comp.color)));
      textEls.push(el);
    }
    stage.appendChild(el);
  }
  host.appendChild(stage);
  for (const el of textEls) {
    let size = parseFloat(el.style.fontSize);
    while (size > 6 && (el.scrollHeight > el.clientHeight + 1 || el.scrollWidth > el.clientWidth + 1)) {
      size = Math.max(6, size * 0.92);
      el.style.fontSize = `${size}px`;
    }
  }
};

let dtView = "layout";
let dtLastData = null;
const renderDtViews = (data) => {
  renderDialogForm(data);
  renderDialogLayout(data);
  const legend = document.getElementById("dt-legend");
  legend.textContent =
    "Bold border = button, underline = input, dashed = locked button, faded frame = frame/background image. " +
    (dtSelectedOpen
      ? "This dialog is open in the game: clicking a button/toggle acts for real, and every action makes a new capture."
      : "This dialog is closed: view only.");
};
const setDtView = (view) => {
  const wasHidden = document.getElementById("dt-layout").hidden;
  dtView = view;
  document.getElementById("dt-view").value = view;
  document.getElementById("dt-layout").hidden = view !== "layout";
  document.getElementById("dt-form").hidden = view !== "form";
  document.getElementById("dt-json").hidden = view !== "json";
  document.getElementById("dt-legend").hidden = view === "json";
  if (view === "layout" && wasHidden && dtLastData) renderDialogLayout(dtLastData);
};
document.getElementById("dt-view").addEventListener("change", (event) => setDtView(event.currentTarget.value));

const showDtDetail = async (id) => {
  try {
    if (!dtOpenById.has(id)) await refreshDialogTrace();
    const response = await authFetch(`/html/dialog-trace?id=${encodeURIComponent(id)}`, { cache: "no-store" });
    const data = await response.json();
    if (!response.ok) throw new Error(data.error || `HTTP ${response.status}`);
    dtSelectedId = id;
    dtSelectedJson = JSON.stringify(data, null, 2);
    document.getElementById("dt-detail-title").textContent =
      `JSON #${id} · ${data.contents_class || data.dialog_class || ""}`;
    document.getElementById("dt-json").textContent = dtSelectedJson;
    dtSelectedOpen = Boolean(dtOpenById.get(id));
    document.getElementById("dt-detail").hidden = false;
    dtLastData = data;
    setDtView(dtView);
    renderDtViews(data);
    document.getElementById("dt-detail").hidden = false;
  } catch (error) {
    setDtStatus(`Cannot load capture #${id}: ${error.message}`, true);
  }
};
const hideDtDetail = () => {
  dtSelectedId = null;
  dtSelectedJson = "";
  document.getElementById("dt-detail").hidden = true;
};
const deleteDialogTrace = async (ids) => {
  try {
    const data = await traceControl("/html/dialog-trace/delete", { ids });
    if (ids.includes(dtSelectedId)) hideDtDetail();
    setDtStatus(`Removed ${data.removed} captures.`);
  } catch (error) {
    setDtStatus(`Cannot remove: ${error.message}`, true);
  }
  refreshDialogTrace();
};
const renderDialogTrace = (data) => {
  const stats = data.stats || {};
  const modeLabel = { enable: "recording", pause: "paused", disable: "off in config.json" }[stats.mode];
  const note = document.createElement("small");
  note.textContent =
    `keeps at most ${stats.max_records} (the oldest is dropped) · ${stats.skipped_closed || 0} dialogs closed before capture · ` +
    "stored only in the game's RAM.";
  document.getElementById("dt-stats").replaceChildren(
    `Dialog Trace${modeLabel ? ` (${modeLabel})` : ""}: ${stats.records || 0} captures · about ${formatBytes(stats.approx_bytes || 0)}`,
    note,
  );
  const records = Array.isArray(data.records) ? data.records : [];
  dtOpenById.clear();
  for (const r of records) dtOpenById.set(r.id, Boolean(r.open));
  if (dtSelectedId !== null && dtLastData && Boolean(dtOpenById.get(dtSelectedId)) !== dtSelectedOpen) {
    dtSelectedOpen = Boolean(dtOpenById.get(dtSelectedId));
    renderDtViews(dtLastData);
  }
  const signature = records.map((r) => `${r.id}:${r.open ? 1 : 0}`).join(",");
  if (signature === dtSignature) return;
  dtSignature = signature;
  const body = document.getElementById("dt-rows");
  body.replaceChildren();
  for (const rec of records.slice().reverse()) {
    const row = body.insertRow();
    cell(row, formatTime(rec.captured_ms));
    const source = document.createElement("td");
    source.textContent = rec.action ? `${rec.source}: ${rec.action}` : rec.source;
    if (rec.open) {
      const badge = document.createElement("span");
      badge.className = "dt-button";
      badge.textContent = "open";
      badge.title = "This dialog is still shown in the game: open the capture to act on it";
      source.append(" ", badge);
    }
    row.appendChild(source);
    cell(row, rec.contents_class || "", true);
    const text = document.createElement("td");
    text.className = "dt-text";
    const strong = document.createElement("strong");
    strong.textContent = rec.title || "(no title)";
    text.append(strong, document.createElement("br"), (rec.text || "").replace(/\\n/g, " "));
    row.appendChild(text);
    const buttons = document.createElement("td");
    buttons.className = "dt-buttons";
    const wrap = document.createElement("div");
    wrap.className = "dt-buttons-wrap";
    buttons.appendChild(wrap);
    for (const label of Array.isArray(rec.buttons) ? rec.buttons : []) {
      const chip = document.createElement("span");
      const isInput = label.startsWith("[input] ");
      chip.className = isInput ? "dt-button input" : "dt-button";
      chip.textContent = isInput ? `✎ ${label.slice(8)}` : label;
      wrap.appendChild(chip);
    }
    row.appendChild(buttons);
    cell(row, `${rec.node_count}${rec.truncated ? "+" : ""}`);
    cell(row, formatBytes(rec.approx_bytes || 0));
    const actions = document.createElement("td");
    const view = document.createElement("button");
    view.type = "button";
    view.className = "copy-btn";
    view.textContent = "Xem JSON";
    view.addEventListener("click", () => showDtDetail(rec.id));
    const del = document.createElement("button");
    del.type = "button";
    del.className = "copy-btn danger";
    del.textContent = "Remove";
    del.title = `Remove capture #${rec.id}`;
    del.addEventListener("click", () => deleteDialogTrace([rec.id]));
    actions.append(view, del);
    row.appendChild(actions);
  }
  if (!records.length) {
    const row = body.insertRow();
    const td = document.createElement("td");
    td.colSpan = 8;
    td.textContent = stats.mode === "enable"
      ? "No dialogs yet. Open a popup in the game."
      : "No dialogs yet. Not recording: press “Resume recording” in the top bar.";
    row.appendChild(td);
  }
};
const refreshDialogTrace = async () => {
  try {
    const response = await authFetch("/html/dialog-trace", { cache: "no-store" });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    renderDialogTrace(await response.json());
  } catch (error) {
    setDtStatus(`Cannot load Dialog Trace: ${error.message}`, true);
  }
};
document.getElementById("dt-clear").addEventListener("click", async () => {
  if (!window.confirm("Remove every Dialog Trace capture?\nThis cannot be undone.")) return;
  try {
    const data = await traceControl("/html/dialog-trace/clear", {});
    hideDtDetail();
    setDtStatus(`Removed ${data.removed} captures.`);
  } catch (error) {
    setDtStatus(`Cannot remove: ${error.message}`, true);
  }
  refreshDialogTrace();
});
document.getElementById("dt-close").addEventListener("click", hideDtDetail);
document.getElementById("dt-copy").addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText(dtSelectedJson);
    setDtStatus("JSON copied.");
  } catch (error) {
    setDtStatus(`Copy failed: ${error.message}`, true);
  }
});
document.getElementById("dt-download").addEventListener("click", () => {
  if (!dtSelectedJson) return;
  const url = URL.createObjectURL(new Blob([dtSelectedJson], { type: "application/json" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = `dialog-${dtSelectedId}.json`;
  document.body.appendChild(link);
  link.click();
  link.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
});
