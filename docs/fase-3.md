# Fase 3: Coma encuentra

«¿Dónde está el contrato del piso?», «busca aquella web de hipotecas». Coma encuentra archivos y webs aunque no recuerdes cómo se llamaban.

## Qué hace

- **Busca desde el Hilo.** Empieza por «dónde está…», «dónde guardé…», «busca…», «encuentra…» o «abre…». La tarjeta enseña hasta cinco resultados con su carpeta (o web y navegador) y cuándo; tocar uno lo abre, y «Ver el primero en su carpeta» lo señala en el Explorador.
- **Qué mira.** Los nombres de lo que hay en Documentos, Descargas y Escritorio (hasta 5 carpetas de profundidad, sin entrar en `node_modules`, `.git` y similares) y las webs de tu historial de los últimos tres meses en Chrome, Edge, Brave, Opera, Vivaldi y Firefox. No abre el contenido de los archivos. El índice se rehace cada media hora y se queda en tu equipo.
- **Dos formas de buscar a la vez.**
  - Por palabras, desde el primer momento: sin tildes, plural o singular, y el principio de la palabra («factura» encuentra «Facturas 2026»).
  - Por significado, con un modelo de embeddings pequeño (Granite Embedding 97M multilingüe de IBM, Apache-2.0, 115 MB) que se descarga el último y sin avisar: «mi currículum» encuentra «CV Daniel Sáez.docx», «viaje a Portugal» encuentra «Vuelos baratos a Lisboa». Pasa por él tus 4.000 cosas más recientes, a trozos y sin prisa, y guarda los vectores para no repetir.
- **Antes de una reunión.** La tarjeta de «En 10 min» añade, si los hay, hasta dos archivos cuyo nombre encaja con el título del evento («Revisión contrato Acme» → «Contrato Acme v3.pdf»), a un toque.
- **Privacidad.** El historial se lee de una copia, con el SQLite que ya trae Windows (no suma nada al instalador). Un navegador que hayas marcado como app privada no se lee, y las ventanas de incógnito no dejan historial.

## Calidad medida

`eval/busqueda.json`: 45 archivos y webs realistas y 20 búsquedas como las dirías. Solo por palabras acierta 16 de 20 en los tres primeros; los fallos son justo los de significado («los análisis de sangre» → «Informe médico analítica.pdf»). La CI mide la búsqueda con el buscador, su velocidad y su RAM, y lo publica en el resumen del run («Buscar: qué encuentra Coma»).

## Qué comprobar

1. Espera un minuto tras arrancar y escribe «dónde está» y el nombre aproximado de algún documento tuyo. Toca el resultado.
2. «busca» y algo que miraste en el navegador esta semana, con otras palabras.
3. Cuando lleve un rato (el buscador se descarga el último), prueba con sinónimos: «mi currículum», «las escrituras del piso».
