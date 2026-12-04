// Descarga llama-server de las releases oficiales de llama.cpp y deja el
// ejecutable y sus bibliotecas en src-tauri/binaries/llama/.
// Uso: node scripts/fetch-llama.mjs   (LLAMA_TAG=bNNNN para otra versión)

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// Versión fijada de llama.cpp. Cambiarla aquí para actualizar.
const PINNED_TAG = process.env.LLAMA_TAG || "b12969";

const OUT = join(import.meta.dirname, "..", "src-tauri", "binaries", "llama");
const exe = process.platform === "win32" ? "llama-server.exe" : "llama-server";

// Windows: build Vulkan, que usa cualquier gráfica (NVIDIA, AMD, Intel) sin
// instalar nada y, si no hay, sigue en el procesador. Mac: Metal ya va dentro.
const ASSETS = {
  "win32-x64": /-bin-win-vulkan-x64\.zip$/,
  "darwin-arm64": /-bin-macos-arm64\.(zip|tar\.gz)$/,
  "linux-x64": /-bin-ubuntu-x64\.(zip|tar\.gz)$/,
};

const versionFile = join(OUT, "VERSION");
const platformKey = `${process.platform}-${process.arch}`;
const wanted = `${PINNED_TAG} ${ASSETS[platformKey]?.source ?? ""}`;
if (existsSync(join(OUT, exe)) && existsSync(versionFile) && readFileSync(versionFile, "utf8").trim() === wanted) {
  console.log(`llama-server ya está en ${OUT}`);
  process.exit(0);
}

const platform = `${process.platform}-${process.arch}`;
const pattern = ASSETS[platform];
if (!pattern) {
  console.error(`No hay binarios de llama.cpp configurados para ${platform}.`);
  process.exit(1);
}

const headers = { "User-Agent": "minimin-build", Accept: "application/vnd.github+json" };
if (process.env.GITHUB_TOKEN) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
const api = "https://api.github.com/repos/ggml-org/llama.cpp/releases";

// Con "latest" recorremos las releases recientes y cogemos la primera que
// traiga el binario: llama.cpp publica a veces releases sin binarios.
async function getJson(url) {
  const res = await fetch(url, { headers });
  if (!res.ok) throw new Error(`GitHub respondió ${res.status} al pedir ${url}`);
  return res.json();
}
const candidates = PINNED_TAG === "latest"
  ? await getJson(`${api}?per_page=30`)
  : [await getJson(`${api}/tags/${PINNED_TAG}`)];
let release, asset;
for (const r of candidates) {
  if (r.draft) continue;
  const a = (r.assets || []).find((x) => pattern.test(x.name));
  if (a) { release = r; asset = a; break; }
}
if (!asset) {
  console.error(`Ninguna release tiene un binario para ${platform}. Revisadas:`);
  for (const r of candidates.slice(0, 5)) {
    console.error(`  ${r.tag_name}: ${(r.assets || []).map((a) => a.name).slice(0, 12).join(", ")}`);
  }
  process.exit(1);
}

console.log(`Descargando ${asset.name} (${(asset.size / 1e6).toFixed(1)} MB) de llama.cpp ${release.tag_name}…`);
const tmp = mkdtempSync(join(tmpdir(), "llama-"));
const archive = join(tmp, asset.name);
const bin = await fetch(asset.browser_download_url, { headers: { "User-Agent": "minimin-build" } });
if (!bin.ok) throw new Error(`Descarga fallida: ${bin.status}`);
writeFileSync(archive, Buffer.from(await bin.arrayBuffer()));

const extracted = join(tmp, "x");
mkdirSync(extracted);
if (asset.name.endsWith(".zip") && process.platform === "linux") {
  execFileSync("unzip", ["-q", archive, "-d", extracted]);
} else {
  // tar de Windows 10+ y macOS (bsdtar) también abre .zip.
  execFileSync("tar", ["-xf", archive, "-C", extracted]);
}

function find(dir, name) {
  for (const entry of readdirSync(dir)) {
    const p = join(dir, entry);
    if (statSync(p).isDirectory()) {
      const r = find(p, name);
      if (r) return r;
    } else if (entry === name) {
      return dir;
    }
  }
  return null;
}

const binDir = find(extracted, exe);
if (!binDir) throw new Error(`No encuentro ${exe} dentro de ${asset.name}`);

rmSync(OUT, { recursive: true, force: true });
mkdirSync(OUT, { recursive: true });
writeFileSync(join(OUT, ".gitkeep"), "");
const isLib = (f) => /\.(dll|dylib)$/.test(f) || /\.so(\.\d+)*$/.test(f);
let bytes = 0;
for (const f of readdirSync(binDir)) {
  if (f === exe || isLib(f)) {
    copyFileSync(join(binDir, f), join(OUT, f));
    bytes += statSync(join(OUT, f)).size;
    console.log(`  ${f}`);
  }
}
writeFileSync(versionFile, `${release.tag_name} ${pattern.source}\n`);
rmSync(tmp, { recursive: true, force: true });
console.log(`llama-server ${release.tag_name} listo: ${(bytes / 1e6).toFixed(1)} MB en ${OUT}`);
