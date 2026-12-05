# Fase 0: la poda y el Hilo

Coma deja de ser un chat en una burbuja y pasa a traerte cosas hechas en **tarjetas**, dentro de su **Hilo**.

## Qué cambia

- **Clic en Coma** abre su Hilo, una ventanita anclada a ella. Otro clic, `Esc` o un clic fuera lo cierran. **Ctrl+Alt+Espacio** lo abre con el campo para escribir.
- **La burbuja solo anuncia**, en una línea («Te he dejado 3 cosas listas →»). Un clic en ella abre el Hilo. Ya no hace streaming de textos largos.
- **Un contador rosa** junto a Coma dice cuántas tarjetas tienes pendientes.
- **Pregúntale a Coma** desde el campo del Hilo, con «Usar lo copiado» o «Mira [app]» si quieres. La respuesta llega a su propia tarjeta y se lee entera allí, con «Copiar» y «Vale».
- **«Acuérdate de que…»** apunta algo en su memoria y lo tiene en cuenta al escribirte. «Olvida…» lo borra y «¿qué sabes de mí?» lo enseña.
- **«Lo que hice hoy»**, al final del Hilo, apunta lo que Coma ha hecho por ti, con «Deshacer» cuando se puede.
- **Bienvenida en tres preguntas** (nombre, hora a la que empiezas, ordenar Descargas), en una tarjeta del Hilo, mientras se descarga el cerebro.
- **Cerebros en cascada.** El pequeño (0,8B) se descarga primero y da servicio antes; en equipos con 12 GB o más, después baja el mediano (2B) para redactar, sin avisos. Cada tarjeta dice qué cerebro la hizo: «reglas» es código, sin modelo.

## Qué se ha quitado

- Las frases sin contenido: pausas, saludos y «es muy tarde». Coma sigue durmiendo, bostezando y paseando, pero solo habla cuando trae algo hecho.
- El selector de cerebro y «Usar la gráfica» en la bandeja: se eligen solos. `cpu_only` sigue disponible en `settings.json` para pruebas.
- La bandeja queda así: Abrir el Hilo, Pausar, No molestar, No mirar esta app, Avisos (una casilla por tipo de aviso) y Salir.

## Qué comprobar

1. Instalación limpia: la burbuja de bienvenida, «Sí, quédate» y el Hilo se abre con las tres preguntas. Mientras, la barrita bajo Coma avanza.
2. Al acabar la descarga, el Hilo dice «He aprendido a escribir» en «Lo que hice hoy».
3. Escribe una pregunta en el Hilo: aparece su tarjeta y la respuesta se va escribiendo dentro. «Copiar» la copia.
4. «Acuérdate de que me llamo Dani y escribo de tú», y luego una pregunta: la respuesta lo tiene en cuenta.
5. Clic fuera del Hilo: se cierra. Clic en Coma: se abre con lo mismo.
