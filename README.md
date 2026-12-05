# Minimin

Compañero de escritorio local y ligero. Su personaje se llama **Coma**: una coma que se escapó de tu texto y se quedó a hacerte compañía.

Coma no te pregunta «¿quieres que…?»: te trae cosas hechas en tarjetas, dentro de su **Hilo**, y tú decides con un botón. Lo que hace lo deciden recetas escritas en código; los modelos pequeños solo rellenan huecos y redactan.

- 100% local: sin cuentas, sin API keys y sin servidores.
- Pensado para portátiles normales sin GPU dedicada.
- Windows y macOS como objetivo principal; Linux (X11) en lo posible.

> Minimin es un nombre temporal.

## Desarrollo

Requisitos: Rust estable, Node.js 22+ y las dependencias de [Tauri 2](https://v2.tauri.app/start/prerequisites/) para tu sistema.

```sh
npm install
npm run tauri dev
```

Cómo probar cada hito: [docs/hito-1.md](docs/hito-1.md) a [docs/hito-5.md](docs/hito-5.md). Desde el replanteamiento, cada fase tiene su guía: [docs/fase-0.md](docs/fase-0.md).
