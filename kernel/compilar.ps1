# Compila y arma tab2-kernel.img (version instalada: arranca al prender).
# Con -Probar arma ademas tab2-kernel-prueba.img (vuelve sola a Android), la
# graba en boot, muestra el registro y deja grabada otra vez la instalada.
param([switch]$Probar, [int]$Espera = 240)
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\Temp\tab2-target" }
function Build([string]$Salida, [bool]$Prueba) {
    Remove-Item Env:TAB2_LARGO, Env:TAB2_PRUEBA -ErrorAction SilentlyContinue
    if ($Prueba) { $env:TAB2_PRUEBA = "1"; if ($Espera -gt 1000) { $env:TAB2_LARGO = "1" } }
    Push-Location $PSScriptRoot
    $out = cmd /c "cargo build --release --quiet 2>&1"; $ok = $LASTEXITCODE -eq 0
    Pop-Location
    Remove-Item Env:TAB2_LARGO, Env:TAB2_PRUEBA -ErrorAction SilentlyContinue
    if (-not $ok) { $out | Where-Object { $_ -notmatch 'strict-align|neon|162235|still passed|previously accepted|stably supported|feature request' }; throw 'no compila' }
    $k = "$env:CARGO_TARGET_DIR\armv7-unknown-linux-musleabihf\release\tab2-kernel"
    & "$PSScriptRoot\empaquetar.ps1" -Kernel $k -Salida $Salida
    "kernel: $((Get-Item $k).Length) bytes"
}
if ($Probar) {
    Build "$PSScriptRoot\tab2-kernel-prueba.img" $true
    Build "$PSScriptRoot\tab2-kernel.img" $false
    & "$PSScriptRoot\ciclo.ps1" -Imagen "$PSScriptRoot\tab2-kernel-prueba.img" -Espera $Espera
    & "$PSScriptRoot\instalar.ps1"
} else { Build "$PSScriptRoot\tab2-kernel.img" $false }
