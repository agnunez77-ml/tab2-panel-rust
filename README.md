# tab2-panel-rust

Panel de pared para **Home Assistant** en una **Samsung Galaxy Tab 2 7.0 (GT-P3110)**,
escrito en Rust y corriendo **sin Linux ni Android**: un sistema propio, *bare metal*,
que arranca directo en el panel.

<p><img src="docs/ancho.png" width="62%" alt="Panel horizontal, con el brillo abierto"> <img src="docs/alto.png" width="30%" alt="Panel vertical"></p>

*Vista previa con datos de ejemplo.*

> **Estado: experimental.** Funciona todos los días en una casa, pero está hecho para
> un único modelo de tablet y una sola configuración de hardware. Grabarlo modifica la
> partición de arranque de la tablet. Leé la sección [Riesgos](#riesgos) antes de probarlo.

*English summary: a bare-metal Rust OS that turns an old Galaxy Tab 2 7.0 (GT-P3110,
OMAP4430) into a Home Assistant wall panel. Own drivers for display, touch, WiFi
(BCM4330, WPA2), sensors and battery; TLS 1.3 straight to Home Assistant's WebSocket API.
No Linux, no Android at runtime. Docs are in Spanish; issues in English are welcome.*

## Qué hace

- Botones para encender y apagar entidades de Home Assistant, con confirmación al encender
  las que mueven agua o cambian automatismos (apagar es directo), y botones solo informativos (por ejemplo, una
  bomba que maneja una automatización).
- Estados en vivo por la API WebSocket de Home Assistant (`subscribe_entities`).
- Cámara en vivo (`camera_proxy`, JPEG), con pantalla completa al tocarla.
- Reloj, fecha, pronóstico, alerta de lluvia, batería y estado del WiFi.
- Gira sola entre horizontal y vertical.
- Brillo automático según la luz del ambiente, con deslizador que aprende tu preferencia.
- Se enciende al mover la tablet; atenúa y apaga la pantalla sin uso.
- Guarda la red WiFi, la sesión de Home Assistant y los ajustes en la memoria interna.

Se conecta **directo a Home Assistant por WiFi**: no usa servidores intermedios.

## Hardware

| Componente | Estado |
|---|---|
| Pantalla (DSS) y luz de fondo | ✅ |
| Táctil (Melfas) | ✅ toque y arrastre |
| Botones físicos | ✅ |
| WiFi BCM4330 (SDIO), WPA2-PSK | ✅ suplicante propio |
| TCP/IP (smoltcp), TLS 1.3 (rustls) | ✅ |
| Acelerómetro BMA254 | ✅ giro y despertar |
| Sensor de luz AL3201 | ✅ |
| Batería (MAX17042) | ✅ carga y consumo |
| Reloj (TWL6032) | ✅ |
| Memoria interna (eMMC) | ✅ solo su propia zona de guardado |
| Ahorro de energía (WFI) | ✅ 70–99 % del tiempo en reposo |
| Sonido, cámaras de la tablet, Bluetooth, USB, GPS, brújula | ❌ (ver [DRIVERS.md](docs/DRIVERS.md)) |

## Cómo está organizado

```
kernel/        el sistema: arranque, drivers, red, TLS, Home Assistant e interfaz
  src/casa.ejemplo.rs   ← tus datos van en src/casa.rs (no se sube)
  firmware/    certificados raíz (ISRG) y LEEME para copiar el firmware del WiFi
  arte/        fuentes Roboto e íconos, convertidos por generar.py
herramientas/  programas que corren en Android: vista previa, lector del registro
```

## Cómo usarlo

Necesitás una GT-P3110 con root (probado con CyanogenMod 11), `adb`, Rust (`rustup`)
y PowerShell. El kernel se compila para `armv7-unknown-linux-musleabihf` (solo se usa
su `core`; se enlaza con `rust-lld` como binario plano).

1. **Respaldá** las particiones `KERNEL` (boot), `RECOVERY` y `EFS` de tu tablet a la PC.
2. **Copiá el firmware del WiFi** de tu propia tablet: `kernel/firmware/copiar.ps1` (ver `kernel/firmware/LEEME.md`).
3. **Completá tus datos**: copiá `kernel/src/casa.ejemplo.rs` a `kernel/src/casa.rs` y
   poné el nombre y la IP de tu Home Assistant, la cámara y tus botones.
4. **Compilá**: `kernel/compilar.ps1` arma `kernel/tab2-kernel.img`.
5. **Instalá**: el diseño final deja el panel en `boot` y Android en `recovery`
   (ver abajo). `kernel/instalar.ps1` graba el panel en `boot` con controles de
   partición, tamaño y hash, y lo relee.
6. En el primer arranque elegís la red WiFi, escribís la clave y entrás a Home Assistant
   con un usuario propio para el panel. Todo se escribe en la tablet.

### Arranque

- **Al prender:** arranca el panel (partición `boot`).
- **Android:** queda completo en la partición `recovery`. Se entra con el botón de salir
  del panel (dos toques) o con **Encendido + Subir volumen**.
- El panel guarda sus datos en los últimos 16 KB de `boot`, y solo después de comprobar
  que esa partición contiene su propio código.
- La marca que elige el arranque sobrevive al apagado. Para que, después de usar Android,
  el próximo encendido vuelva al panel, Android ejecuta al arrancar
  `kernel/android/90-panel` (copialo a `/data/local/userinit.d/`, con permiso 755).
  Necesita CyanogenMod/LineageOS con `userinit.d` y `busybox devmem`.

## Riesgos

- Grabar `boot` o `recovery` mal puede dejar la tablet sin arrancar hasta restaurarla con
  el modo Download (Odin/Heimdall). **Hacé el respaldo primero.**
- Nunca toca el bootloader, `EFS` ni tus datos de Android, pero no hay garantía:
  ver las licencias.
- La pila criptográfica usa `rustls-rustcrypto`, una versión preliminar sin auditoría.
- Proyecto personal, sin relación con Samsung, Google ni Home Assistant.

## Licencia

Código bajo **MIT o Apache 2.0**, a tu elección (`LICENSE-MIT`, `LICENSE-APACHE`).
Fuentes Roboto: Apache 2.0. El firmware del WiFi es de Broadcom/Samsung y **no** se
incluye.
