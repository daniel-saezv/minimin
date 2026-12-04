# Hito 3: Coma sabe en qué estás

Coma ya sabe qué app estás usando y, si se lo pides, lee lo que has copiado o el texto de tu pantalla para ayudarte con eso.

## Qué comprobar

1. **App activa.** Abre, por ejemplo, Word o el navegador y haz clic en Coma. El campo dice «¿Te ayudo con Word?» (con nombres largos dice «Pregúntame algo…»). Pregunta algo sobre lo que estás haciendo, como «¿cómo pongo el índice?», y la respuesta debería tener en cuenta la app.
2. **Lo copiado.** Copia un texto (un correo, un párrafo) y haz clic en Coma. Aparece el botón **Usar lo copiado**; al pasar el ratón por encima se ve el principio del texto. Actívalo y pide «resúmelo en una frase».
   - Al abrir el bocadillo se prepara una vista previa local. Solo al activar el botón se comparte ese texto con el modelo. Si copias algo después, pulsa **↻ (Actualizar lo copiado)** junto al botón seleccionado y confirma la nueva copia, o vuelve a abrir el bocadillo.
3. **Mira mi pantalla.** Con un documento o una web abierta, haz clic en Coma, activa **Mira mi pantalla** y pregunta «¿de qué va esto?». Coma se pone las **gafas** mientras lee y se las quita al terminar. Las gafas son el aviso de que está mirando: si no las lleva, no está leyendo nada.
   - La captura se hace en memoria y se descarta al momento: no se guarda nada en disco.
   - Lee la ventana que estabas usando aunque Coma o su burbuja estén encima. Si cambia la ventana o el título, o la excluyes, Coma no utiliza la captura. Vuelve a abrir el bocadillo para seleccionar otro documento.
4. **Seguir la conversación.** Después de usar lo copiado o la pantalla, pregunta «¿y el segundo punto?». Coma sigue teniendo ese texto delante durante la conversación (se olvida a los 10 minutos sin hablar).

## Cómo funciona

- **App activa:** Windows avisa cada vez que cambia la ventana activa (sin sondeo, coste cero en reposo). Coma guarda la última que no es suya y saca el nombre legible del ejecutable («Visual Studio Code», no «Code.exe»).
- **Pantalla:** el OCR que trae Windows (`Windows.Media.Ocr`), en el idioma de tu Windows. Sin modelos extra ni descargas.
- **Contexto:** se añade a la pregunta como máximo unos 3500 caracteres de lo copiado o leído, para que la respuesta siga llegando rápido en CPU.
- Todo está detrás de traits (`ForegroundSensor`, `ScreenReader`). En macOS y Linux, de momento, Coma no ve la app activa ni ofrece «Mira mi pantalla»: el resto funciona igual.

## Pruebas automáticas (CI en Windows)

- Abre el Bloc de notas con un texto y comprueba que el OCR lo lee (resultado en el resumen de la ejecución).
- Pregunta al modelo real con una app activa y un correo copiado, y pide un resumen.
