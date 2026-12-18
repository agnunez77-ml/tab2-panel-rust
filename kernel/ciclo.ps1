# Ciclo de prueba: graba la imagen de prueba en boot, arranca nuestro kernel,
# espera que vuelva Android (desde recovery) y muestra el registro.
param([string]$Imagen = "$PSScriptRoot\tab2-kernel-prueba.img", [int]$Espera = 240)
& "$PSScriptRoot\instalar.ps1" -Imagen $Imagen
# Borra la firma del registro anterior, para no confundirlo con uno nuevo.
adb shell "su -c '/data/local/tmp/registro borrar; sync'"
adb reboot
$t = Get-Date; Start-Sleep 12
do { Start-Sleep 3; $b = "$(adb shell getprop sys.boot_completed 2>$null)".Trim() } until ($b -eq '1' -or ((Get-Date) - $t).TotalSeconds -gt $Espera)
"android={0} a los {1:n0} s" -f $b, ((Get-Date) - $t).TotalSeconds
if ($b -ne '1') { 'NO VOLVIO: Encendido + Subir volumen entra a Android'; exit 1 }
adb shell "su -c '/data/local/tmp/registro'"
