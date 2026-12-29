// Photos and drawings in notes: files in the notes folder's attachments folder,
// each named by a line in the note, such as ![[Photo 2026-12-29 121530 a1b2.jpg]].

const IMAGE_FILE = /\.(jpe?g|png|webp|gif|svg|avif|bmp|heic)$/i;
const IMAGE_LINE = /^\s*(?:!\[\[([^\]|#]+)[^\]]*\]\]|!\[([^\]]*)\]\((?:<([^>]+)>|([^)\s]+))(?:\s+"[^"]*")?\))\s*$/;
/** Longest side of a photo added here, in pixels. */
const MAX_SIDE = 2048;

/** The image a line consists of ({ file } in the folder or { url } on the web), or null. */
function imageOnly(line) {
  const m = line.match(IMAGE_LINE);
  if (!m) return null;
  const path = m[1] || m[3] || m[4];
  if (/^https?:\/\//.test(path)) return m[1] ? null : { url: path };
  let file = path.trim().split("/").pop();
  if (!m[1]) {
    try {
      file = decodeURIComponent(file);
    } catch {} // a plain % in the name
  }
  return IMAGE_FILE.test(file) ? { file } : null;
}

function imageHTML(image) {
  const file = image.file || "";
  const src = image.url || T.core.convertFileSrc(file, "stickyimg");
  return `<span class="pic" data-file="${esc(file)}"><img src="${esc(src)}" alt="" draggable="false" referrerpolicy="no-referrer"><span class="pic-none">${ICON.image} Image not on this computer yet</span></span>`;
}

/** Images written inside a line of text. Runs on text that is already escaped. */
function inlineImages(html) {
  return html.replace(/!\[\[([^\]|#]+)[^\]]*\]\]/g, (raw, path) => {
    const file = path.trim().split("/").pop();
    if (!IMAGE_FILE.test(file)) return raw;
    const plain = file.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
    return `<img class="pic-inline" src="${esc(T.core.convertFileSrc(plain, "stickyimg"))}" alt="" draggable="false">`;
  });
}

// Load and error events don't bubble, but can be caught on the way down.
document.addEventListener("error", (e) => {
  const pic = e.target.closest && e.target.closest(".pic");
  if (pic) pic.classList.add("missing");
}, true);
document.addEventListener("load", (e) => {
  const pic = e.target.closest && e.target.closest(".pic");
  if (pic) pic.classList.remove("missing");
}, true);
// A missing image may have arrived with the sync that changed the folder.
listen("notes-changed", () => {
  for (const img of document.querySelectorAll(".pic.missing img")) img.src = img.src.split("?")[0] + "?t=" + Date.now();
});

/** The image files in a paste or a drop. */
function imageFiles(data) {
  return [...((data && data.files) || [])].filter((f) => f.type.startsWith("image/") || IMAGE_FILE.test(f.name));
}

/** Calls back with the picture on the clipboard, for a paste event that has
 * nothing in it: on Linux the web view leaves pictures out. */
async function pastedPicture(data, onFiles) {
  if (data && data.types.length) return;
  const png = await invoke("clipboard_image").catch(() => null);
  if (png && png.byteLength) onFiles([new File([png], "Pasted.png", { type: "image/png" })]);
}

function toBlob(canvas, type, quality) {
  return new Promise((ok, fail) => canvas.toBlob((b) => (b ? ok(b) : fail(new Error("Couldn't save that image."))), type, quality));
}

/** Draws a photo again at a sensible size. The new file has none of the
 * original's hidden data, such as where it was taken. */
async function shrink(file) {
  if (file.type === "image/gif") return { blob: file, ext: "gif" }; // it may move
  const url = URL.createObjectURL(file);
  try {
    const img = new Image();
    img.src = url;
    try {
      await img.decode();
    } catch {
      throw new Error(`"${file.name}" is a kind of image this computer can't open.`);
    }
    const w = img.naturalWidth || 1024;
    const h = img.naturalHeight || 1024;
    const scale = Math.min(1, MAX_SIDE / Math.max(w, h));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(w * scale));
    canvas.height = Math.max(1, Math.round(h * scale));
    const c = canvas.getContext("2d");
    const photo = /jpe?g|hei[cf]|avif/.test(file.type);
    c.imageSmoothingQuality = "high";
    c.drawImage(img, 0, 0, canvas.width, canvas.height);
    if (!photo) {
      // Screenshots stay sharp and keep see-through parts, unless that makes a huge file.
      const png = await toBlob(canvas, "image/png");
      if (png.size < 2e6) return { blob: png, ext: "png" };
      c.globalCompositeOperation = "destination-over";
      c.fillStyle = "#fff";
      c.fillRect(0, 0, canvas.width, canvas.height);
    }
    return { blob: await toBlob(canvas, "image/jpeg", 0.85), ext: "jpg" };
  } finally {
    URL.revokeObjectURL(url);
  }
}

async function storeImage(blob, kind, ext) {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  return invoke("add_image", bytes, { headers: { "x-kind": kind, "x-ext": ext } });
}

/** Saves image files; returns the note lines that show them. */
async function addPhotos(files) {
  const lines = [];
  for (const f of files) {
    const { blob, ext } = await shrink(f);
    lines.push(`![[${await storeImage(blob, "Photo", ext)}]]`);
  }
  return lines;
}

/** Lets the user choose image files. */
function choosePhotos(onFiles) {
  const input = document.createElement("input");
  input.type = "file";
  input.accept = "image/*";
  input.multiple = true;
  input.style.display = "none";
  document.body.appendChild(input); // some web views ignore one that isn't in the page
  input.addEventListener("change", () => {
    const files = [...input.files];
    input.remove();
    if (files.length) onFiles(files);
  });
  input.addEventListener("cancel", () => input.remove());
  input.click();
}

/** Opens the drawing board. Returns the note line for the drawing, "" when it was emptied, null when cancelled. */
async function drawLine(oldFile) {
  const old = oldFile ? await invoke("read_drawing", { name: oldFile }) : null;
  if (oldFile && !old) return null;
  const svg = await openDrawing(old);
  if (!svg) return svg;
  return `![[${await storeImage(new Blob([svg]), "Drawing", "svg")}]]`;
}
