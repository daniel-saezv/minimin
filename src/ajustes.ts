// Ajustes de Coma: una sola columna, en palabras normales, y cada cambio
// se guarda al momento. El estado vive en Rust; aquí solo se pinta.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type RecipeView = { id: string; label: string; hint: string; on: boolean };
type View = {
  name: string;
  day_start: number;
  city: string;
  web: boolean;
  recipes: RecipeView[];
  calendars: { url: string; name: string }[];
  excluded_apps: string[];
  facts: { id: number; text: string }[];
  autostart: boolean;
  brain: string;
  version: string;
};
type Change =
  | { k: "name"; v: string }
  | { k: "day_start"; v: number }
  | { k: "web"; v: boolean }
  | { k: "recipe"; v: { id: string; on: boolean } }
  | { k: "autostart"; v: boolean }
  | { k: "unexclude"; v: string }
  | { k: "forget"; v: number }
  | { k: "disconnect"; v: string };

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const nameEl = $<HTMLInputElement>("name");
const dayStart = $<HTMLSelectElement>("day-start");
const city = $<HTMLInputElement>("city");
const cityHint = $<HTMLElement>("city-hint");
const recipes = $<HTMLElement>("recipes");
const web = $<HTMLButtonElement>("web");
const calList = $<HTMLUListElement>("calendar-list");
const calForm = $<HTMLFormElement>("calendar-form");
const calInput = $<HTMLInputElement>("calendar");
const facts = $<HTMLUListElement>("facts");
const apps = $<HTMLUListElement>("apps");
const autostart = $<HTMLButtonElement>("autostart");
const toastEl = $<HTMLElement>("toast");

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
  toastTimer = window.setTimeout(() => (toastEl.hidden = true), Math.max(1400, text.length * 60));
}

for (let h = 6; h <= 12; h++) dayStart.append(new Option(`a las ${h}:00`, String(h)));

function setSwitch(b: HTMLButtonElement, on: boolean): void {
  b.setAttribute("aria-checked", String(on));
}

/** Lo que no está en edición se pone como dice Rust. */
function render(v: View): void {
  if (document.activeElement !== nameEl) nameEl.value = v.name;
  dayStart.value = String(v.day_start);
  if (document.activeElement !== city) city.value = v.city;
  setSwitch(web, v.web);
  setSwitch(autostart, v.autostart);

  recipes.replaceChildren(
    ...v.recipes.map((r) => {
      const row = el("div", "row");
      const what = el("span", "what");
      what.append(el("b", "", r.label), el("small", "", r.hint));
      const sw = el("button", "switch");
      sw.setAttribute("role", "switch");
      sw.setAttribute("aria-label", r.label);
      setSwitch(sw, r.on);
      sw.addEventListener("click", () => {
        const on = sw.getAttribute("aria-checked") !== "true";
        setSwitch(sw, on);
        void save({ k: "recipe", v: { id: r.id, on } }, on ? `${r.label}: activado` : `${r.label}: sin avisos`);
      });
      row.append(what, sw);
      return row;
    }),
  );

  calList.replaceChildren(
    ...v.calendars.map((c) => {
      const li = el("li");
      li.append(el("span", "ok", `✓ ${c.name}`));
      const b = el("button", "link", "Quitar");
      b.addEventListener("click", () => void save({ k: "disconnect", v: c.url }, "Calendario quitado"));
      li.append(b);
      return li;
    }),
  );
  calForm.hidden = v.calendars.length > 0 && !addingCalendar;
  $<HTMLElement>("calendar-help").hidden = calForm.hidden;
  if (v.calendars.length > 0 && calForm.hidden) {
    const li = el("li");
    const add = el("button", "link", "Añadir otro calendario");
    add.addEventListener("click", () => {
      addingCalendar = true;
      calForm.hidden = false;
      $<HTMLElement>("calendar-help").hidden = false;
      li.remove();
      calInput.focus();
    });
    li.append(add);
    calList.append(li);
  }

  facts.replaceChildren(
    ...(v.facts.length
      ? v.facts.map((f) => {
          const li = el("li");
          li.append(el("span", "", f.text));
          const b = el("button", "link", "Olvidar");
          b.addEventListener("click", () => void save({ k: "forget", v: f.id }, "Olvidado"));
          li.append(b);
          return li;
        })
      : [el("li", "none", "Nada todavía. Escríbele en el Hilo «acuérdate de que…».")]),
  );

  apps.replaceChildren(
    ...(v.excluded_apps.length
      ? v.excluded_apps.map((a) => {
          const li = el("li");
          li.append(el("span", "", a.replace(/\.exe$/i, "")));
          const b = el("button", "link", "Volver a mirar");
          b.addEventListener("click", () => void save({ k: "unexclude", v: a }, "Hecho"));
          li.append(b);
          return li;
        })
      : [el("li", "none", "Ninguna, aparte de las que siempre son privadas.")]),
  );

  $<HTMLElement>("brain").textContent = v.brain;
  $<HTMLElement>("foot").textContent = `Minimin ${v.version} · Lo que Coma sabe de ti se queda en este equipo.`;
}

async function save(change: Change, done = "Guardado"): Promise<void> {
  try {
    render(await invoke<View>("ajustes_set", { change }));
    toast(done);
  } catch (err) {
    toast(String(err));
    render(await invoke<View>("ajustes_pull"));
  }
}

// Textos: se guardan al salir del campo o con Intro, si cambiaron.
let lastName = "";
nameEl.addEventListener("focus", () => (lastName = nameEl.value));
nameEl.addEventListener("change", () => {
  if (nameEl.value.trim() !== lastName.trim()) void save({ k: "name", v: nameEl.value }, nameEl.value.trim() ? `Hola, ${nameEl.value.trim()}` : "Guardado");
});
dayStart.addEventListener("change", () => void save({ k: "day_start", v: Number(dayStart.value) }));

let lastCity = "";
city.addEventListener("focus", () => (lastCity = city.value));
city.addEventListener("change", async () => {
  if (city.value.trim() === lastCity.trim()) return;
  cityHint.textContent = "Buscándola en el mapa…";
  try {
    const v = await invoke<View>("ajustes_city", { city: city.value });
    render(v);
    lastCity = v.city;
    toast(v.city ? `Ciudad: ${v.city}` : "Sin ciudad");
  } catch (err) {
    toast(String(err));
  }
  cityHint.textContent = "Para el tiempo de cada mañana";
});
for (const input of [nameEl, city]) {
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") input.blur();
  });
}

web.addEventListener("click", () => {
  const on = web.getAttribute("aria-checked") !== "true";
  setSwitch(web, on);
  void save({ k: "web", v: on }, on ? "Buscaré en internet cuando haga falta" : "No buscaré en internet");
});
autostart.addEventListener("click", () => {
  const on = autostart.getAttribute("aria-checked") !== "true";
  setSwitch(autostart, on);
  void save({ k: "autostart", v: on }, on ? "Me abriré al encender" : "No me abriré sola");
});

let addingCalendar = false;
calForm.addEventListener("submit", async (e) => {
  e.preventDefault();
  const url = calInput.value.trim();
  if (!url) return;
  const b = calForm.querySelector<HTMLButtonElement>("button")!;
  b.disabled = true;
  b.textContent = "Mirando…";
  try {
    const v = await invoke<View>("ajustes_calendar", { url });
    calInput.value = "";
    addingCalendar = false;
    render(v);
    toast("Calendario conectado");
  } catch (err) {
    toast(String(err));
  }
  b.disabled = false;
  b.textContent = "Conectar";
});

// Saltar a una sección sin mover la ventana entera.
for (const a of document.querySelectorAll<HTMLAnchorElement>(".jump a")) {
  a.addEventListener("click", (e) => {
    e.preventDefault();
    document.querySelector(a.getAttribute("href")!)?.scrollIntoView({ behavior: "smooth", block: "start" });
  });
}

// La sección que se está viendo, marcada arriba.
const links = [...document.querySelectorAll<HTMLAnchorElement>(".jump a")];
const scroller = $<HTMLElement>("scroll");
function markSection(): void {
  const top = scroller.getBoundingClientRect().top + 40;
  let current = links[0];
  for (const a of links) {
    const sec = document.querySelector(a.getAttribute("href")!);
    if (sec && sec.getBoundingClientRect().top <= top) current = a;
  }
  if (scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 4) current = links[links.length - 1];
  for (const a of links) a.toggleAttribute("aria-current", a === current);
}
scroller.addEventListener("scroll", markSection, { passive: true });
markSection();

const close = () => void invoke("ajustes_close");
$<HTMLButtonElement>("close").addEventListener("click", close);
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && !(e.target instanceof HTMLInputElement && e.target.value)) close();
});

void listen<View>("ajustes://view", ({ payload }) => render(payload));
void invoke<View>("ajustes_pull").then(render);
