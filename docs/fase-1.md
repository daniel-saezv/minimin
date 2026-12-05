# Fase 1: Coma ordena

Coma empieza a traerte cosas hechas sin que se lo pidas. Todo con reglas y el OCR que ya trae Windows; el modelo pequeño solo pone nombres donde las reglas no llegan. Cada tarjeta dice quién la hizo («reglas» o «0.8B»).

## Qué hace

- **Facturas listas para archivar.** Cada dos minutos mira Descargas. Lee los PDF nuevos (los 8 más recientes en cada vuelta, para no cargar el equipo el primer día), reconoce facturas y recibos, y saca fecha, empresa e importe. La tarjeta enseña cómo quedará cada una («factura_8812.pdf → 2026/2026-11 Iberdrola 54,20 €.pdf»). «Archivarlas» las mueve a Documentos › Facturas › año. Se puede deshacer desde «Lo que hice hoy».
- **Limpieza de Descargas.** Instaladores de hace más de una semana y copias repetidas («foto (1).jpg» idéntica a «foto.jpg», comparadas byte a byte). «A la Papelera» y se recuperan desde allí. Es una tarjeta discreta: no se anuncia en la burbuja.
- **Capturas de pantalla.** Cuando guardas una captura (Impr Pant o Recortes, en Imágenes › Capturas de pantalla), Coma lee su texto y le pone título: «Copiar el texto», «Ponerle este nombre» (con deshacer) o «Verla».
- **Lo que copias.** Solo se lee cuando cambia y nunca desde apps privadas. Reconoce:
  - una cita con día y hora → «Evento listo: Cena con Laura · jue 10 dic, 21:00» → «Añadir al calendario» abre un .ics en tu app de calendario, con aviso 30 min antes;
  - un número de seguimiento (UPS, Correos, Amazon o cualquiera junto a «seguimiento») → «Ver dónde está»;
  - un IBAN cuyo dígito de control no cuadra → aviso antes de transferir;
  - una dirección → «Verla en el mapa» (discreta);
  - un texto en inglés → «Traducir» con el modelo que escribe (discreta).
- **Avisos** en la bandeja tiene una casilla para cada una: «Descargas y facturas», «Capturas de pantalla» y «Lo que copias». Tres «Ahora no» seguidos también la silencian.

## Calidad medida

- `eval/facturas.json`: 24 facturas españolas reales en forma (luz, gas, teléfono, autónomos, clínica, comunidad…). Las reglas solas aciertan fecha 24/24 e importe 24/24; el emisor lo completan con el modelo. La CI publica el acierto con cada modelo en el resumen del run («Facturas: qué acierta Coma»).
- La CI también lee un PDF de muestra con el OCR de Windows y publica el tiempo.

## Qué comprobar

1. Descarga o copia a Descargas una factura en PDF (la de la luz, por ejemplo). En unos dos minutos, tarjeta «Una factura lista para archivar» con su nombre nuevo. «Archivarla» y mira Documentos › Facturas. «Deshacer» la devuelve.
2. Pon en Descargas un instalador viejo (fecha de más de una semana) o duplica un archivo como «x (1).pdf»: tarjeta de limpieza en el Hilo.
3. Haz una captura con Impr Pant de una web con texto: tarjeta «Captura: …». «Copiar el texto» y pégalo.
4. Copia «¿Cenamos el jueves a las 21:00 en Casa Lucio?»: tarjeta de evento; «Añadir al calendario» abre tu calendario con el evento.
5. Copia `ES91 2100 0418 4502 0005 1333` (mal) y `ES91 2100 0418 4502 0005 1332` (bien): solo el primero avisa.
6. Copia un párrafo en inglés: tarjeta discreta «Texto en inglés»; «Traducir».
7. Copia algo dentro de un gestor de contraseñas o una ventana de incógnito: Coma no lo mira.
