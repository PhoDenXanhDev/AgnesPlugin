let selectedId = null;
let selectedCryptoId = null;
let latestEvents = [];

const formatBytes = (n) =>
  n >= 1048576 ? `${(n / 1048576).toFixed(1)} MB` : n >= 1024 ? `${(n / 1024).toFixed(1)} KB` : `${n} byte`;
const traceStatus = document.getElementById("trace-status");
const setTraceStatus = (text, error) => {
  traceStatus.className = error ? "status error" : "status";
  traceStatus.textContent = text;
};
const renderTraceStats = (stats) => {
  if (!stats) return;
  const box = document.getElementById("trace-stats");
  const note = document.createElement("small");
  note.textContent =
    `${stats.pending} requests waiting for a response · keeps at most ${stats.max_events} records · ` +
    "data stays in the game's RAM only and is lost when the game closes.";
  const modeLabel = { enable: "recording", pause: "paused", disable: "off in config.json" }[stats.mode];
  box.replaceChildren(
    `Trace buffer${modeLabel ? ` (${modeLabel})` : ""}: ${stats.events} records · about ${formatBytes(stats.approx_bytes)}`,
    note,
  );
  document.getElementById("trace-mode").textContent = modeLabel ? `Ghi: ${modeLabel}` : "";
  const toggle = document.getElementById("trace-toggle");
  toggle.hidden = stats.mode === "disable";
  toggle.textContent = stats.mode === "pause" ? "Resume recording" : "Pause recording";
  toggle.dataset.next = stats.mode === "pause" ? "enable" : "pause";
};
const traceControl = async (path, body) => {
  const response = await authFetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  const data = await response.json();
  if (!response.ok) throw new Error(data.error || `HTTP ${response.status}`);
  return data;
};
document.getElementById("trace-toggle").addEventListener("click", async (event) => {
  const next = event.currentTarget.dataset.next;
  try {
    const data = await traceControl("/html/trace-state", { state: next });
    renderTraceStats(data.stats);
    document.getElementById("status").textContent =
      next === "pause" ? "Trace recording paused." : "Trace recording resumed.";
  } catch (error) {
    document.getElementById("status").textContent = `Cannot change the recording state: ${error.message}`;
  }
});
const hideDetails = () => {
  selectedId = null;
  selectedCryptoId = null;
  document.getElementById("details").hidden = true;
};
const deleteRecords = async (ids) => {
  try {
    const data = await traceControl("/html/delete", { ids });
    if (ids.includes(selectedId) || ids.includes(selectedCryptoId)) hideDetails();
    renderTraceStats(data.stats);
    setTraceStatus(`Removed ${data.removed} records.`);
  } catch (error) {
    setTraceStatus(`Cannot remove: ${error.message}`, true);
  }
  refresh();
};
document.getElementById("trace-clear").addEventListener("click", async () => {
  const select = document.getElementById("trace-clear-scope");
  const label = select.options[select.selectedIndex].text.toLowerCase();
  if (!window.confirm(`Remove ${label} from the trace buffer?\nThis cannot be undone.`)) return;
  try {
    const data = await traceControl("/html/clear", { scope: select.value });
    hideDetails();
    renderTraceStats(data.stats);
    setTraceStatus(`Removed ${data.removed} records.`);
  } catch (error) {
    setTraceStatus(`Cannot remove: ${error.message}`, true);
  }
  refresh();
});
const deleteButton = (ids, title) => {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "copy-btn danger";
  button.textContent = "Remove";
  button.title = title;
  button.addEventListener("click", () => deleteRecords(ids));
  return button;
};

const parseHeaderLines = (text) => {
  const headers = [];
  for (const line of String(text || "").split("\n")) {
    const colon = line.indexOf(":");
    if (colon <= 0) continue;
    const name = line.slice(0, colon).trim();
    const value = line.slice(colon + 1).trim();
    if (!name) continue;
    headers.push([name, value]);
  }
  return headers;
};

const findPlaintextHex = (event) => {
  const compress = latestEvents.find(
    (e) =>
      e.direction === "crypto" &&
      /CompressRequest/.test(String(e.endpoint)) &&
      e.crypto_output &&
      e.crypto_output === event.body_preview_hex,
  );
  return compress && compress.crypto_input ? compress.crypto_input : null;
};

const renderReplayResult = ({ list, status, scope, label, url, method, data }) => {
  const failed = data.status >= 400 || data.status === 0 || Boolean(data.error);
  status.className = failed ? "status error" : "status";
  status.textContent =
    `${label} (${data.engine === "game" ? "engine game" : "ureq"}): ` +
    `HTTP ${data.status} ${data.status_text} · ${data.elapsed_ms} ms · ${data.body_bytes} bytes.` +
    (data.session ? ` Session: ${data.session.synced ? "synced back to the game" : "not synced"}.` : "") +
    (data.error ? ` Error: ${data.error}` : "");
  appendDetail(list, scope, "URL", data.final_url || url, true);
  appendDetail(list, scope, "Method", method);
  appendDetail(list, scope, "HTTP status", `${data.status} ${data.status_text}`);
  appendDetail(list, scope, "Duration", `${data.elapsed_ms} ms`);
  appendDetail(
    list, scope,
    data.engine === "game"
      ? "Request headers (Unity request)"
      : `Request headers sent (wire order${data.emulate_unity ? ", Unity emulation" : ", ureq defaults"})`,
    (data.sent_headers || []).map(([k, v]) => `${k}: ${v}`).join("\n"), true,
  );
  if (data.error) appendDetail(list, scope, "Transport error", data.error, true);
  if (data.session) {
    const s = data.session;
    const yes = (value) => (value ? "yes" : "no");
    appendDetail(
      list, scope, "Session",
      [
        `SID header current session: ${yes(s.sid_header_refreshed)}`,
        `Response new sid: ${yes(s.new_sid_found)}`,
        `sid sync: ${yes(s.synced)}`,
        ...(s.notes || []).map((note) => `• ${note}`),
      ].join("\n"),
      true,
    );
    if (s.response_plain_hex) {
      try {
        appendDetail(list, scope, "Decoded response (JSON)", decodeMsgpackHex(s.response_plain_hex), true);
      } catch (error) {
        appendDetail(list, scope, "Decoded response (hex)", s.response_plain_hex, true, true);
      }
    }
  }
  if (data.skipped_headers && data.skipped_headers.length) {
    appendDetail(
      list, scope, "Original headers not resent",
      data.skipped_headers.map((h) => `${h.name}: ${h.value}  ← ${h.reason}`).join("\n"), true,
    );
  }
  appendDetail(list, scope, "Response headers", data.headers.map(([k, v]) => `${k}: ${v}`).join("\n"), true);
  appendDetail(
    list, scope, "Response compression",
    data.engine === "game"
      ? (data.content_encoding ? `${data.content_encoding} (Unity decompresses it)` : "none")
      : data.content_encoding
        ? `${data.content_encoding} · ${data.decoded ? `decompressed ${data.wire_body_bytes} → ${data.body_bytes} bytes` : "could not decompress, body is raw"}`
        : "none",
  );
  appendDetail(list, scope, "Response body (hex, decompressed)", data.body_hex, true, true);
  if (data.body_hex) appendUseButton(list, "Decode body", data.body_hex);
};

const replayRequest = async (event) => {
  const section = document.getElementById("replay");
  const status = document.getElementById("replay-status");
  const list = document.getElementById("replay-list");
  const url = String(event.endpoint || "");
  section.hidden = false;
  if (!/^https?:\/\//i.test(url)) {
    status.className = "status error";
    status.textContent = "Cannot replay: the endpoint is not an absolute URL.";
    return;
  }
  const engine = document.getElementById("replay-engine").value;
  const native = engine === "native";
  const useSession = native && document.getElementById("replay-session").checked;
  const syncSession = document.getElementById("replay-sync").checked;
  let plaintextHex = null;
  if (useSession) {
    plaintextHex = findPlaintextHex(event);
    if (!plaintextHex) {
      status.className = "status error";
      status.textContent =
        `The plaintext of request #${event.id} is not in the pack/encrypt table ` +
        "(removed or pushed out of the buffer). Untick “Use the current session” to send it as is.";
      return;
    }
  }
  if (!window.confirm(
    `Resend request #${event.id} to:\n${url}\n\n` +
    "The server may treat this as a new account action (not just a read).\n" +
    (useSession
      ? "\nThe game will repack the request with the current session and SID" +
        (syncSession ? ", then take the new sid from the response as usual." : ". The game will NOT take the new sid, so its next request may be refused.") +
        "\nDo not use the game during the replay (a few hundred ms)."
      : "\nThe SID header changes after every response, so the server may refuse an old request." +
        (native ? "\nThe game does not see this response, so its session falls out of step." : "")),
  )) return;
  const emulateUnity = document.getElementById("replay-emulate").checked;
  list.replaceChildren();
  status.className = "status";
  status.textContent = `Resending request #${event.id} ${native ? "through the game engine" : "through the plugin (ureq)"}…`;
  section.scrollIntoView({ behavior: "smooth", block: "start" });
  try {
    const response = await authFetch(native ? "/html/replay-native" : "/html/replay", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        url,
        method: event.method || "POST",
        headers: parseHeaderLines(event.request_headers),
        body_hex: event.body_preview_hex || null,
        emulate_unity: emulateUnity,
        plaintext_hex: plaintextHex,
        sync_session: syncSession,
      }),
    });
    const data = await response.json();
    if (!response.ok) throw new Error(data.error || `HTTP ${response.status}`);
    renderReplayResult({
      list, status, scope: `replay:${event.id}`, label: `Replay #${event.id}`,
      url, method: event.method || "POST", data,
    });
  } catch (error) {
    status.className = "status error";
    status.textContent = `Replay #${event.id} failed: ${error.message}`;
  }
};
document.getElementById("close-replay").addEventListener("click", () => {
  document.getElementById("replay").hidden = true;
  document.getElementById("replay-list").replaceChildren();
});

const renderDetails = (id, events) => {
  const request = events.find((e) => e.id === id && e.direction === "request");
  const response = events.find((e) => e.id === id && e.direction === "response");
  const source = request || response;
  if (!source) return;

  const details = document.getElementById("details");
  const list = document.getElementById("detail-list");
  list.replaceChildren();
  const scope = `event:${id}`;
  const add = (label, value, raw, hex) => appendDetail(list, scope, label, value, raw, hex);

  add("Request ID", String(id));
  add("Method", source.method);
  add("Endpoint", source.endpoint, true);
  if (request) {
    add("Time sent", new Date(request.timestamp).toLocaleString());
    add("Request", request.status);
    if (request.body_bytes != null) add("Body length", `${request.body_bytes} byte`);
    if (Array.isArray(request.body_schema)) add("Body schema", request.body_schema.join(", "));
    if (request.request_headers) add("Request headers", request.request_headers, true);
    if (request.body_preview_hex) add("Request body (hex)", request.body_preview_hex, true, true);
  }
  if (response) {
    add("Response", response.status);
    if (response.elapsed_ms != null) add("Duration", `${response.elapsed_ms} ms`);
    if (response.response_error) add("Response error", response.response_error, true);
    if (response.response_body_bytes != null) add("Response body length", `${response.response_body_bytes} byte`);
    if (response.response_headers) add("Response headers", response.response_headers, true);
    if (response.response_body_hex) {
      add("Response body (hex)", response.response_body_hex, true, true);
      appendUseButton(list, "Decode body", response.response_body_hex);
    }
  }
  if (request) add("Raw request event", JSON.stringify(request, null, 2), true);
  if (response) add("Raw response event", JSON.stringify(response, null, 2), true);
  details.hidden = false;
};
document.getElementById("close-details").addEventListener("click", () => {
  selectedId = null;
  selectedCryptoId = null;
  detailState.clear();
  document.getElementById("details").hidden = true;
});
const endpointCell = (row, event, events) => {
  const td = document.createElement("td");
  const button = document.createElement("button");
  button.className = "endpoint-link";
  button.type = "button";
  button.textContent = event.endpoint;
  button.addEventListener("click", () => {
    selectedId = event.id;
    selectedCryptoId = null;
    renderDetails(selectedId, events);
  });
  td.appendChild(button);
  row.appendChild(td);
};
const renderRows = (target, events, kind) => {
  target.replaceChildren();
  const rows = events.filter((event) => event.direction === kind).reverse();
  if (!rows.length) {
    const row = target.insertRow();
    const empty = row.insertCell();
    empty.colSpan = 6;
    empty.className = "empty";
    empty.textContent = "No trace data yet.";
    return;
  }
  for (const event of rows) {
    const row = target.insertRow();
    cell(row, formatTime(event.timestamp));
    if (kind === "request") cell(row, event.method);
    endpointCell(row, event, events);
    if (kind === "request") {
      cell(row, event.status);
    } else {
      cell(row, event.elapsed_ms == null ? "" : `${event.elapsed_ms} ms`);
      cell(row, event.status);
    }
    cell(row, String(event.id));
    const td = document.createElement("td");
    const actions = document.createElement("div");
    actions.className = "row-actions";
    if (kind === "request") {
      const replay = document.createElement("button");
      replay.type = "button";
      replay.className = "copy-btn";
      replay.textContent = "Replay";
      replay.title = "Resend this exact request";
      replay.addEventListener("click", () => replayRequest(event));
      actions.appendChild(replay);
    }
    actions.appendChild(deleteButton([event.id], `Remove request and response #${event.id}`));
    td.appendChild(actions);
    row.appendChild(td);
  }
};

const sizeOf = (value, kind) =>
  value == null ? "" : kind === "bytes" ? `${Math.floor(String(value).length / 2)} bytes` : `${String(value).length} chars`;
const renderCryptoDetails = (id, events) => {
  const ev = events.find((e) => e.id === id && e.direction === "crypto");
  if (!ev) return;
  const [inKind, outKind] = String(ev.crypto_kind || "").split("->");
  const list = document.getElementById("detail-list");
  list.replaceChildren();
  const scope = `crypto:${id}`;
  const add = (label, value, raw, hex) => appendDetail(list, scope, label, value, raw, hex);
  add("Function", ev.endpoint);
  add("Order", String(ev.id));
  add("Call depth", String(ev.depth ?? 0));
  add("Thread", ev.thread || "");
  add("Entered at", new Date(ev.timestamp).toLocaleString());
  if (ev.elapsed_ms != null) add("Duration", `${ev.elapsed_ms} ms`);
  if (ev.crypto_input != null) {
    add(`Input (${inKind === "bytes" ? "hex" : "text"}, ${sizeOf(ev.crypto_input, inKind)})`, ev.crypto_input, true, inKind === "bytes");
    if (inKind === "bytes" && /DecompressResponse/.test(String(ev.endpoint))) {
      appendUseButton(list, "Decode again", ev.crypto_input);
    }
  }
  if (ev.crypto_output != null) {
    add(`Output (${outKind === "bytes" ? "hex" : "text"}, ${sizeOf(ev.crypto_output, outKind)})`, ev.crypto_output, true, outKind === "bytes");
  }
  add("Raw event", JSON.stringify(ev, null, 2), true);
  document.getElementById("details").hidden = false;
};
const renderCrypto = (target, events) => {
  target.replaceChildren();
  const rows = events.filter((e) => e.direction === "crypto").sort((a, b) => a.id - b.id);
  if (!rows.length) {
    const row = target.insertRow();
    const empty = row.insertCell();
    empty.colSpan = 9;
    empty.className = "empty";
    empty.textContent = "No calls yet.";
    return;
  }
  for (const ev of rows) {
    const [inKind, outKind] = String(ev.crypto_kind || "").split("->");
    const row = target.insertRow();
    cell(row, String(ev.id));
    cell(row, formatTime(ev.timestamp));
    const td = document.createElement("td");
    const button = document.createElement("button");
    button.className = "endpoint-link fn";
    button.type = "button";
    button.style.paddingLeft = `${(ev.depth || 0) * 16}px`;
    button.textContent = ev.endpoint;
    button.addEventListener("click", () => {
      selectedCryptoId = ev.id;
      selectedId = null;
      renderCryptoDetails(ev.id, events);
    });
    td.appendChild(button);
    row.appendChild(td);
    cell(row, ev.crypto_kind || "");
    cell(row, sizeOf(ev.crypto_input, inKind));
    cell(row, sizeOf(ev.crypto_output, outKind));
    cell(row, ev.elapsed_ms == null ? "" : `${ev.elapsed_ms} ms`);
    cell(row, ev.thread || "");
    const actions = document.createElement("td");
    actions.appendChild(deleteButton([ev.id], `Remove call #${ev.id}`));
    row.appendChild(actions);
  }
};
const renderActiveDialogs = (list) => {
  const box = document.getElementById("active-dialogs");
  const target = document.getElementById("active-dialogs-list");
  const items = Array.isArray(list) ? list : [];
  box.hidden = items.length === 0;
  document.getElementById("active-dialogs-title").textContent =
    `Popups open in the game (${items.length})`;
  target.replaceChildren();
  for (const dialog of items) {
    const wrap = document.createElement("div");
    wrap.className = "active-dialog";
    const title = document.createElement("div");
    title.className = "ad-title";
    title.textContent = dialog.title || "(no title)";
    const text = document.createElement("div");
    text.className = "ad-text";
    text.textContent = (dialog.text || "").replace(/\\n/g, "\n");
    const buttons = [dialog.left_button, dialog.center_button, dialog.right_button]
      .filter(Boolean).join(" · ");
    const meta = document.createElement("div");
    meta.className = "ad-meta";
    const parts = [dialog.source];
    if (buttons) parts.push(`Buttons: ${buttons}`);
    if (dialog.footer) parts.push(dialog.footer);
    if (Number.isFinite(dialog.age_ms)) parts.push(`${Math.round(dialog.age_ms / 1000)}s ago`);
    meta.textContent = parts.join(" · ");
    wrap.append(title, text, meta);
    target.appendChild(wrap);
  }
};
