// F3 viewer window: text / image / PDF / hex.
import { formatViewStatus, hexLines, imageStatus, groupThousands, modifierMap, setFnHeld, tcModifiers } from "./lib.mjs";

const T = window.__TAURI__;
const invoke = T.core.invoke;
const win = T.window.getCurrentWindow();
const query = new URLSearchParams(location.search);
const path = query.get("path") ?? "";
/** A copy from an archive or a server: its original location and where it came from. */
const shown = query.get("shown") ?? path;
const from = query.get("from");
/** Which Mac keys act as TC's Alt and Ctrl: as of opening (`open_viewer` passes them), then
 * whatever Configuration → Keyboard sets (`keys://modifiers` from the main window). */
let mods = modifierMap({ modifiers: { alt: query.get("alt"), ctrl: query.get("ctrl") } });
T.event
  .listen("keys://modifiers", (ev) => {
    mods = modifierMap({ modifiers: ev.payload });
  })
  .catch((e) => console.error("fxfm: keys://modifiers", e));
T.event
  .listen("keys://fn", (ev) => setFnHeld(ev.payload?.down))
  .catch((e) => console.error("fxfm: keys://fn", e));

const bodyEl = document.getElementById("vbody");
const statusEl = document.getElementById("vstatus");
const findEl = document.getElementById("vfind");
const findInput = document.getElementById("vfindinput");

const ENCODINGS = new Map([
  ["1", "UTF-8"],
  ["2", "windows-1250"],
  ["3", "ISO-8859-2"],
]);
let isText = false;

function setStatus(s) {
  statusEl.textContent = s;
}

function showText(c) {
  isText = true;
  const pre = document.createElement("pre");
  pre.className = "vtext";
  pre.textContent = c.text;
  bodyEl.replaceChildren(pre);
  setStatus(formatViewStatus(c.encoding, c.total, c.truncated));
}

function showHex(c) {
  isText = false;
  const pre = document.createElement("pre");
  pre.className = "vtext";
  pre.textContent = hexLines(c.bytes, c.offset).join("\n");
  bodyEl.replaceChildren(pre);
  const shown = c.bytes.length < c.total ? ` (first ${groupThousands(c.bytes.length)})` : "";
  setStatus(`Hex · ${groupThousands(c.total)} bytes${shown}`);
}

function showImage(c) {
  isText = false;
  const img = document.createElement("img");
  img.className = "vimage";
  // A copy was created by fxfm just now: no creation date. An archive keeps the entry's last
  // change on extracting; a server download does not, so it shows no date.
  const info = {
    path: shown,
    size: c.size,
    created: from ? null : c.created,
    modified: from === "server" ? null : c.modified,
  };
  // The pixel size is known once the image has loaded.
  img.addEventListener("load", () => setStatus(imageStatus({ ...info, width: img.naturalWidth, height: img.naturalHeight })));
  img.addEventListener("error", () => setStatus(`${shown} · Cannot load image`));
  img.src = T.core.convertFileSrc(path);
  bodyEl.replaceChildren(img);
  setStatus(imageStatus(info));
}

function showPdf() {
  isText = false;
  const bar = document.createElement("div");
  bar.className = "vbar";
  const btn = document.createElement("button");
  btn.type = "button";
  btn.textContent = "Open in Quick Look";
  btn.addEventListener("click", () => invoke("quick_look", { path }).catch((err) => setStatus(String(err))));
  bar.append(btn);
  const f = document.createElement("iframe");
  f.className = "vpdf";
  f.src = T.core.convertFileSrc(path);
  bodyEl.replaceChildren(bar, f);
  setStatus(path);
}

function render(c) {
  switch (c.kind) {
    case "text": return showText(c);
    case "image": return showImage(c);
    case "pdf": return showPdf();
    case "hex": return showHex(c);
    default: setStatus(`Unsupported content: ${c.kind}`);
  }
}

let statusBeforeFind = "";

function openFind() {
  statusBeforeFind = statusEl.textContent === "Not found" ? statusBeforeFind : statusEl.textContent;
  findEl.hidden = false;
  findInput.focus();
  findInput.select();
}

function closeFind() {
  findEl.hidden = true;
  findInput.blur();
}

document.addEventListener("keydown", (e) => {
  if (e.target === findInput) {
    if (e.key === "Escape") {
      e.preventDefault();
      closeFind();
    } else if (e.key === "Enter") {
      e.preventDefault();
      setStatus(window.find(findInput.value, false, e.shiftKey, true) ? statusBeforeFind : "Not found");
    }
    return;
  }
  const m = tcModifiers(e, mods);
  const close = e.key === "Escape" || e.code === "F3" || (m.ctrl && e.code === "KeyW");
  if (close) {
    e.preventDefault();
    win.close();
  } else if (m.ctrl && e.code === "KeyF") {
    e.preventDefault();
    if (isText) openFind();
  } else if (isText && !m.any && ENCODINGS.has(e.key)) {
    e.preventDefault();
    load(invoke("view_text_as", { path, encoding: ENCODINGS.get(e.key) }));
  }
});

/** Shows "Loading…", then renders after a frame so the window paints first. */
function load(promise) {
  setStatus("Loading…");
  promise
    .then((c) => new Promise((r) => requestAnimationFrame(() => r(c))))
    .then(render, (err) => setStatus(`Cannot view: ${err}`));
}

load(invoke("view_content", { path }));
