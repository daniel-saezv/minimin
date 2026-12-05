// El Hilo de Coma: tarjetas con cosas hechas, un campo para pedirle algo y
// «Lo que hice hoy». Todo el estado vive en Rust; aquí solo se pinta.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

type Action = { id: string; label: string; primary: boolean };
type Card = {
  id: number;
  recipe: string;
  source: string;
  brain: string;
  title: string;
  body: string;
  lines: string[];
  line_actions: string[];
  actions: Action[];
  created: number;
  busy: boolean;
  error: string | null;
  status: string | null;
  form: string | null;
};
type Entry = { id: number; time: number; recipe: string; text: string; undo: unknown; undone: boolean };
type Snapshot = { cards: Card[]; journal: Entry[] };
type Init = {
  state: Snapshot;
  clipboard: string | null;
  can_look: boolean;
  app: string | null;
  learning: number | null;
  focus_input: boolean;
  can_talk: boolean;
};

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const list = $<HTMLElement>("list");
const journal = $<HTMLUListElement>("journal");
const journalWrap = $<HTMLElement>("journal-wrap");
const sub = $<HTMLElement>("sub");
const form = $<HTMLFormElement>("ask");
const input = $<HTMLInputElement>("q");
const chips = $<HTMLElement>("chips");
const useClip = $<HTMLButtonElement>("use-clip");
const look = $<HTMLButtonElement>("look");
const toastEl = $<HTMLElement>("toast");
const mic = $<HTMLButtonElement>("mic");
const learning = $<HTMLElement>("learning");
const learningText = $<HTMLElement>("learning-text");
const learningBar = $<HTMLElement>("learning-bar");

let cards: Card[] = [];
const hhmm = (t: number) => new Date(t * 1000).toLocaleTimeString("es-ES", { hour: "2-digit", minute: "2-digit" });

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

let toastTimer: number | undefined;
function toast(text: string): void {
  toastEl.textContent = text;
  toastEl.hidden = false;
  clearTimeout(toastTimer);
  // Lo justo para leerlo: los errores largos se quedan más.
  toastTimer = window.setTimeout(() => (toastEl.hidden = true), Math.max(1800, text.length * 70));
}

// --- Tarjetas ---

function welcomeForm(card: Card): HTMLElement {
  const f = el("form", "welcome");
  const hours = [6, 7, 8, 9, 10, 11, 12].map((h) => `<option value="${h}"${h === 9 ? " selected" : ""}>a las ${h}:00</option>`).join("");
  f.innerHTML = `
    <label>¿Cómo te llamas?<input name="name" maxlength="40" autocomplete="given-name" placeholder="Tu nombre" /></label>
    <label>¿A qué hora empiezas el día?<select name="day_start">${hours}</select></label>
    <label class="check"><input type="checkbox" name="organize" checked /> Ordenar Descargas y capturas por ti (siempre te pregunto antes)</label>
    <label>Tu calendario (opcional)<input name="calendar" inputmode="url" autocomplete="off" placeholder="Dirección iCal secreta: https://… o webcal://…" />
      <small>Solo lo leo, para avisarte antes de cada cita. En Google Calendar: Configuración › tu calendario › «Dirección secreta en formato iCal». En Outlook: Calendario compartido › Publicar › ICS.</small></label>
    <div class="actions"><button class="main" type="submit">Listo</button></div>`;
  f.addEventListener("submit", async (e) => {
    e.preventDefault();
    const d = new FormData(f);
    const submit = f.querySelector<HTMLButtonElement>("button[type=submit]")!;
    submit.disabled = true;
    if (String(d.get("calendar") ?? "").trim()) submit.textContent = "Mirando tu calendario…";
    try {
      await invoke("welcome_save", {
        id: card.id,
        answers: {
          name: String(d.get("name") ?? ""),
          day_start: Number(d.get("day_start") ?? 9),
          organize: d.get("organize") === "on",
          calendar: String(d.get("calendar") ?? ""),
        },
      });
    } catch (err) {
      toast(String(err));
      submit.disabled = false;
      submit.textContent = "Listo";
    }
  });
  return f;
}

function renderCard(c: Card): HTMLElement {
  const art = el("article", "card");
  art.dataset.id = String(c.id);
  art.classList.toggle("busy", c.busy);
  const head = el("div", "src");
  head.append(el("span", "", c.source));
  const right = el("span", "meta");
  right.append(el("span", "brain", c.brain), el("span", "", hhmm(c.created)));
  head.append(right);
  art.append(head, el("h3", "", c.title));
  if (c.error) art.append(el("p", "error", c.error));
  if (c.form === "bienvenida") {
    art.append(welcomeForm(c));
    return art;
  }
  if (c.body) art.append(el("p", "body", c.body));
  else if (c.busy) art.append(el("p", "body dots", c.status ?? "Pensando"));
  if (c.lines.length) {
    const ul = el("ul", "lines");
    c.lines.forEach((l, i) => {
      const action = c.line_actions?.[i];
      if (!action || c.busy) {
        ul.append(el("li", "", l));
        return;
      }
      const li = el("li", "tap");
      const b = el("button", "line", l);
      b.addEventListener("click", () => act(c.id, action));
      li.append(b);
      ul.append(li);
    });
    art.append(ul);
  }
  if (c.actions.length && !c.busy) {
    const row = el("div", "actions");
    for (const a of c.actions) {
      const b = el("button", a.primary ? "main" : "", a.label);
      b.addEventListener("click", () => act(c.id, a.id));
      row.append(b);
    }
    art.append(row);
  }
  return art;
}

async function act(id: number, action: string): Promise<void> {
  try {
    const msg = await invoke<string | null>("card_action", { id, action });
    if (msg) toast(msg);
  } catch (err) {
    toast(String(err));
  }
}

function renderCards(): void {
  if (!cards.length) {
    const empty = el("div", "empty");
    empty.append(
      el("p", "", "Nada pendiente. Mientras, miro tus Descargas, tus capturas y lo que copias, y te aviso cuando tenga algo hecho."),
      el("p", "hint", "Prueba: «¿va a llover mañana en Bilbao?», «¿a qué hora abre el Prado?», «recuérdame llamar al taller el martes a las 10» o «acuérdate de que mi gestor es Luis»."),
    );
    list.replaceChildren(empty);
  } else {
    list.replaceChildren(...cards.map(renderCard));
  }
  const n = cards.filter((c) => !c.form).length;
  const day = new Date().toLocaleDateString("es-ES", { weekday: "long", day: "numeric", month: "long" });
  sub.textContent = n ? `${day} · ${n} ${n === 1 ? "lista" : "listas"}` : day;
}

function renderJournal(entries: Entry[]): void {
  journalWrap.hidden = !entries.length;
  journal.replaceChildren(
    ...entries.map((e) => {
      const li = el("li");
      li.classList.toggle("undone", e.undone);
      li.append(el("time", "", hhmm(e.time)), el("span", "", e.text));
      if (e.undo && !e.undone) {
        const b = el("button", "link", "Deshacer");
        b.addEventListener("click", async () => {
          try {
            toast(await invoke<string>("journal_undo", { id: e.id }));
          } catch (err) {
            toast(String(err));
          }
        });
        li.append(b);
      }
      return li;
    }),
  );
}

function renderState(s: Snapshot): void {
  cards = s.cards;
  renderCards();
  renderJournal(s.journal);
}

// Una sola tarjeta cambia (texto que va llegando): sin repintar todo.
function patchCard(c: Card): void {
  const i = cards.findIndex((x) => x.id === c.id);
  if (i < 0) return;
  cards[i] = c;
  const old = list.querySelector(`[data-id="${c.id}"]`);
  if (old) old.replaceWith(renderCard(c));
}

function setLearning(pct: number | null): void {
  learning.hidden = pct === null || pct >= 100;
  if (pct !== null) {
    learningText.textContent = `Aprendiendo a escribir · ${pct}%. Mientras, ya ordeno y apunto cosas.`;
    learningBar.style.width = `${pct}%`;
  }
}

// --- Pedir algo ---

for (const chip of [useClip, look]) {
  chip.addEventListener("click", () => {
    chip.setAttribute("aria-pressed", String(chip.getAttribute("aria-pressed") !== "true"));
    input.focus();
  });
}
const pressed = (b: HTMLButtonElement) => !b.hidden && b.getAttribute("aria-pressed") === "true";

function setChips(init: Init): void {
  useClip.hidden = !init.clipboard;
  useClip.textContent = init.clipboard ? `Usar lo copiado: «${init.clipboard}»` : "Usar lo copiado";
  look.hidden = !init.can_look;
  look.textContent = init.app ? `Mira ${init.app}` : "Mira mi pantalla";
  look.title = "Coma lee el texto de esa ventana. No se guarda nada.";
  for (const b of [useClip, look]) b.setAttribute("aria-pressed", "false");
  chips.hidden = useClip.hidden && look.hidden;
}

// --- Voz: toca, habla y calla; lo dicho se envía como si lo escribieras ---

let micState: "off" | "on" | "wait" = "off";
function setMic(state: typeof micState): void {
  micState = state;
  mic.classList.toggle("on", state === "on");
  mic.classList.toggle("wait", state === "wait");
  mic.setAttribute("aria-pressed", String(state === "on"));
  input.placeholder = state === "on" ? "Te escucho… (calla y lo envío)" : state === "wait" ? "Entendiendo…" : "Pídele algo a Coma…";
}
mic.addEventListener("click", async () => {
  if (micState === "on") {
    void invoke("voice_stop");
    return;
  }
  if (micState === "wait") return;
  try {
    await invoke("voice_start");
  } catch (err) {
    toast(String(err));
  }
});
type Voice = { state: "escuchando" | "pensando" | "listo" | "error"; text?: string };
void listen<Voice>("hilo://voz", ({ payload }) => {
  if (payload.state === "escuchando") setMic("on");
  else if (payload.state === "pensando") setMic("wait");
  else {
    setMic("off");
    if (payload.state === "error") toast(payload.text ?? "No te he entendido");
    else if (payload.text) {
      input.value = payload.text;
      form.requestSubmit();
    }
  }
});

form.addEventListener("submit", async (e) => {
  e.preventDefault();
  const text = input.value.trim();
  if (!text) return;
  input.value = "";
  try {
    await invoke("hilo_ask", { ask: { text, use_clipboard: pressed(useClip), look: pressed(look) } });
  } catch (err) {
    toast(String(err));
  }
  for (const b of [useClip, look]) b.setAttribute("aria-pressed", "false");
  list.scrollTop = 0;
});

// --- Ventana ---

function close(): void {
  void invoke("hilo_close");
}
$<HTMLButtonElement>("close").addEventListener("click", close);
$<HTMLButtonElement>("settings").addEventListener("click", () => void invoke("ajustes_open"));
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") close();
});
// Como un menú: al hacer clic fuera, se cierra (salvo que estés escribiendo).
let blurTimer: number | undefined;
void getCurrentWindow().onFocusChanged(({ payload: focused }) => {
  clearTimeout(blurTimer);
  if (!focused && !input.value) blurTimer = window.setTimeout(close, 250);
});

function applyInit(init: Init): void {
  renderState(init.state);
  setChips(init);
  setLearning(init.learning);
  mic.hidden = !init.can_talk;
  if (init.focus_input) input.focus();
}

void listen<Snapshot>("hilo://state", ({ payload }) => renderState(payload));
void listen<Card>("hilo://card", ({ payload }) => patchCard(payload));
void listen<number>("hilo://learning", ({ payload }) => setLearning(payload));
void listen<Init>("hilo://init", ({ payload }) => applyInit(payload));
void invoke<Init>("hilo_pull").then(applyInit);
