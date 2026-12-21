const codecInput = document.getElementById("codec-input");
const codecFormat = document.getElementById("codec-format");
const codecStatus = document.getElementById("codec-status");
const codecList = document.getElementById("codec-list");
const codecRunButton = document.getElementById("codec-run");
let codecRun = 0;
const setCodecStatus = (text, error) => {
  codecStatus.className = error ? "status error" : "status";
  codecStatus.textContent = text;
};
const appendJsonResult = (scope, hex) => {
  try {
    appendDetail(codecList, scope, "JSON", decodeMsgpackHex(hex), true);
    return true;
  } catch (error) {
    appendDetail(codecList, scope, "JSON", `Cannot decode MessagePack: ${error.message}`, true);
    return false;
  }
};
const runDecompress = async () => {
  const value = codecInput.value.trim();
  codecList.replaceChildren();
  if (!value) {
    setCodecStatus("No input yet.", true);
    return;
  }
  codecRunButton.disabled = true;
  setCodecStatus("Calling DecompressResponse in the game…");
  const body = codecFormat.value === "hex" ? { input_hex: value } : { input_text: value };
  try {
    const response = await authFetch("/html/decompress", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const data = await response.json();
    if (!response.ok) throw new Error(data.error || `HTTP ${response.status}`);
    const scope = `codec:${++codecRun}`;
    appendDetail(codecList, scope, "Input", `${data.input_bytes} bytes`);
    appendDetail(codecList, scope, "Output", `${data.output_bytes} bytes · ${data.elapsed_ms} ms`);
    appendDetail(codecList, scope, "MessagePack (hex)", data.output_hex, true);
    const ok = appendJsonResult(scope, data.output_hex);
    setCodecStatus(
      ok
        ? `Decoded: ${data.input_bytes} → ${data.output_bytes} bytes.`
        : "The game decoded it, but the result is not valid MessagePack.",
      !ok,
    );
  } catch (error) {
    setCodecStatus(`Error: ${error.message}`, true);
  } finally {
    codecRunButton.disabled = false;
  }
};
codecRunButton.addEventListener("click", runDecompress);
document.getElementById("codec-msgpack").addEventListener("click", () => {
  const value = codecInput.value.trim();
  codecList.replaceChildren();
  if (!value) {
    setCodecStatus("No input yet.", true);
    return;
  }
  try {
    hexToBytes(value);
  } catch (error) {
    setCodecStatus("“MessagePack only” needs hex input.", true);
    return;
  }
  const scope = `codec:${++codecRun}`;
  appendDetail(codecList, scope, "MessagePack (hex)", value, true);
  const ok = appendJsonResult(scope, value);
  setCodecStatus(ok ? "MessagePack decoded (the game was not called)." : "Cannot decode MessagePack.", !ok);
});
document.getElementById("codec-clear").addEventListener("click", () => {
  codecInput.value = "";
  codecList.replaceChildren();
  setCodecStatus("");
});
const useAsCodecInput = (hex) => {
  codecInput.value = hex;
  codecFormat.value = "hex";
  codecList.replaceChildren();
  setCodecStatus("Input filled from the trace. Press “Decode”.");
  selectTab("requester");
  document.getElementById("codec").scrollIntoView({ behavior: "smooth", block: "start" });
};
const appendUseButton = (list, label, hex) => {
  const term = document.createElement("dt");
  const description = document.createElement("dd");
  const button = document.createElement("button");
  term.textContent = label;
  button.type = "button";
  button.className = "copy-btn";
  button.textContent = "Use as decode input";
  button.addEventListener("click", () => useAsCodecInput(hex));
  description.appendChild(button);
  list.append(term, description);
};

const sendBody = document.getElementById("send-body");
const compressInput = document.getElementById("compress-input");
const compressFormat = document.getElementById("compress-format");
const compressStatus = document.getElementById("compress-status");
const compressList = document.getElementById("compress-list");
const compressRunButton = document.getElementById("compress-run");
let compressCount = 0;
const setCompressStatus = (text, error) => {
  compressStatus.className = error ? "status error" : "status";
  compressStatus.textContent = text;
};
const readCompressInput = () => {
  const value = compressInput.value.trim();
  if (!value) throw new Error("No input yet.");
  return compressFormat.value === "hex" ? hexToBytes(value) : jsonToMsgpackBytes(value);
};
const appendActionButton = (list, label, caption, handler) => {
  const term = document.createElement("dt");
  const description = document.createElement("dd");
  const button = document.createElement("button");
  term.textContent = label;
  button.type = "button";
  button.className = "copy-btn";
  button.textContent = caption;
  button.addEventListener("click", handler);
  description.appendChild(button);
  list.append(term, description);
};
const useAsSendBody = (bytes) => {
  try {
    sendBody.value = stringifyJson(decodeMessagePack(bytes).value);
  } catch (error) {
    setCompressStatus(`Cannot convert the plaintext to JSON: ${error.message}`, true);
    return;
  }
  setSendStatus("Body filled from the Pack section. Check the URL and headers, then press “Send”.");
  document.getElementById("send").scrollIntoView({ behavior: "smooth", block: "start" });
};
const runCompress = async () => {
  compressList.replaceChildren();
  let bytes;
  try {
    bytes = readCompressInput();
  } catch (error) {
    setCompressStatus(error.message, true);
    return;
  }
  compressRunButton.disabled = true;
  setCompressStatus("Calling CompressRequest in the game…");
  try {
    const response = await authFetch("/html/compress", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ input_hex: bytesToHex(bytes) }),
    });
    const data = await response.json();
    if (!response.ok) throw new Error(data.error || `HTTP ${response.status}`);
    const scope = `compress:${++compressCount}`;
    appendDetail(compressList, scope, "Input", `${data.input_bytes} bytes of MessagePack`);
    appendDetail(compressList, scope, "Output", `${data.output_bytes} bytes · ${data.elapsed_ms} ms`);
    appendDetail(compressList, scope, "MessagePack given to the game (hex)", bytesToHex(bytes), true, true);
    if (data.output_text != null) {
      appendDetail(compressList, scope, "Body request (base64)", data.output_text, true);
    } else {
      appendDetail(compressList, scope, "Body request (hex)", data.output_hex, true);
    }
    appendActionButton(compressList, "Send request", "Use this plaintext in the Send section", () => useAsSendBody(bytes));
    setCompressStatus(`Packed: ${data.input_bytes} → ${data.output_bytes} bytes.`);
  } catch (error) {
    setCompressStatus(`Error: ${error.message}`, true);
  } finally {
    compressRunButton.disabled = false;
  }
};
compressRunButton.addEventListener("click", runCompress);
document.getElementById("compress-msgpack").addEventListener("click", () => {
  compressList.replaceChildren();
  let bytes;
  try {
    bytes = readCompressInput();
  } catch (error) {
    setCompressStatus(error.message, true);
    return;
  }
  const scope = `compress:${++compressCount}`;
  appendDetail(compressList, scope, "MessagePack (hex)", bytesToHex(bytes), true, true);
  setCompressStatus(`${bytes.length} bytes of MessagePack (the game was not called).`);
});
document.getElementById("compress-clear").addEventListener("click", () => {
  compressInput.value = "";
  compressList.replaceChildren();
  setCompressStatus("");
});

const sendSource = document.getElementById("send-source");
const sendUrl = document.getElementById("send-url");
const sendHeaders = document.getElementById("send-headers");
const sendSync = document.getElementById("send-sync");
const sendStatus = document.getElementById("send-status");
const sendList = document.getElementById("send-list");
const sendRunButton = document.getElementById("send-run");
let sendCount = 0;
let sourceKey = "";
function setSendStatus(text, error) {
  sendStatus.className = error ? "status error" : "status";
  sendStatus.textContent = text;
}
const populateSources = (events) => {
  const requests = events.filter((e) => e.direction === "request").reverse();
  const key = requests.map((e) => e.id).join(",");
  if (key === sourceKey) return;
  sourceKey = key;
  const previous = sendSource.value;
  sendSource.replaceChildren(new Option("— pick a traced request —", ""));
  for (const e of requests) sendSource.add(new Option(`#${e.id} ${e.method} ${e.endpoint}`, String(e.id)));
  sendSource.value = requests.some((e) => String(e.id) === previous) ? previous : "";
};
document.getElementById("send-load").addEventListener("click", () => {
  const id = sendSource.value;
  const event = latestEvents.find((e) => e.direction === "request" && String(e.id) === id);
  if (!event) {
    setSendStatus("Pick a request from the list first.", true);
    return;
  }
  sendUrl.value = event.endpoint || "";
  sendHeaders.value = event.request_headers || "";
  const hex = findPlaintextHex(event);
  if (!hex) {
    sendBody.value = "";
    setSendStatus(
      `Loaded the URL and headers of #${id}, but its plaintext is not in the pack/encrypt table ` +
      "(removed or pushed out of the buffer). Enter the JSON body.",
      true,
    );
    return;
  }
  try {
    const bytes = hexToBytes(hex);
    sendBody.value = stringifyJson(decodeMessagePack(bytes).value);
    if (msgpackRoundTrips(bytes)) {
      setSendStatus(`Loaded request #${id}. The re-encoded JSON matches the original plaintext byte for byte.`);
    } else {
      setSendStatus(
        `Loaded request #${id}, but the re-encoded JSON does NOT match the original plaintext byte for byte ` +
        "(for example numeric map keys or float32 numbers). The server may read it differently.",
        true,
      );
    }
  } catch (error) {
    sendBody.value = "";
    setSendStatus(`Cannot decode the plaintext of #${id}: ${error.message}`, true);
  }
});
const runSend = async () => {
  const url = sendUrl.value.trim();
  sendList.replaceChildren();
  if (!/^https?:\/\//i.test(url)) {
    setSendStatus("The URL must start with http:// or https://.", true);
    return;
  }
  if (!sendBody.value.trim()) {
    setSendStatus("No JSON body yet.", true);
    return;
  }
  let bytes;
  try {
    bytes = jsonToMsgpackBytes(sendBody.value);
  } catch (error) {
    setSendStatus(`Body: ${error.message}`, true);
    return;
  }
  const sync = sendSync.checked;
  if (!window.confirm(
    `Send the request to:\n${url}\n\n` +
    "The server may treat this as a new account action (not just a read).\n\n" +
    "The game will pack the request with the current session and SID" +
    (sync ? ", then take the new sid from the response as usual." : ". The game will NOT take the new sid, so its next request may be refused.") +
    "\nDo not use the game while sending (a few hundred ms).",
  )) return;
  sendRunButton.disabled = true;
  setSendStatus("Sending through the game engine…");
  try {
    const response = await authFetch("/html/replay-native", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        url,
        method: "POST",
        headers: parseHeaderLines(sendHeaders.value),
        body_hex: null,
        emulate_unity: false,
        plaintext_hex: bytesToHex(bytes),
        sync_session: sync,
      }),
    });
    const data = await response.json();
    if (!response.ok) throw new Error(data.error || `HTTP ${response.status}`);
    renderReplayResult({
      list: sendList, status: sendStatus, scope: `send:${++sendCount}`, label: "Send",
      url, method: "POST", data,
    });
  } catch (error) {
    setSendStatus(`Error: ${error.message}`, true);
  } finally {
    sendRunButton.disabled = false;
  }
};
sendRunButton.addEventListener("click", runSend);
document.getElementById("send-clear").addEventListener("click", () => {
  sendUrl.value = "";
  sendHeaders.value = "";
  sendBody.value = "";
  sendList.replaceChildren();
  setSendStatus("");
});
