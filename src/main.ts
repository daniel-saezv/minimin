import { Gestures, IdleLife } from "./gestures";

const svg = document.getElementById("coma") as unknown as SVGSVGElement;
const hearts = svg.querySelector(".hearts") as SVGGElement;
const progress = svg.querySelector(".progress") as SVGGElement;
const progressFill = svg.querySelector(".progress .fill") as SVGRectElement;
const shadow = svg.querySelector(".shadow") as SVGEllipseElement;
const badge = svg.querySelector(".badge") as SVGGElement;
const badgeText = svg.querySelector(".badge text") as SVGTextElement;
const gestures = new Gestures(svg);
const life = new IdleLife(gestures);

const inTauri = "__TAURI_INTERNALS__" in window;
const DRAG_THRESHOLD_PX = 4;
const DOUBLE_CLICK_MS = 240;

async function invoke(cmd: string, args?: Record<string, unknown>): Promise<void> {
  if (!inTauri) return;
  const core = await import("@tauri-apps/api/core");
  await core.invoke(cmd, args);
}

// Corazones que salen al achucharla. Se borran solos al acabar la animación.
function spawnHearts(): void {
  const NS = "http://www.w3.org/2000/svg";
  [-34, 0, 30].forEach((x, i) => {
    const g = document.createElementNS(NS, "g");
    g.setAttribute("transform", `translate(${x} ${-150 - (i % 2) * 12})`);
    const p = document.createElementNS(NS, "path");
    p.setAttribute("class", "heart");
    p.setAttribute("d", "M0 4 C0 -4 10 -4 10 3 C10 -4 20 -4 20 4 C20 11 10 16 10 19 C10 16 0 11 0 4Z");
    g.appendChild(p);
    hearts.appendChild(g);
    window.setTimeout(() => g.remove(), 1200);
  });
}

function hug(): void {
  gestures.play("hug");
  spawnHearts();
}

// --- Estados que decide la app (dormir, pensar, hablar) ---
function setMood(mood: string): void {
  switch (mood) {
    case "sleeping":
      svg.classList.remove("thinking");
      svg.classList.add("sleeping");
      life.stop();
      break;
    case "awake":
      wake();
      break;
    case "thinking":
      svg.classList.remove("looking");
      svg.classList.add("thinking");
      break;
    case "yawn":
      wake();
      gestures.play("yawn");
      break;
    case "dnd":
      svg.classList.add("dnd");
      break;
    case "dnd-off":
      svg.classList.remove("dnd");
      break;
    case "walk-left":
    case "walk-right":
      svg.classList.add("walking", mood);
      break;
    case "looking":
      wake();
      svg.classList.add("looking");
      break;
    case "talking":
      svg.classList.remove("thinking");
      gestures.play("hop");
      break;
    case "ready":
      wake();
      gestures.play("hop");
      gestures.play("wag");
      break;
    case "happy":
      wake();
      gestures.play("hop");
      gestures.play("wag");
      break;
    default:
      svg.classList.remove("thinking", "looking", "walking", "walk-left", "walk-right");
  }
}

function wake(): void {
  if (!svg.classList.contains("sleeping")) return;
  svg.classList.remove("sleeping");
  life.start();
  gestures.play("hop");
}

function setBadge(n: number): void {
  badge.toggleAttribute("hidden", n <= 0);
  badgeText.textContent = n > 9 ? "9+" : String(n);
}

function setDownload(pct: number): void {
  const done = pct >= 100;
  progress.toggleAttribute("hidden", done);
  shadow.style.display = done ? "" : "none";
  progressFill.setAttribute("width", String((68 * Math.min(pct, 100)) / 100));
}

// --- Ratón: arrastrar, clic para hablar, doble clic para achuchar ---
let press: { x: number; y: number } | null = null;
let dragging = false;
let settle: number | undefined;
let pendingClick: number | undefined;

// Da el arrastre por acabado si la ventana lleva un rato sin moverse.
function scheduleDrop(ms: number): void {
  clearTimeout(settle);
  settle = window.setTimeout(drop, ms);
}

svg.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  press = { x: e.screenX, y: e.screenY };
});

svg.addEventListener("pointermove", async (e) => {
  if (!press || dragging) return;
  const moved = Math.hypot(e.screenX - press.x, e.screenY - press.y);
  if (moved < DRAG_THRESHOLD_PX) return;
  dragging = true;
  svg.classList.add("held");
  if (inTauri) {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    await getCurrentWindow().startDragging();
    // Por si se suelta sin llegar a mover la ventana.
    scheduleDrop(400);
  }
});

svg.addEventListener("pointerup", () => {
  if (press && !dragging) onClick();
  press = null;
  if (dragging && !inTauri) drop();
});

function onClick(): void {
  wake();
  if (pendingClick !== undefined) {
    clearTimeout(pendingClick);
    pendingClick = undefined;
    hug();
    return;
  }
  pendingClick = window.setTimeout(() => {
    pendingClick = undefined;
    gestures.play("hop");
    void invoke("pet_click");
  }, DOUBLE_CLICK_MS);
}

svg.addEventListener("pointerenter", () => svg.classList.add("curious"));
svg.addEventListener("pointerleave", () => {
  svg.classList.remove("curious");
  if (!dragging) press = null;
});

function drop(): void {
  if (!dragging) return;
  clearTimeout(settle);
  dragging = false;
  press = null;
  svg.classList.remove("held");
  gestures.play("land");
}

async function connectToApp(): Promise<void> {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  const { listen } = await import("@tauri-apps/api/event");
  const win = getCurrentWindow();

  // Durante el arrastre el sistema se queda con el ratón y no llega el
  // pointerup. Damos el arrastre por acabado cuando la ventana deja de moverse.
  await win.onMoved(() => {
    if (dragging) scheduleDrop(160);
  });

  // La bandeja del sistema avisa cuando Coma se pausa o se despierta.
  await listen<boolean>("coma://paused", ({ payload: paused }) => {
    if (paused) {
      life.stop();
    } else {
      life.start();
      gestures.play("hop");
    }
  });
  await listen<string>("coma://state", ({ payload }) => setMood(payload));
  await listen<number>("coma://download", ({ payload }) => setDownload(payload));
  await listen<number>("coma://badge", ({ payload }) => setBadge(payload));
}

if (inTauri) void connectToApp();
life.start();
window.setTimeout(() => gestures.play("hop"), 400);
