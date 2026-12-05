// Descarga whisper-cli (whisper.cpp) de sus releases oficiales y lo deja en
// src-tauri/binaries/whisper/. Es lo que deja a Coma oír, sin red: tu voz se
// pasa a texto en tu equipo. Solo Windows por ahora; en el resto deja la
// carpeta vacía y Coma no ofrece la voz.
// Uso: node scripts/fetch-whisper.mjs   (WHISPER_TAG=bNNNN para otra versión)

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

// Versión fijada. La build «x64» es solo CPU: para frases cortas basta y no
// choca con la gráfica que usa llama.cpp.
const PINNED_TAG = process.env.WHISPER_TAG || "b5454";
const OUT = join(import.meta.dirname, "..", "src-tauri", "binaries", "whisper");
const exe = "whisper-cli.exe";
const ASSET = /^whisper-bin-x64\.zip$/;

mkdirSync(OUT, { recursive: true });
writeFileSync(join(OUT, ".gitkeep"), "");
if (`${process.platform}-${process.arch}` !== "win32-x64") {
  console.log("whisper-cli: solo se incluye en Windows x64 por ahora.");
  process.exit(0);
}
const versionFile = join(OUT, "VERSION");
if (existsSync(join(OUT, exe)) && existsSync(versionFile) && readFileSync(versionFile, "utf8").trim() === PINNED_TAG) {
  console.log(`whisper-cli ya está en ${OUT}`);
  process.exit(0);
}

const headers = { "User-Agent": "minimin-build", Accept: "application/vnd.github+json" };
if (process.env.GITHUB_TOKEN) headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
const res = await fetch(`https://api.github.com/repos/ggml-org/whisper.cpp/releases/tags/${PINNED_TAG}`, { headers });
if (!res.ok) throw new Error(`GitHub respondió ${res.status}`);
const release = await res.json();
const asset = (release.assets || []).find((a) => ASSET.test(a.name));
if (!asset) throw new Error(`La release ${PINNED_TAG} no trae ${ASSET.source}: ${(release.assets || []).map((a) => a.name).join(", ")}`);

console.log(`Descargando ${asset.name} (${(asset.size / 1e6).toFixed(1)} MB) de whisper.cpp ${PINNED_TAG}…`);
const tmp = mkdtempSync(join(tmpdir(), "whisper-"));
const archive = join(tmp, asset.name);
const bin = await fetch(asset.browser_download_url, { headers: { "User-Agent": "minimin-build" } });
if (!bin.ok) throw new Error(`Descarga fallida: ${bin.status}`);
writeFileSync(archive, Buffer.from(await bin.arrayBuffer()));
const extracted = join(tmp, "x");
mkdirSync(extracted);
execFileSync("tar", ["-xf", archive, "-C", extracted]);

function find(dir) {
  for (const entry of readdirSync(dir)) {
    const p = join(dir, entry);
    if (statSync(p).isDirectory()) {
      const r = find(p);
      if (r) return r;
    } else if (entry === exe) {
      return dir;
    }
  }
  return null;
}
const binDir = find(extracted);
if (!binDir) throw new Error(`No encuentro ${exe} dentro de ${asset.name}`);

for (const f of readdirSync(OUT)) if (f !== ".gitkeep") rmSync(join(OUT, f), { recursive: true, force: true });
let bytes = 0;
for (const f of readdirSync(binDir)) {
  if (f === exe || f.endsWith(".dll")) {
    copyFileSync(join(binDir, f), join(OUT, f));
    bytes += statSync(join(OUT, f)).size;
    console.log(`  ${f}`);
  }
}
writeFileSync(versionFile, `${PINNED_TAG}\n`);
rmSync(tmp, { recursive: true, force: true });
console.log(`whisper-cli ${PINNED_TAG} listo: ${(bytes / 1e6).toFixed(1)} MB en ${OUT}`);
