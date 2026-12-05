# Graba un vídeo de Coma en uso en una máquina Windows limpia (la CI):
# abre el Hilo con el atajo, escribe unas preguntas como lo haría una
# persona y abre Ajustes. Las teclas se envían con SendInput (Unicode, así
# que las tildes y los signos de apertura llegan tal cual).
param(
  [Parameter(Mandatory)] [string] $Exe,
  [Parameter(Mandatory)] [string] $Ffmpeg,
  [string] $Out = "coma-demo.mp4",
  [int] $Seconds = 300
)
$ErrorActionPreference = "Stop"

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Threading;
public static class Teclado {
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit, Size = 40)] struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public KEYBDINPUT ki; }
  [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
  const uint KEYUP = 2, UNICODE = 4;
  static void Send(ushort vk, ushort scan, uint flags) {
    var i = new INPUT[1];
    i[0].type = 1; i[0].ki.wVk = vk; i[0].ki.wScan = scan; i[0].ki.dwFlags = flags;
    SendInput(1, i, Marshal.SizeOf(typeof(INPUT)));
  }
  public static void Key(ushort vk) { Send(vk, 0, 0); Thread.Sleep(30); Send(vk, 0, KEYUP); }
  public static void Down(ushort vk) { Send(vk, 0, 0); }
  public static void Up(ushort vk) { Send(vk, 0, KEYUP); }
  public static void Type(string s, int ms) {
    foreach (char c in s) { Send(0, c, UNICODE); Send(0, c, UNICODE | KEYUP); Thread.Sleep(ms); }
  }
}
"@

$VK_RETURN = 0x0D; $VK_CONTROL = 0x11; $VK_MENU = 0x12; $VK_SPACE = 0x20; $VK_TAB = 0x09

function Abrir-Hilo {
  [Teclado]::Down($VK_CONTROL); [Teclado]::Down($VK_MENU)
  [Teclado]::Key($VK_SPACE)
  [Teclado]::Up($VK_MENU); [Teclado]::Up($VK_CONTROL)
  Start-Sleep -Milliseconds 1200
}
function Preguntar([string] $texto, [int] $espera) {
  [Teclado]::Type($texto, 45)
  Start-Sleep -Milliseconds 400
  [Teclado]::Key($VK_RETURN)
  Start-Sleep -Seconds $espera
}

# La grabación: todo el escritorio, 12 imágenes por segundo, pequeña.
$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $Ffmpeg
$psi.Arguments = "-y -loglevel warning -f gdigrab -framerate 12 -i desktop -t $Seconds -vf scale=trunc(iw/2)*2:trunc(ih/2)*2 -c:v libx264 -preset veryfast -crf 30 -pix_fmt yuv420p `"$Out`""
$psi.UseShellExecute = $false
$psi.RedirectStandardInput = $true
$rec = [System.Diagnostics.Process]::Start($psi)
Start-Sleep -Seconds 2

$app = Start-Process -FilePath $Exe -PassThru
Start-Sleep -Seconds 10

Abrir-Hilo
Preguntar "¿A qué hora abre el Museo del Prado los domingos?" 70
Preguntar "¿Va a llover mañana en Bilbao?" 10
Preguntar "Escríbeme un mensaje corto para decirle a Marta que hoy llego tarde" 35

# Ajustes, como un acceso directo: «minimin --ajustes».
Start-Process -FilePath $Exe -ArgumentList "--ajustes"
Start-Sleep -Seconds 4
foreach ($i in 1..14) { [Teclado]::Key($VK_TAB); Start-Sleep -Milliseconds 900 }
Start-Sleep -Seconds 3

# «q» cierra la grabación bien (el MP4 queda reproducible).
$rec.StandardInput.Write("q")
$rec.WaitForExit(30000) | Out-Null
Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
Get-Item $Out | Select-Object Name, Length
