# Diagnóstico: qué buscadores sin clave responden desde aquí y con qué HTML.
# Guarda cada respuesta en sondeo/ para escribir sus lectores.
$ErrorActionPreference = "Continue"
New-Item -ItemType Directory -Force sondeo | Out-Null
$ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0"
$q = "horario museo del prado domingos"
$e = [uri]::EscapeDataString($q)
$tries = @(
  @{ n = "ddg-html"; m = "POST"; u = "https://html.duckduckgo.com/html/"; b = "q=$e&kl=es-es" },
  @{ n = "ddg-lite"; m = "POST"; u = "https://lite.duckduckgo.com/lite/"; b = "q=$e&kl=es-es" },
  @{ n = "ddg-html-get"; m = "GET"; u = "https://html.duckduckgo.com/html/?q=$e&kl=es-es" },
  @{ n = "bing"; m = "GET"; u = "https://www.bing.com/search?q=$e&setlang=es&cc=ES" },
  @{ n = "yahoo"; m = "GET"; u = "https://search.yahoo.com/search?p=$e" },
  @{ n = "mojeek"; m = "GET"; u = "https://www.mojeek.com/search?q=$e" },
  @{ n = "brave"; m = "GET"; u = "https://search.brave.com/search?q=$e&source=web" },
  @{ n = "startpage"; m = "GET"; u = "https://www.startpage.com/sp/search?query=$e&language=espanol" },
  @{ n = "ecosia"; m = "GET"; u = "https://www.ecosia.org/search?q=$e" },
  @{ n = "qwant"; m = "GET"; u = "https://lite.qwant.com/?q=$e&locale=es_ES" }
)
foreach ($t in $tries) {
  try {
    $h = @{ "User-Agent" = $ua; "Accept-Language" = "es-ES,es;q=0.9"; "Accept" = "text/html" }
    if ($t.m -eq "POST") {
      $r = Invoke-WebRequest -Uri $t.u -Method POST -Body $t.b -ContentType "application/x-www-form-urlencoded" -Headers $h -SkipHttpErrorCheck -MaximumRedirection 3 -TimeoutSec 15
    } else {
      $r = Invoke-WebRequest -Uri $t.u -Headers $h -SkipHttpErrorCheck -MaximumRedirection 3 -TimeoutSec 15
    }
    $body = $r.Content
    Set-Content -Path "sondeo/$($t.n).html" -Value $body -Encoding utf8
    $prado = ([regex]::Matches($body, "museodelprado")).Count
    "SONDEO $($t.n): HTTP $($r.StatusCode) · $($body.Length) bytes · 'museodelprado' x$prado"
  } catch {
    "SONDEO $($t.n): error $($_.Exception.Message)"
  }
  Start-Sleep -Seconds 2
}

# Adónde lleva la redirección de Brave (/go/v1/…).
$brave = Get-Content -Raw "sondeo/brave.html"
$m = [regex]::Match($brave, 'href="(/go/v1/[^"]+)"')
if ($m.Success) {
  $go = "https://search.brave.com" + $m.Groups[1].Value
  $r = Invoke-WebRequest -Uri $go -Headers @{ "User-Agent" = $ua; "Accept-Language" = "es-ES,es;q=0.9" } -SkipHttpErrorCheck -MaximumRedirection 0 -ErrorAction SilentlyContinue
  "SONDEO brave-go: HTTP $($r.StatusCode) · Location $($r.Headers.Location) · $($r.Content.Length) bytes"
  Set-Content -Path "sondeo/brave-go.html" -Value $r.Content -Encoding utf8
}

# Las páginas, comprimidas en el registro (los artefactos no siempre se
# pueden bajar desde fuera).
foreach ($n in @("brave-go")) {
  $f = "sondeo/$n.html"
  if (-not (Test-Path $f)) { continue }
  $bytes = [IO.File]::ReadAllBytes((Resolve-Path $f))
  $ms = New-Object IO.MemoryStream
  $gz = New-Object IO.Compression.GZipStream($ms, [IO.Compression.CompressionMode]::Compress)
  $gz.Write($bytes, 0, $bytes.Length); $gz.Close()
  $b64 = [Convert]::ToBase64String($ms.ToArray())
  "=== $n ==="
  for ($i = 0; $i -lt $b64.Length; $i += 200) { "B64 " + $b64.Substring($i, [Math]::Min(200, $b64.Length - $i)) }
  "=== fin ==="
}
