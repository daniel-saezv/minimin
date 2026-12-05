# Fase 5: Coma busca en internet

«¿A qué hora abre el Prado?», «¿quién es Pedro Duque?», «¿va a llover mañana en Bilbao?». Cuando una pregunta necesita datos de fuera, Coma busca, lee dos o tres páginas y te contesta citando de dónde sale cada cosa. Viene activado; se apaga en Ajustes.

## Quién decide si se busca

Nunca el modelo: uno de 0,8B no sabe lo que no sabe. Decide el código, en tres pasos:

1. **Reglas.** Escribir, corregir, traducir o resumir nunca busca, aunque diga «hoy». Fechas y novedades («hoy», «último», «esta semana»), precios, horarios, resultados, trámites y leyes, «quién es…» o un nombre propio en una pregunta («¿Qué es Bluesky?») siempre buscan. «Busca en internet…» busca siempre.
2. **Por significado.** Lo que las reglas no saben, el buscador de significado que ya tienes (Granite 97M) lo compara con 24 ejemplos de cada tipo. Es un producto de vectores, sin razonar, en milisegundos.
3. **Ante la duda, botón.** Si tampoco está claro, Coma contesta con lo que sabe y la tarjeta ofrece «Buscar en internet». La misma tarjeta pasa a buscar.

Además: una dirección web en la pregunta se lee directamente («¿de qué va https://…?»). Con «Usar lo copiado», «¿qué es esto?» busca lo copiado si es un nombre o una dirección. Si buscas un archivo y no está en tu equipo, la tarjeta ofrece buscarlo en internet.

Banco de pruebas: `eval/internet.json`, 68 preguntas reales (36 de internet, 32 para contestar sin buscar). Las reglas solas aciertan 57 de 57 en las que deciden y dejan 11 para el significado. La CI mide el conjunto con el modelo de verdad.

## Cómo busca

- **DuckDuckGo** (versión HTML, sin cuenta ni clave); si no responde, su versión «lite»; si tampoco, el buscador de Wikipedia. Como mucho una consulta cada segundo y medio.
- Lee a la vez las cinco primeras páginas (salta redes sociales y vídeo), quita menús, cabeceras, pies y anuncios, y elige de cada una los trozos que responden a la pregunta: por significado si está el buscador, si no por palabras. Las tres mejores llegan al modelo, unas 900 palabras en total.
- El modelo escribe la respuesta con el día y la hora de hoy delante y cita «[1]», «[2]». Debajo, las fuentes numeradas: tocar una la abre en tu navegador.
- Sin red o sin respuesta del buscador, Coma contesta con lo que sabe y lo dice, con «Probar otra vez». Si aún está aprendiendo a escribir, te deja lo encontrado tal cual.

## El tiempo

Sin modelo: Open-Meteo (gratis, sin cuenta) da la previsión en números y Coma la cuenta en una frase: «Ahora 12° y nublado. Hoy entre 8° y 15°, con lluvia débil; lluvia probable (70 %) de 16:00 a 19:00. Coge paraguas.», y los tres días siguientes debajo. Entiende «hoy», «mañana», «pasado mañana», «el fin de semana» y los días de la semana. La primera ciudad por la que preguntas se queda como la tuya, y desde entonces los buenos días traen el tiempo.

## Privacidad

Solo sale la consulta (la pregunta sin «búscame en internet»), nunca lo copiado, tu pantalla ni tu memoria. Las páginas se descargan como lo haría tu navegador, sin cookies. La IA sigue siendo local.

## Qué comprobar

1. «¿A qué hora abre el Museo del Prado?»: la tarjeta dice «Buscando en internet…», luego «Leyendo…», y la respuesta llega con [1] y las fuentes debajo. Toca una.
2. «Escríbeme un correo para decir que hoy no voy»: no busca.
3. «¿Por qué el cielo es azul?»: contesta solo; si la tarjeta ofrece «Buscar en internet», tócalo y mira cómo la misma tarjeta busca.
4. «¿Va a llover mañana en Bilbao?»: el tiempo, sin modelo, en un segundo. Luego «¿qué tiempo hace?» ya sabe tu ciudad.
5. Desactívalo (bandeja › «Buscar en internet cuando haga falta») y repite el paso 1: contesta sin buscar.
