# Fase 4: Coma escucha

Hablarle a Coma y que te lea, sin red. Y, si tu equipo tiene una gráfica de verdad, un cerebro más grande para redactar.

## Qué hace

- **Háblale.** En el Hilo, junto al campo de texto, hay un micrófono. Tócalo, di lo que quieras y calla: al segundo de silencio Coma deja de escuchar, lo pasa a texto y lo envía como si lo hubieras escrito («recuérdame…», «¿dónde está…?», «¿qué tengo hoy?» o cualquier pregunta). Tocar otra vez el micrófono también termina.
  - El audio se queda en memoria solo mientras escucha; se pasa a texto con whisper.cpp en tu equipo y se borra. Nada sale a internet.
  - La primera vez que tocas el micrófono, Coma aprende a oír: descarga el modelo Whisper «small» (~190 MB, MIT). Te avisa en «Lo que hice hoy» cuando puede.
  - Si no dices nada en 6 segundos, deja de escuchar. Como mucho, 30 segundos por vez.
- **Leer en voz alta.** Las respuestas a tus preguntas y las traducciones tienen «Leer en voz alta», con las voces que ya trae Windows (sin red). Si tienes una voz en español instalada, usa esa.
- **Cerebro 4B con gráfica.** Con 16 GB de RAM y una gráfica con 6 GB propios o más, el que redacta pasa a ser Qwen3.5 4B (Q4_K_M, 2,7 GB) en la gráfica. Mientras se descarga, sigue redactando el 2B si ya lo tenías. Con «solo CPU» en los ajustes, no se usa.

## Peso

- El instalador incluye whisper-cli (build oficial CPU de whisper.cpp, fijada a la versión b5454) y suma unos 4 MB comprimido.
- El modelo de voz solo se descarga si usas el micrófono.

## Qué comprobar

1. Abre el Hilo y toca el micrófono: la primera vez dice que está aprendiendo a oír. Espera el aviso en «Lo que hice hoy».
2. Toca el micrófono y di «recuérdame beber agua en dos minutos». Calla: aparece el texto en el campo y se crea el recordatorio.
3. Haz una pregunta y, en su respuesta, «Leer en voz alta».
4. Si tienes gráfica dedicada de 6 GB o más: tras la descarga, las respuestas dicen «4B» en la tarjeta.

## Límites conocidos

- Voz solo en Windows por ahora. En Windows, «Permitir que las aplicaciones de escritorio accedan al micrófono» debe estar activado en Privacidad.
- El 4B no se prueba en la CI (el runner no tiene gráfica); la CI sí comprueba que el archivo existe.
