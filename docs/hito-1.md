# Hito 1: esqueleto de Coma

Coma aparece en el escritorio, se puede arrastrar y achuchar, y se controla desde la bandeja del sistema.

## Probarlo sin compilar nada

1. Abre la pestaña **Actions** del repositorio en GitHub y entra en la última ejecución de **Compilar instalador**.
2. Descarga el artefacto `minimin-windows-instalador` y descomprímelo.
3. Ejecuta `Minimin_0.1.0_x64-setup.exe`. Se instala para tu usuario, sin pedir permisos de administrador.

Como el instalador no está firmado, Windows mostrará el aviso de SmartScreen: pulsa «Más información» y «Ejecutar de todas formas».

## Compilarlo en Windows

Requisitos, una sola vez:

- [Rust](https://rustup.rs) con las *Build Tools* de Visual Studio (carga de trabajo «Desarrollo para el escritorio con C++»).
- Node.js 22 o superior.
- WebView2, que ya viene con Windows 10 y 11 actualizados.

```powershell
npm install
npm run tauri dev      # modo desarrollo
npm run tauri build    # instalador en src-tauri\target\release\bundle\nsis\
```

## Qué comprobar

1. Coma aparece abajo a la derecha, apoyada sobre la barra de tareas, sin fondo ni marco y sin icono en la barra de tareas.
2. Abre otra ventana encima o maximízala: Coma sigue visible.
3. Arrástrala: se estira mientras la llevas y rebota al soltarla.
4. Haz clic sobre ella: se espachurra, se sonroja y suelta corazones.
5. Déjala quieta: parpadea, respira o mueve la colita cada pocos segundos.
6. En la bandeja del sistema está el icono de Coma. El clic izquierdo la pausa o la despierta. El menú tiene «Pausar a Coma», «Ajustes (pronto)» desactivado y «Salir».
7. Abre Minimin otra vez con Coma pausada: no aparece una segunda Coma, se despierta la que había.

## Rendimiento

Coma no tiene ningún bucle de animación. Cada pocos segundos hace un gesto corto (parpadear, respirar, mover la cola) y entre gesto y gesto la ventana no se repinta.

Para medirlo: Administrador de tareas → Detalles, y mira `minimin.exe` y los procesos `msedgewebview2.exe`. En reposo deberían estar casi siempre a 0% de CPU. Si ves otra cosa, apúntalo.

## Limitación conocida

La ventana mide 180 × 200 píxeles. Las esquinas transparentes alrededor de Coma no dejan pasar los clics. Es lo que acordamos para no tener que consultar el ratón en bucle.
