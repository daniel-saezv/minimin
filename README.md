# Minimin

Compañero de escritorio local y ligero. Su personaje se llama **Coma**: una coma que se escapó de tu texto y se quedó a hacerte compañía.

Coma no te pregunta «¿quieres que…?»: te trae cosas hechas en tarjetas, dentro de su **Hilo**, y tú decides con un botón. Lo que hace lo deciden recetas escritas en código; los modelos pequeños solo rellenan huecos y redactan.

Qué te deja hecho:

- **Ordena** (fase 1): facturas de Descargas archivadas con nombre claro, instaladores viejos y copias repetidas a la Papelera, el texto de tus capturas, y lo que copias convertido en evento, seguimiento de envío, aviso de IBAN erróneo, mapa o traducción.
- **Recuerda** (fase 2): recordatorios dichos en español, tu calendario (solo lectura, por su dirección iCal), aviso con «Unirme» antes de cada reunión, buenos días y cierre del día.
- **Encuentra** (fase 3): archivos y webs por palabras o por significado.
- **Escucha** (fase 4): háblale desde el Hilo; te lee las respuestas.
- **Busca en internet** (fase 5) cuando la pregunta lo necesita, y te contesta citando las fuentes. También el tiempo.
- **Ajustes** (fase 6): todo en una ventana, en palabras normales, guardado al momento.

- La IA corre en tu equipo; sin cuentas, sin API keys y sin servidores propios. La red se usa para descargar los modelos, leer tu calendario si lo conectas y, si no lo desactivas, buscar en internet (solo sale la consulta).
- Pensado para portátiles normales sin GPU dedicada.
- Windows y macOS como objetivo principal; Linux (X11) en lo posible.

> Minimin es un nombre temporal.

## Desarrollo

Requisitos: Rust estable, Node.js 22+ y las dependencias de [Tauri 2](https://v2.tauri.app/start/prerequisites/) para tu sistema.

```sh
npm install
npm run tauri dev
```

Cómo probar cada hito: [docs/hito-1.md](docs/hito-1.md) a [docs/hito-5.md](docs/hito-5.md). Desde el replanteamiento, cada fase tiene su guía: [fase 0](docs/fase-0.md), [fase 1](docs/fase-1.md), [fase 2](docs/fase-2.md), [fase 3](docs/fase-3.md), [fase 4](docs/fase-4.md), [fase 5](docs/fase-5.md) y [fase 6](docs/fase-6.md).

## Modelos

| Para qué | Modelo | Tamaño | Cuándo |
|---|---|---|---|
| Rellenar huecos (JSON con esquema) | Qwen3.5 0.8B Q4_K_M | 533 MB | siempre, el primero |
| Redactar | Qwen3.5 2B Q4_K_M (4B con gráfica de 6 GB+) | 1,3 GB (2,7 GB) | con 12 GB de RAM o más |
| Buscar por significado | Granite Embedding 97M multilingüe r2 Q8_0 | 115 MB | el último, sin avisar |
| Oír | Whisper small q5_1 | 190 MB | al tocar el micrófono por primera vez |

Cada uno vive en su propio `llama-server` (o `whisper-cli`) y se cierra tras 5 minutos sin uso.
