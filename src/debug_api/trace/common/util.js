const formatTime = (timestamp) => new Date(timestamp).toLocaleTimeString();
const cell = (row, value, code) => {
  const td = document.createElement("td");
  const content = code ? document.createElement("code") : td;
  content.textContent = value;
  if (code) {
    td.appendChild(content);
  }
  row.appendChild(td);
};
class MpFloat {
  constructor(value) {
    this.value = value;
  }
}
class JsonObject {
  constructor() {
    this.entries = [];
  }
}
const NUM_MARK = "@@num@@";
const stringifyJson = (value) =>
  JSON.stringify(
    value,
    (key, v) => {
      if (typeof v === "bigint") return NUM_MARK + v.toString();
      if (v instanceof MpFloat) {
        if (!Number.isFinite(v.value)) return null;
        return NUM_MARK + (Number.isInteger(v.value) ? v.value.toFixed(1) : String(v.value));
      }
      return v;
    },
    2,
  ).replace(/"@@num@@(-?[0-9.eE+-]+)"/g, "$1");
const decodeMessagePack = (bytes) => {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let pos = 0;
  const need = (n) => { if (pos + n > bytes.length) throw new Error("hex is shorter than the declared length"); };
  const u8 = () => { need(1); return bytes[pos++]; };
  const i8 = () => { need(1); return view.getInt8(pos++); };
  const u16 = () => { need(2); const v = view.getUint16(pos); pos += 2; return v; };
  const u32 = () => { need(4); const v = view.getUint32(pos); pos += 4; return v; };
  const str = (n) => { need(n); const v = new TextDecoder().decode(bytes.subarray(pos, pos + n)); pos += n; return v; };
  const bytesHex = (n) => {
    need(n);
    const v = Array.from(bytes.subarray(pos, pos + n), (b) => b.toString(16).padStart(2, "0")).join("");
    pos += n;
    return v;
  };
  const ext = (type, n) => ({ ext: type, hex: bytesHex(n) });
  const big = (v) =>
    v <= BigInt(Number.MAX_SAFE_INTEGER) && v >= BigInt(Number.MIN_SAFE_INTEGER) ? Number(v) : v;
  const arr = (n) => { const out = []; for (let i = 0; i < n; i++) out.push(val()); return out; };
  const map = (n) => {
    const out = {};
    for (let i = 0; i < n; i++) {
      const k = val();
      out[typeof k === "string" ? k : String(k)] = val();
    }
    return out;
  };
  const val = () => {
    need(1);
    const b = bytes[pos++];
    if (b <= 0x7f) return b;
    if (b >= 0xe0) return b - 0x100;
    if (b <= 0x8f) return map(b & 0x0f);
    if (b <= 0x9f) return arr(b & 0x0f);
    if (b <= 0xbf) return str(b & 0x1f);
    if (b === 0xc0) return null;
    if (b === 0xc2) return false;
    if (b === 0xc3) return true;
    if (b === 0xc4) return { bin: bytesHex(u8()) };
    if (b === 0xc5) return { bin: bytesHex(u16()) };
    if (b === 0xc6) return { bin: bytesHex(u32()) };
    if (b === 0xc7) return ext(i8(), u8());
    if (b === 0xc8) return ext(i8(), u16());
    if (b === 0xc9) return ext(i8(), u32());
    if (b === 0xca) { need(4); const v = view.getFloat32(pos); pos += 4; return new MpFloat(v); }
    if (b === 0xcb) { need(8); const v = view.getFloat64(pos); pos += 8; return new MpFloat(v); }
    if (b === 0xcc) return u8();
    if (b === 0xcd) return u16();
    if (b === 0xce) return u32();
    if (b === 0xcf) { need(8); const v = big(view.getBigUint64(pos)); pos += 8; return v; }
    if (b === 0xd0) return i8();
    if (b === 0xd1) { need(2); const v = view.getInt16(pos); pos += 2; return v; }
    if (b === 0xd2) { need(4); const v = view.getInt32(pos); pos += 4; return v; }
    if (b === 0xd3) { need(8); const v = big(view.getBigInt64(pos)); pos += 8; return v; }
    if (b === 0xd4) return ext(i8(), 1);
    if (b === 0xd5) return ext(i8(), 2);
    if (b === 0xd6) return ext(i8(), 4);
    if (b === 0xd7) return ext(i8(), 8);
    if (b === 0xd8) return ext(i8(), 16);
    if (b === 0xd9) return str(u8());
    if (b === 0xda) return str(u16());
    if (b === 0xdb) return str(u32());
    if (b === 0xdc) return arr(u16());
    if (b === 0xdd) return arr(u32());
    if (b === 0xde) return map(u16());
    if (b === 0xdf) return map(u32());
    throw new Error("byte 0x" + b.toString(16) + " is invalid");
  };
  const value = val();
  return { value, rest: bytes.length - pos };
};

const hexToBytes = (hex) => {
  const clean = String(hex).replace(/^0x/i, "").replace(/[^0-9a-f]/gi, "");
  if (!clean.length || clean.length % 2) throw new Error("not a valid hex string");
  const bytes = new Uint8Array(clean.length / 2);
  for (let i = 0; i < bytes.length; i++) bytes[i] = parseInt(clean.slice(i * 2, i * 2 + 2), 16);
  return bytes;
};

const decodeMsgpackHex = (hex) => {
  const { value, rest } = decodeMessagePack(hexToBytes(hex));
  const out = stringifyJson(value);
  return rest ? `${out}\n\n… ${rest} more bytes not read.` : out;
};

const parseJsonText = (text) => {
  let pos = 0;
  const numberPattern = /-?(?:0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?/y;
  const escapes = { '"': '"', "\\": "\\", "/": "/", b: "\b", f: "\f", n: "\n", r: "\r", t: "\t" };
  const fail = (message) => {
    throw new Error(`JSON error at character ${pos}: ${message}`);
  };
  const skipSpace = () => {
    while (pos < text.length && " \t\r\n".includes(text[pos])) pos++;
  };
  const literal = (word, value) => {
    if (!text.startsWith(word, pos)) fail("invalid value");
    pos += word.length;
    return value;
  };
  const string = () => {
    pos++;
    let out = "";
    for (;;) {
      if (pos >= text.length) fail("unterminated string");
      const ch = text[pos++];
      if (ch === '"') return out;
      if (ch === "\\") {
        const esc = text[pos++];
        if (esc !== undefined && Object.prototype.hasOwnProperty.call(escapes, esc)) {
          out += escapes[esc];
        } else if (esc === "u") {
          const hex = text.slice(pos, pos + 4);
          if (!/^[0-9a-fA-F]{4}$/.test(hex)) fail("\\u needs 4 hex digits");
          out += String.fromCharCode(parseInt(hex, 16));
          pos += 4;
        } else {
          fail("invalid escape");
        }
      } else if (ch < " ") {
        fail("control characters in a string must be escaped");
      } else {
        out += ch;
      }
    }
  };
  const number = () => {
    numberPattern.lastIndex = pos;
    const match = numberPattern.exec(text);
    if (!match) fail("invalid value");
    pos += match[0].length;
    return match[1] || match[2] ? new MpFloat(Number(match[0])) : BigInt(match[0]);
  };
  const value = (depth) => {
    if (depth > 64) fail("nested too deep (at most 64 levels)");
    skipSpace();
    const ch = text[pos];
    if (ch === "{") {
      pos++;
      const object = new JsonObject();
      skipSpace();
      if (text[pos] === "}") {
        pos++;
        return object;
      }
      for (;;) {
        skipSpace();
        if (text[pos] !== '"') fail("expected a string key");
        const key = string();
        skipSpace();
        if (text[pos] !== ":") fail("missing :");
        pos++;
        object.entries.push([key, value(depth + 1)]);
        skipSpace();
        const next = text[pos];
        if (next === "}") {
          pos++;
          return object;
        }
        if (next !== ",") fail("expected , or }");
        pos++;
      }
    }
    if (ch === "[") {
      pos++;
      const items = [];
      skipSpace();
      if (text[pos] === "]") {
        pos++;
        return items;
      }
      for (;;) {
        items.push(value(depth + 1));
        skipSpace();
        const next = text[pos];
        if (next === "]") {
          pos++;
          return items;
        }
        if (next !== ",") fail("expected , or ]");
        pos++;
      }
    }
    if (ch === '"') return string();
    if (ch === "t") return literal("true", true);
    if (ch === "f") return literal("false", false);
    if (ch === "n") return literal("null", null);
    return number();
  };
  const result = value(0);
  skipSpace();
  if (pos < text.length) fail("extra data after the JSON value");
  return result;
};

const encodeMessagePack = (root) => {
  const chunks = [];
  const encoder = new TextEncoder();
  const isHex = (s) => typeof s === "string" && /^(?:[0-9a-fA-F]{2})*$/.test(s);
  const toBytes = (hex) => Uint8Array.from(hex.match(/../g) || [], (h) => parseInt(h, 16));
  const push = (...bytes) => chunks.push(Uint8Array.from(bytes));
  const bigEndian = (width, n) => {
    const out = new Uint8Array(width);
    let v = BigInt(n);
    for (let i = width - 1; i >= 0; i--) {
      out[i] = Number(v & 0xffn);
      v >>= 8n;
    }
    chunks.push(out);
  };
  const sized = (n, fixBase, fixMax, mark8, mark16, mark32) => {
    if (fixBase !== null && n <= fixMax) push(fixBase | n);
    else if (mark8 !== null && n <= 0xff) { push(mark8); bigEndian(1, n); }
    else if (n <= 0xffff) { push(mark16); bigEndian(2, n); }
    else { push(mark32); bigEndian(4, n); }
  };
  const integer = (v) => {
    if (v >= 0n) {
      if (v <= 0x7fn) return push(Number(v));
      if (v <= 0xffn) { push(0xcc); return bigEndian(1, v); }
      if (v <= 0xffffn) { push(0xcd); return bigEndian(2, v); }
      if (v <= 0xffffffffn) { push(0xce); return bigEndian(4, v); }
      if (v <= 0xffffffffffffffffn) { push(0xcf); return bigEndian(8, v); }
    } else {
      if (v >= -32n) return push(Number(v) & 0xff);
      if (v >= -128n) { push(0xd0); return bigEndian(1, BigInt.asUintN(8, v)); }
      if (v >= -32768n) { push(0xd1); return bigEndian(2, BigInt.asUintN(16, v)); }
      if (v >= -2147483648n) { push(0xd2); return bigEndian(4, BigInt.asUintN(32, v)); }
      if (v >= -9223372036854775808n) { push(0xd3); return bigEndian(8, BigInt.asUintN(64, v)); }
    }
    throw new Error(`integer ${v} is outside MessagePack's 64-bit range`);
  };
  const field = (object, name) => {
    const found = object.entries.filter(([key]) => key === name);
    return found.length === 1 ? found[0][1] : undefined;
  };
  const write = (v) => {
    if (v === null) return push(0xc0);
    if (v === true) return push(0xc3);
    if (v === false) return push(0xc2);
    if (typeof v === "bigint") return integer(v);
    if (v instanceof MpFloat) {
      const out = new Uint8Array(8);
      new DataView(out.buffer).setFloat64(0, v.value);
      push(0xcb);
      chunks.push(out);
      return;
    }
    if (typeof v === "string") {
      const bytes = encoder.encode(v);
      sized(bytes.length, 0xa0, 31, 0xd9, 0xda, 0xdb);
      chunks.push(bytes);
      return;
    }
    if (Array.isArray(v)) {
      sized(v.length, 0x90, 15, null, 0xdc, 0xdd);
      v.forEach(write);
      return;
    }
    if (v instanceof JsonObject) {
      const binHex = v.entries.length === 1 ? field(v, "bin") : undefined;
      if (isHex(binHex)) {
        const bytes = toBytes(binHex);
        sized(bytes.length, null, 0, 0xc4, 0xc5, 0xc6);
        chunks.push(bytes);
        return;
      }
      const extType = v.entries.length === 2 ? field(v, "ext") : undefined;
      const extHex = v.entries.length === 2 ? field(v, "hex") : undefined;
      if (typeof extType === "bigint" && extType >= -128n && extType <= 127n && isHex(extHex)) {
        const bytes = toBytes(extHex);
        const fixed = { 1: 0xd4, 2: 0xd5, 4: 0xd6, 8: 0xd7, 16: 0xd8 }[bytes.length];
        if (fixed) push(fixed);
        else if (bytes.length <= 0xff) { push(0xc7); bigEndian(1, bytes.length); }
        else if (bytes.length <= 0xffff) { push(0xc8); bigEndian(2, bytes.length); }
        else { push(0xc9); bigEndian(4, bytes.length); }
        push(Number(BigInt.asUintN(8, extType)));
        chunks.push(bytes);
        return;
      }
      sized(v.entries.length, 0x80, 15, null, 0xde, 0xdf);
      for (const [key, item] of v.entries) {
        write(key);
        write(item);
      }
      return;
    }
    throw new Error("this data type cannot be encoded");
  };
  write(root);
  const total = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.length;
  }
  return out;
};

const bytesToHex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
const jsonToMsgpackBytes = (text) => encodeMessagePack(parseJsonText(text));
const msgpackRoundTrips = (bytes) => {
  try {
    const { value, rest } = decodeMessagePack(bytes);
    if (rest) return false;
    const again = jsonToMsgpackBytes(stringifyJson(value));
    return again.length === bytes.length && again.every((b, i) => b === bytes[i]);
  } catch (error) {
    return false;
  }
};

const copyValue = async (text, button) => {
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
  window.setTimeout(() => {
    button.textContent = "Copy";
  }, 1200);
};
const detailState = new Map();
const stateFor = (scope) => {
  if (!detailState.has(scope)) detailState.set(scope, { open: new Set(), decoded: new Set() });
  return detailState.get(scope);
};
const appendDetail = (list, scope, label, value, raw, hex) => {
  const text = value == null ? "" : String(value);
  const state = stateFor(scope);
  const term = document.createElement("dt");
  const description = document.createElement("dd");
  term.textContent = label;
  const content = document.createElement(raw ? "pre" : "span");
  content.className = raw ? "raw" : "detail-text";
  let shown = text;
  if (hex && state.decoded.has(label)) {
    try {
      shown = decodeMsgpackHex(text);
    } catch (error) {
      state.decoded.delete(label);
    }
  }
  content.textContent = shown;
  const actions = document.createElement("div");
  actions.className = "detail-actions";
  const copyButton = document.createElement("button");
  copyButton.type = "button";
  copyButton.className = "copy-btn";
  copyButton.textContent = "Copy";
  copyButton.title = `Copy ${label}`;
  copyButton.addEventListener("click", () => copyValue(content.textContent, copyButton));
  actions.appendChild(copyButton);
  if (raw && text.length > 256) {
    content.classList.toggle("collapsed", !state.open.has(label));
    const toggle = document.createElement("button");
    toggle.type = "button";
    toggle.className = "copy-btn";
    toggle.textContent = state.open.has(label) ? "Collapse" : "Expand";
    toggle.addEventListener("click", () => {
      const collapsed = content.classList.toggle("collapsed");
      toggle.textContent = collapsed ? "Expand" : "Collapse";
      if (collapsed) state.open.delete(label);
      else state.open.add(label);
    });
    actions.appendChild(toggle);
  }
  if (hex) {
    content.classList.add("decodable");
    content.title = "Click to decode MessagePack from hex";
    content.addEventListener("click", () => {
      if (state.decoded.has(label) || content.dataset.decodeError === "1") {
        state.decoded.delete(label);
        content.dataset.decodeError = "";
        content.textContent = text;
        return;
      }
      try {
        content.textContent = decodeMsgpackHex(text);
        state.decoded.add(label);
      } catch (error) {
        content.textContent = `Cannot decode MessagePack: ${error.message}`;
        content.dataset.decodeError = "1";
      }
    });
  }
  description.append(content, actions);
  list.append(term, description);
};
