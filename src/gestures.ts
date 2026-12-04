// Gestos sueltos de Coma. Cada gesto añade una clase CSS durante su animación
// y la quita al terminar. No hay bucle de animación: entre gestos la página
// está quieta y el navegador no repinta nada.

export type Gesture = "blink" | "breathe" | "wag" | "look" | "hop" | "hug" | "land" | "doze" | "yawn";

const DURATION_MS: Record<Gesture, number> = {
  blink: 160,
  breathe: 1600,
  wag: 900,
  look: 1400,
  hop: 700,
  hug: 900,
  land: 600,
  doze: 2200,
  yawn: 1800,
};

export class Gestures {
  private timers = new Map<Gesture, number>();

  constructor(private el: Element) {}

  play(g: Gesture): void {
    const prev = this.timers.get(g);
    if (prev !== undefined) {
      clearTimeout(prev);
      this.el.classList.remove(g);
      // Fuerza a reiniciar la animación si el gesto se repite seguido.
      void (this.el as HTMLElement).getBoundingClientRect();
    }
    this.el.classList.add(g);
    this.timers.set(
      g,
      window.setTimeout(() => {
        this.el.classList.remove(g);
        this.timers.delete(g);
      }, DURATION_MS[g]),
    );
  }
}

// Programa gestos espontáneos cada pocos segundos, con pesos para que
// parpadear sea lo más habitual. Se para cuando Coma está en pausa.
export class IdleLife {
  private timer: number | undefined;

  constructor(private gestures: Gestures) {}

  start(): void {
    if (this.timer === undefined) this.schedule();
  }

  stop(): void {
    clearTimeout(this.timer);
    this.timer = undefined;
  }

  private schedule(): void {
    const wait = 3500 + Math.random() * 5500;
    this.timer = window.setTimeout(() => {
      this.gestures.play(pick());
      this.schedule();
    }, wait);
  }
}

// De noche Coma está más dormilona: cabecea y bosteza más.
function pick(): Gesture {
  const h = new Date().getHours();
  const night = h >= 22 || h < 7;
  const r = Math.random();
  if (night) {
    if (r < 0.4) return "blink";
    if (r < 0.65) return "doze";
    if (r < 0.75) return "yawn";
    if (r < 0.9) return "breathe";
    return "wag";
  }
  if (r < 0.55) return "blink";
  if (r < 0.75) return "breathe";
  if (r < 0.9) return "wag";
  return "look";
}
