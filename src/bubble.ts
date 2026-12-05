import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

type Content = {
  seq: number;
  text: string;
  buttons: { id: string; label: string }[];
  input: boolean;
  clipboard: string | null;
  can_look: boolean;
  app: string | null;
  auto_ask: string | null;
  ttl_ms: number | null;
};

const bubble = document.getElementById("bubble")!;
const textEl = document.getElementById("text")!;
const buttonsEl = document.getElementById("buttons")!;
const form = document.getElementById("ask") as HTMLFormElement;
const input = document.getElementById("q") as HTMLInputElement;
const chips = document.getElementById("chips")!;
const useClip = document.getElementById("use-clip") as HTMLButtonElement;
const look = document.getElementById("look") as HTMLButtonElement;

// Botones que se encienden y apagan: añaden contexto a la pregunta.
for (const chip of [useClip, look]) {
  chip.addEventListener("click", () => {
    chip.setAttribute("aria-pressed", String(chip.getAttribute("aria-pressed") !== "true"));
    input.focus();
  });
}
const pressed = (b: HTMLButtonElement) => !b.hidden && b.getAttribute("aria-pressed") === "true";

function setChips(c: Content): void {
  useClip.hidden = !c.clipboard;
  useClip.title = c.clipboard ? `«${c.clipboard}»` : "";
  look.hidden = !c.can_look;
  look.title = c.app ? `Coma lee el texto de ${c.app}. No se guarda nada.` : "Coma lee el texto de la ventana. No se guarda nada.";
  for (const b of [useClip, look]) b.setAttribute("aria-pressed", "false");
  chips.hidden = useClip.hidden && look.hidden;
}

let seq = 0;
let typer: number | undefined;
let closer: number | undefined;
let busy = false;

// Efecto de escritura: va soltando caracteres de una cola.
let queue = "";
function type(more: string): void {
  queue += more;
  if (typer !== undefined) return;
  typer = window.setInterval(() => {
    if (!queue) {
      clearInterval(typer);
      typer = undefined;
      return;
    }
    // Si llega mucho texto de golpe, escribe más deprisa.
    const n = queue.length > 40 ? 3 : 1;
    textEl.textContent += queue.slice(0, n);
    queue = queue.slice(n);
    textEl.scrollTop = textEl.scrollHeight;
  }, 28);
}

function resetText(text = ""): void {
  clearInterval(typer);
  typer = undefined;
  queue = "";
  textEl.textContent = "";
  textEl.classList.remove("dots");
  if (text) type(text);
}

function close(): void {
  clearTimeout(closer);
  bubble.classList.add("leaving");
  window.setTimeout(() => void invoke("bubble_close", { seq }), 180);
}

function closeLater(ms: number): void {
  clearTimeout(closer);
  closer = window.setTimeout(close, ms);
}

function render(c: Content): void {
  seq = c.seq;
  bubble.classList.remove("leaving");
  resetText(c.text);
  buttonsEl.replaceChildren(
    ...c.buttons.map((b, i) => {
      const el = document.createElement("button");
      el.textContent = b.label;
      if (i === 0) el.className = "main";
      el.addEventListener("click", () => void invoke("bubble_choice", { id: b.id }));
      return el;
    }),
  );
  form.hidden = !c.input;
  clearTimeout(closer);
  if (c.input) {
    setChips(c);
    input.placeholder = c.app && c.app.length <= 22 ? `¿Te ayudo con ${c.app}?` : "Pregúntame algo…";
    input.value = "";
    input.focus();
    // Has aceptado una propuesta de Coma: contesta sin que escribas nada.
    if (c.auto_ask) {
      input.value = c.auto_ask;
      form.requestSubmit();
    }
  } else if (c.ttl_ms) {
    closeLater(c.ttl_ms);
  }
}

form.addEventListener("submit", async (e) => {
  e.preventDefault();
  const question = input.value.trim();
  if (!question || busy) return;
  busy = true;
  input.value = "";
  input.disabled = true;
  const useClipboard = pressed(useClip);
  const lookAtScreen = pressed(look);
  chips.hidden = true;
  resetText(lookAtScreen ? "Déjame ver" : "");
  textEl.classList.add("dots");

  let answer = "";
  const onToken = new Channel<string>();
  onToken.onmessage = (t) => {
    if (!answer) {
      textEl.classList.remove("dots");
      if (lookAtScreen) resetText();
    }
    answer += t;
    // El bocadillo es texto plano: quitamos las marcas de Markdown que se cuelen.
    type(t.replace(/[*#]|\$\$/g, ""));
  };
  try {
    await invoke("ask", { question, useClipboard, look: lookAtScreen, onToken });
  } catch (err) {
    resetText(String(err));
  }
  busy = false;
  input.disabled = false;
  input.placeholder = "¿Algo más?";
  input.focus();
  // Sin seguir hablando, el bocadillo se va solo al rato.
  closeLater(Math.max(9000, answer.length * 90));
});

input.addEventListener("input", () => clearTimeout(closer));

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") close();
});

// Si se hace clic fuera mientras está preguntando, se cierra.
void getCurrentWindow().onFocusChanged(({ payload: focused }) => {
  if (!focused && !form.hidden && !busy && !input.value) closeLater(1200);
});

void listen<Content>("bubble://update", ({ payload }) => render(payload));
void invoke<Content>("bubble_pull").then(render);
