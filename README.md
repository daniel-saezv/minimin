# Minimin

Compañero de escritorio local y ligero. Su personaje se llama **Coma**: una coma que se escapó de tu texto y se quedó a hacerte compañía.

- 100% local: sin cuentas, sin API keys y sin servidores.
- Pensado para portátiles normales sin GPU dedicada.
- Windows y macOS como objetivo principal; Linux (X11) en lo posible.

> Minimin es un nombre temporal.

Al abrir Coma, elige si quieres que arranque con el ordenador. Para charlar, Coma elige el modelo según la memoria del equipo y te indica cuánto va a descargar. Puedes **seguir sin chat**: las pausas y los gestos funcionan sin descargar el modelo. Un clic en Coma te permite activarlo más adelante.

No hace falta configurar el rendimiento. Si quieres cambiar el modelo o usar solo el procesador, abre **Ajustes avanzados** en el menú de la bandeja. Los controles de pausa y privacidad están en el menú principal.

## Desarrollo

Requisitos: Rust estable, Node.js 22+ y las dependencias de [Tauri 2](https://v2.tauri.app/start/prerequisites/) para tu sistema.

```sh
npm install
npm run tauri dev
```

Cómo probar cada hito: [docs/hito-1.md](docs/hito-1.md).
