import { Gestures, IdleLife } from "./gestures";

const svg = document.getElementById("coma") as unknown as SVGSVGElement;
const hearts = svg.querySelector(".hearts") as SVGGElement;
const gestures = new Gestures(svg);
const life = new IdleLife(gestures);

const inTauri = "__TAURI_INTERNALS__" in window;
const DRAG_THRESHOLD_PX = 4;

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

// Arrastrar o achuchar: si el puntero se mueve unos píxeles con el botón
// pulsado, movemos la ventana; si no, es un clic y Coma recibe un achuchón.
let press: { x: number; y: number } | null = null;
let dragging = false;
let settle: number | undefined;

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
  if (press && !dragging) hug();
  press = null;
  if (dragging && !inTauri) drop();
});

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
}

if (inTauri) void connectToApp();
life.start();
window.setTimeout(() => gestures.play("hop"), 400);
