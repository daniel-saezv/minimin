import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

type Content = {
  seq: number;
  text: string;
  buttons: { id: string; label: string }[];
  input: boolean;
  ttl_ms: number | null;
};

const bubble = document.getElementById("bubble")!;
const textEl = document.getElementById("text")!;
const buttonsEl = document.getElementById("buttons")!;
const form = document.getElementById("ask") as HTMLFormElement;
const input = document.getElementById("q") as HTMLInputElement;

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
    input.value = "";
    input.focus();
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
  resetText();
  textEl.classList.add("dots");

  let answer = "";
  const onToken = new Channel<string>();
  onToken.onmessage = (t) => {
    if (!answer) textEl.classList.remove("dots");
    answer += t;
    // El bocadillo es texto plano: quitamos las marcas de Markdown que se cuelen.
    type(t.replace(/[*#]|\$\$/g, ""));
  };
  try {
    await invoke("ask", { question, onToken });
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
