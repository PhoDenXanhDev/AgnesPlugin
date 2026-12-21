const clState = { epoch: null, rev: 0, entries: new Map(), recording: false, untilMs: null, busy: false, shownRev: -1 };
const clTime = (ms) => {
  const d = new Date(ms);
  return `${d.toLocaleTimeString()}.${String(d.getMilliseconds()).padStart(3, "0")}`;
};
const clUserOnly = () => document.getElementById("cl-user-only").checked;
const clVisible = () =>
  [...clState.entries.values()]
    .filter((e) => !clUserOnly() || e.source === "user")
    .sort((a, b) => a.id - b.id);
const clTarget = (e) => {
  const t = { canvas: e.canvas, path: e.path };
  if (e.label) t.label = e.label;
  return t;
};
const clText = (e) => {
  const lines = [`#${e.id} ${clTime(e.ms)} [${e.source}] ${e.class || "?"}${e.label ? ` "${e.label}"` : ""}`];
  if (e.screen_before) lines.push(`  at: ${e.screen_before}`);
  if (e.error) lines.push(`  error: ${e.error}`);
  lines.push(`  canvas: ${e.canvas ?? "(not a Controller canvas)"}`);
  lines.push(`  path: ${e.path ?? "?"}`);
  if (Array.isArray(e.ip)) lines.push(`  ip: [${e.ip.join(", ")}]`);
  if (e.kind) lines.push(`  kind: ${e.kind}`);
  if (e.components && e.components.length) lines.push(`  components: ${e.components.join(", ")}`);
  const eff = e.effect;
  const head = e.status === "done" ? "effect" : "effect (waiting for the game to settle)";
  lines.push(`  ${head}: ${eff ? eff.summary.join("; ") : "…"}`);
  if (eff && e.status === "done") {
    if (eff.screen_after) lines.push(`  then: ${eff.screen_after} (settled after ${eff.settle_ms} ms)`);
    if (eff.api === null) lines.push("  api: (unknown, Network Trace is not recording)");
  }
  return lines.join("\n");
};
const clAllText = () => {
  const list = clVisible();
  const head = `Agnes click log · ${list.length} click · copied at ${new Date().toLocaleString()}`;
  return [head, ...list.map(clText)].join("\n\n");
};
const clCopy = async (text, button) => {
  const label = button.textContent;
  try {
    if (navigator.clipboard) {
      await navigator.clipboard.writeText(text);
    } else {
      const area = document.createElement("textarea");
      area.value = text;
      area.style.position = "fixed";
      area.style.opacity = "0";
      document.body.appendChild(area);
      area.select();
      document.execCommand("copy");
      area.remove();
    }
    button.textContent = "Copied";
  } catch (error) {
    button.textContent = "Copy failed";
  }
  window.setTimeout(() => { button.textContent = label; }, 1200);
};
const clKv = (dl, key, value, code) => {
  const dt = document.createElement("dt");
  dt.textContent = key;
  const dd = document.createElement("dd");
  if (code) {
    const c = document.createElement("code");
    c.textContent = value;
    dd.appendChild(c);
  } else {
    dd.textContent = value;
  }
  dl.append(dt, dd);
};
const clRenderEntry = (e) => {
  const box = document.createElement("div");
  box.className = `cl-entry${e.status === "done" ? "" : " pending"}${e.source === "agnes" ? " agnes" : ""}${e.error ? " error" : ""}`;
  const head = document.createElement("div");
  head.className = "cl-head";
  const id = document.createElement("span");
  id.className = "cl-id";
  id.textContent = `#${e.id}`;
  const time = document.createElement("span");
  time.className = "cl-time";
  time.textContent = clTime(e.ms);
  const label = document.createElement("span");
  label.className = "cl-label";
  label.textContent = e.label ? `"${e.label}"` : "(no text)";
  const cls = document.createElement("span");
  cls.className = "cl-tag";
  cls.textContent = e.class || "?";
  head.append(id, time, label, cls);
  if (e.source === "agnes") {
    const tag = document.createElement("span");
    tag.className = "cl-tag";
    tag.textContent = "Agnes";
    head.appendChild(tag);
  }
  const actions = document.createElement("span");
  actions.className = "cl-actions";
  const copyOne = document.createElement("button");
  copyOne.className = "copy-btn";
  copyOne.type = "button";
  copyOne.textContent = "Copy";
  copyOne.addEventListener("click", () => clCopy(clText(e), copyOne));
  actions.appendChild(copyOne);
  if (e.canvas && e.path) {
    const copyTarget = document.createElement("button");
    copyTarget.className = "copy-btn";
    copyTarget.type = "button";
    copyTarget.textContent = "Copy target";
    copyTarget.title = "JSON {canvas, path, label} to paste into targets.json";
    copyTarget.addEventListener("click", () => clCopy(JSON.stringify(clTarget(e)), copyTarget));
    actions.appendChild(copyTarget);
  }
  head.appendChild(actions);
  box.appendChild(head);

  const dl = document.createElement("dl");
  dl.className = "cl-kv";
  if (e.screen_before) clKv(dl, "At", e.screen_before);
  if (e.error) clKv(dl, "Error", e.error);
  clKv(dl, "Canvas", e.canvas ?? "(not a Controller canvas)", true);
  clKv(dl, "Path", e.path ?? "?", true);
  if (Array.isArray(e.ip)) clKv(dl, "ip", `[${e.ip.join(", ")}]`, true);
  if (e.kind) clKv(dl, "Kind", e.kind);
  if (e.components && e.components.length) clKv(dl, "Components", e.components.join(", "));
  box.appendChild(dl);

  const eff = document.createElement("div");
  eff.className = "cl-effect";
  const summary = e.effect ? e.effect.summary.join(" · ") : "…";
  eff.textContent = e.status === "done"
    ? `Effect: ${summary}${e.effect && e.effect.screen_after ? ` → now on ${e.effect.screen_after}` : ""}`
    : `Waiting for the game to settle… ${summary}`;
  box.appendChild(eff);
  return box;
};
const clRender = () => {
  const list = document.getElementById("cl-list");
  const items = clVisible();
  list.replaceChildren();
  if (!items.length) {
    const p = document.createElement("p");
    p.className = "cl-empty";
    p.textContent = clState.recording ? "Recording: press a button in the game." : "No clicks yet. Press \"Start recording\".";
    list.appendChild(p);
    return;
  }
  for (const e of items.reverse()) list.appendChild(clRenderEntry(e));
};
const clRenderStatus = () => {
  const button = document.getElementById("cl-record");
  button.textContent = clState.recording ? "Stop recording" : "Start recording";
  const status = document.getElementById("cl-status");
  status.className = "status";
  const count = clVisible().length;
  status.textContent = clState.recording
    ? `● Recording · ${count} clicks${clState.untilMs ? ` · stops at ${formatTime(clState.untilMs)} unless this page is open` : ""}`
    : `Not recording · ${count} clicks`;
};
const clApply = (d) => {
  if (d.epoch !== clState.epoch) {
    clState.entries.clear();
    clState.epoch = d.epoch;
  }
  for (const e of d.entries || []) clState.entries.set(e.id, e);
  if (d.first_id != null) for (const id of [...clState.entries.keys()]) if (id < d.first_id) clState.entries.delete(id);
  clState.rev = d.rev;
  clState.recording = Boolean(d.recording);
  clState.untilMs = d.until_ms;
};
const refreshClickLog = async () => {
  if (clState.busy) return;
  clState.busy = true;
  try {
    const query = clState.epoch === null ? "since=0" : `since=${clState.rev}&epoch=${clState.epoch}`;
    const response = await authFetch(`/html/click-log?${query}`, { cache: "no-store" });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    clApply(await response.json());
    if (clState.shownRev !== clState.rev) {
      clState.shownRev = clState.rev;
      clRender();
    }
    clRenderStatus();
  } catch (error) {
    const status = document.getElementById("cl-status");
    status.className = "status error";
    status.textContent = `Cannot read the log: ${error.message}`;
  } finally {
    clState.busy = false;
  }
};
document.getElementById("cl-record").addEventListener("click", async () => {
  try {
    const d = await traceControl("/html/click-log/record", { on: !clState.recording });
    clState.recording = Boolean(d.recording);
    clState.untilMs = d.until_ms;
    clRenderStatus();
    clState.shownRev = -1;
    refreshClickLog();
  } catch (error) {
    const status = document.getElementById("cl-status");
    status.className = "status error";
    status.textContent = `Cannot change the recording state: ${error.message}`;
  }
});
document.getElementById("cl-clear").addEventListener("click", async () => {
  try {
    await traceControl("/html/click-log/clear", {});
    clState.epoch = null;
    clState.shownRev = -1;
    refreshClickLog();
  } catch (error) {
    const status = document.getElementById("cl-status");
    status.className = "status error";
    status.textContent = `Cannot clear: ${error.message}`;
  }
});
document.getElementById("cl-copy").addEventListener("click", (event) => clCopy(clAllText(), event.currentTarget));
document.getElementById("cl-copy-json").addEventListener("click", (event) =>
  clCopy(JSON.stringify(clVisible(), null, 2), event.currentTarget));
document.getElementById("cl-user-only").addEventListener("change", () => {
  clRender();
  clRenderStatus();
});
window.setInterval(() => {
  if (document.body.classList.contains("locked") || document.hidden) return;
  if (document.getElementById("panel-clicklog").hidden) return;
  refreshClickLog();
}, 1000);
