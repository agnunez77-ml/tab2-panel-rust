# Firmware del WiFi (BCM4330)

El chip WiFi necesita su firmware y su archivo de calibración. Son de
Broadcom/Samsung y **no se incluyen** en este repositorio: se copian de tu propia
tablet, desde Android (CyanogenMod 11 en la GT-P3110):

| En la tablet | Acá |
|---|---|
| `/system/etc/wifi/bcmdhd_sta.bin` | `fw_sta.bin` |
| `/system/etc/wifi/nvram_net.txt` | `nvram.txt` |

Con la tablet conectada por adb, desde esta carpeta:

```powershell
./copiar.ps1
```

`isrg-root-x1.der` e `isrg-root-x2.der` son los certificados raíz públicos de
Let's Encrypt, con los que el panel valida el certificado de tu Home Assistant.
