// El bocadillo: una línea que anuncia algo y se va sola. Si anuncia
// tarjetas, un clic abre el Hilo, donde está todo entero.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type Content = {
  seq: number;
  text: string;
  buttons: { id: string; label: string }[];
  ttl_ms: number | null;
  opens_hilo: boolean;
};

const bubble = document.getElementById("bubble")!;
const textEl = document.getElementById("text")!;
const buttonsEl = document.getElementById("buttons")!;

let seq = 0;
let opensHilo = false;
let closer: number | undefined;

function close(): void {
  clearTimeout(closer);
  bubble.classList.add("leaving");
  window.setTimeout(() => void invoke("bubble_close", { seq }), 180);
}

function render(c: Content): void {
  seq = c.seq;
  opensHilo = c.opens_hilo;
  bubble.classList.remove("leaving");
  bubble.classList.toggle("link", c.opens_hilo);
  textEl.textContent = c.text;
  buttonsEl.replaceChildren(
    ...c.buttons.map((b, i) => {
      const el = document.createElement("button");
      el.textContent = b.label;
      if (i === 0) el.className = "main";
      el.addEventListener("click", (e) => {
        e.stopPropagation();
        void invoke("bubble_choice", { id: b.id });
      });
      return el;
    }),
  );
  clearTimeout(closer);
  if (c.ttl_ms) closer = window.setTimeout(close, c.ttl_ms);
}

bubble.addEventListener("click", () => {
  if (opensHilo) void invoke("bubble_open_hilo");
});
// Mientras se lee (ratón encima), no se va.
bubble.addEventListener("pointerenter", () => clearTimeout(closer));
bubble.addEventListener("pointerleave", () => {
  if (!buttonsEl.childElementCount) closer = window.setTimeout(close, 2500);
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") close();
});

void listen<Content>("bubble://update", ({ payload }) => render(payload));
void invoke<Content>("bubble_pull").then(render);
