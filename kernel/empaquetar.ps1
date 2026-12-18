# Arma una imagen de arranque Android (paginas de 2048) con kernel y ramdisk.
# Solo escribe el archivo de salida en la PC; no habla con la tablet.
param(
  [Parameter(Mandatory)][string]$Kernel,
  [Parameter(Mandatory)][string]$Salida,
  [string]$Ramdisk,
  [string]$Cmdline = 'androidboot.hardware=espresso'
)
$ErrorActionPreference = 'Stop'
$pg = 2048; $max = 8MB
$k = [IO.File]::ReadAllBytes($Kernel)
# Sin ramdisk real se pone uno vacio, por si el bootloader exige tamano distinto de cero.
[byte[]]$r = if ($Ramdisk) { [IO.File]::ReadAllBytes($Ramdisk) } else { New-Object byte[] $pg }
$m = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $m
$w.Write([Text.Encoding]::ASCII.GetBytes('ANDROID!'))
# Tamano y direccion de kernel, ramdisk y second; luego tags, pagina y dos reservados.
foreach ($v in $k.Length, 0x40008000, $r.Length, 0x41000000, 0, 0x40F00000, 0x40000100, $pg, 0, 0) { $w.Write([uint32]$v) }
$w.Write((New-Object byte[] 16))
$c = New-Object byte[] 512
$cb = [Text.Encoding]::ASCII.GetBytes($Cmdline)
if ($cb.Length -gt 511) { throw 'linea de arranque demasiado larga' }
[Array]::Copy($cb, $c, $cb.Length); $w.Write($c)
$h = New-Object IO.MemoryStream
foreach ($p in $k, [BitConverter]::GetBytes([uint32]$k.Length), $r, [BitConverter]::GetBytes([uint32]$r.Length), [BitConverter]::GetBytes([uint32]0)) { $h.Write($p, 0, $p.Length) }
$w.Write([Security.Cryptography.SHA1]::Create().ComputeHash($h.ToArray()))
$w.Write((New-Object byte[] 12))
function Pad { $n = ($pg - $m.Length % $pg) % $pg; if ($n) { $w.Write((New-Object byte[] $n)) } }
Pad; $w.Write($k); Pad; $w.Write($r); Pad; $w.Flush()
if ($m.Length -gt $max) { throw "la imagen ($($m.Length)) no entra en 8 MB" }
[IO.File]::WriteAllBytes($Salida, $m.ToArray())