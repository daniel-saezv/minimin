# Hito 2: hablar con Coma

Coma ya habla: la primera vez te pregunta si se queda contigo, aprende a hablar descargando su modelo y, mientras tanto, te propone pausas.

## Instalar (4 clics)

1. Abre `Minimin_0.1.0_x64-setup.exe` (artefacto `minimin-windows-instalador` en la pestaña **Actions** de la PR).
2. **Instalar**. Se instala para tu usuario, sin permisos de administrador.
3. **Terminar**, con «Ejecutar Minimin» marcado.
4. Coma saluda y pregunta «¿Me quedo contigo?». **Sí, quédate** hace que arranque con Windows. **Solo hoy** no la añade al arranque.

Como el instalador no está firmado, SmartScreen avisará: «Más información» → «Ejecutar de todas formas».

## Qué comprobar

1. **Bienvenida.** Primero se elige si Coma debe arrancar con el ordenador. Después ofrece descargar el chat recomendado para el equipo e indica el tamaño. **Seguir sin chat** conserva los recordatorios y no inicia la descarga, ni siquiera al volver a abrir la app. Basta hacer clic en Coma para cambiar de idea.
2. **Descarga.** Si eliges **Descargar**, bajo Coma aparece una barrita que se va llenando. El icono de la bandeja dice «Coma · aprendiendo a hablar NN%».
   - Cierra Minimin a mitad y vuelve a abrirlo: la descarga sigue donde estaba.
   - Al acabar, Coma dice «¡Ya sé hablar!».
3. **Hablar.** Un clic en Coma abre el campo de texto. Escribe una pregunta y pulsa Intro: Coma se pone en modo punto y coma mientras piensa y la respuesta aparece escribiéndose. Puedes seguir preguntando; Esc o un clic fuera lo cierran.
   - Mientras el modelo se descarga, el clic dice el porcentaje que lleva.
4. **Achuchar.** Ahora es doble clic.
5. **Dormir.** Sin tocar teclado ni ratón 5 minutos, Coma se duerme (ojos cerrados, «z z»). Al volver se despierta y te saluda.
6. **Pausas.** Tras 50 minutos de uso seguido, Coma propone una pausa. Como mucho dos avisos por hora. Para probarlo antes, de momento hay que cambiar `break_after_s` en `src-tauri/src/behavior.rs`.
7. **Memoria.** Tras 5 minutos sin preguntarle nada, el proceso `llama-server.exe` desaparece del Administrador de tareas. La siguiente pregunta tarda un poco más porque vuelve a cargar el modelo.
8. **Pausar.** Desde la bandeja, Coma y su bocadillo desaparecen y no dice nada hasta que la despiertas.

## Dónde guarda las cosas

- Modelo: `%LOCALAPPDATA%\app.minimin.desktop\models\`
- Ajustes: `%APPDATA%\app.minimin.desktop\settings.json`. Bórralo para volver a ver la bienvenida.

## Compilar en local

```powershell
npm install
npm run tauri dev   # descarga llama-server la primera vez
```

## Rendimiento

- En reposo no hay ningún proceso del modelo: `llama-server` solo vive mientras hablas y 5 minutos más.
- Las reglas (dormir, pausas) se calculan cada 20 s con una consulta al sistema que tarda microsegundos.
- El bocadillo es una ventana que se crea al hablar y se destruye al cerrarse.
- La CI de cada PR mide cuánto tarda Coma en responder en la CPU del runner de Windows de GitHub (resumen de la ejecución).
