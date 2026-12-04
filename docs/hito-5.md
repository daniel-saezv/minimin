# Hito 5: Coma se adapta a tu equipo

Coma mira cuánta memoria tiene el ordenador y elige su cerebro, y usa la tarjeta gráfica si la hay.

## Qué comprobar

1. **Cerebro automático.** En **Bandeja → Ajustes avanzados**, «Cerebro automático (mediano, 16 GB de RAM)» viene marcado y dice qué ha elegido y por qué:
   - Menos de 12 GB de RAM: cerebro pequeño (0,8B, ~1,2 GB mientras habla, contexto de 4096).
   - 12 GB o más: cerebro mediano (2B, ~2,2 GB mientras habla, contexto de 8192).
   - Puedes fijar uno a mano para compararlos; «automático» vuelve a la elección por RAM. Coma se reinicia y, si hace falta, descarga el otro (la barrita aparece bajo Coma).
2. **Tarjeta gráfica.** «Usar la tarjeta gráfica si hay» viene activado. Con una gráfica (NVIDIA, AMD o Intel), las respuestas deberían salir bastante más rápido. Sin gráfica, sigue en el procesador sin hacer nada.
   - Desactívalo para probar la experiencia de un portátil básico solo con CPU (Coma se reinicia).
3. **Memoria en reposo.** Sigue igual: `llama-server.exe` solo vive mientras habláis y se cierra a los 5 minutos.

## Cómo funciona

- `hardware.rs` lee la RAM total (Windows: `GlobalMemoryStatusEx`; Mac: `sysctl hw.memsize`; Linux: `/proc/meminfo`).
- En Windows se empaqueta la versión **Vulkan** de llama.cpp: funciona con cualquier gráfica sin instalar CUDA. Con la gráfica activada se lanza con `-ngl 99`; con «solo CPU», con `-ngl 0 --device none`. En Mac, la versión oficial ya usa Metal.
- La CI de Windows (sin gráfica) prueba las dos combinaciones y muestra los dispositivos que ve llama.cpp en el resumen.
