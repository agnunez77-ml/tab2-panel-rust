# Graba la version instalada en boot: queda como arranque al prender.
param([string]$Imagen = "$PSScriptRoot\tab2-kernel.img")
$h = (Get-FileHash $Imagen -Algorithm SHA256).Hash.ToLower()
adb push $Imagen /data/local/tmp/tab2-kernel.img | Out-Null
adb push "$PSScriptRoot\grabar_boot.sh" /data/local/tmp/grabar_boot.sh | Out-Null
if ($LASTEXITCODE) { throw 'no se pudo copiar' }
$r = (adb shell "su -c 'sh /data/local/tmp/grabar_boot.sh /data/local/tmp/tab2-kernel.img $h'") -join "`n"
if ($r -notmatch 'RESULTADO: OK') { throw "grabacion fallida: $r" }
"instalado en boot $h"
