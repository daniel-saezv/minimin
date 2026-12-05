import { defineConfig } from "vite";

// Tauri espera un puerto fijo en desarrollo y no necesita abrir el navegador.
export default defineConfig({
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    target: "es2022",
    minify: true,
    sourcemap: false,
    rollupOptions: {
      input: { main: "index.html", bubble: "bubble.html", hilo: "hilo.html", ajustes: "ajustes.html" },
    },
  },
});
