# Hito 4: Coma tiene vida propia

Coma ya no solo responde: duerme, se despierta, pasea, bosteza de noche y te propone pausas, pero sabe cuándo callarse.

## Qué comprobar

1. **Habla poco, y cuando toca.** Como mucho 2 comentarios por hora y 8 al día. Nunca con «No molestar», con una app a pantalla completa o con la burbuja abierta. Si una pausa toca mientras estás en silencio, espera a que acabe.
2. **Saludos.** La primera vez que vuelves por la mañana (de 6 a 12), «¡Buenos días!». Tras más de 30 minutos fuera, «¡Hola de nuevo!». Si solo te fuiste 5 minutos, se despierta sin decir nada.
3. **Pausas.** Tras 50 minutos seguidos de uso (una ausencia de 5 minutos ya cuenta como pausa).
4. **De noche.** A partir de las 23:00, si sigues trabajando, te lo dice una vez y bosteza. Entre las 22:00 y las 7:00 cabecea y bosteza más.
5. **Paseos.** Cada 12 a 25 minutos da unos saltitos hacia un lado por el borde de la pantalla, sin salirse. Nunca con la burbuja abierta.
6. **Pantalla completa.** Pon una presentación o un vídeo a pantalla completa: Coma desaparece al momento y vuelve al salir.
7. **No molestar.** En la bandeja, «No molestar durante 1 hora»: Coma entorna los ojos y no dice nada hasta que se acaba (o lo quitas). Si le haces clic, sigue respondiendo.
8. **Privacidad.**
   - En la bandeja, la entrada «No mirar *app*» lleva el nombre de la app que estabas usando. Al pulsarla, Coma deja de ver su nombre y su título y no ofrece «Mira mi pantalla» con ella. Se puede deshacer con «Volver a mirar *app*».
   - Los gestores de contraseñas (1Password, Bitwarden, KeePass…) y las ventanas privadas del navegador (InPrivate, Incógnito) nunca se miran.
   - Las gafas siguen siendo el aviso: solo las lleva mientras lee la pantalla.
9. **Atajo.** **Ctrl+Alt+Espacio** (Control+Opción+C en Mac) abre la burbuja para preguntar desde cualquier sitio.

## Cómo funciona

- Las reglas están en `src-tauri/src/behavior.rs`, con pruebas para cada una (límites por hora y día, silencio, saludos, noche, paseos).
- El paseo mueve la ventana 1,5 s a 30 fps y vuelve a quedarse quieta: en reposo el coste sigue siendo cero.
- La pantalla completa se detecta con el mismo aviso del sistema que la app activa: sin sondeo.
- Las exclusiones se guardan en `settings.json` (`excluded_apps`).
- Si los ajustes no se pueden leer, Coma no ofrece leer ventanas ni sobrescribe tus exclusiones. Solo **Restablecer ajustes** crea una copia del archivo anterior y vuelve a la configuración inicial; después hay que volver a elegir las apps excluidas.
