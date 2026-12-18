# Drivers de la Galaxy Tab 2 7.0 (GT-P3110) en Rust, sin Linux

Este documento describe todo el hardware que hoy maneja el kernel de
`tab2-panel-rust`: cómo se lo enciende, qué registros y buses usa, qué se midió
en la tablet real y qué limitaciones tiene. La idea es que sirva como base para
cualquier otro uso de la tablet, no solo como panel de Home Assistant.

**Cómo leerlo**
- ✅ **Probado**: funciona en la tablet y se verificó con mediciones o con uso real.
- ⚠️ **Parcial**: funciona con límites conocidos.
- ❌ **No implementado**.
- Cuando algo es una suposición y no una medición, se dice explícitamente.

Todas las direcciones son físicas (el kernel usa un mapa idéntico: virtual = física).
Fuentes principales: el manual técnico del OMAP4430, el código público del kernel de
Samsung para la serie "espresso" y el de Linux (`omap_hsmmc`, `brcmfmac`, `mms136`),
y lecturas hechas en la propia tablet con Android.

---

## 1. Resumen

| Bloque | Chip / módulo | Bus | Estado | Archivo |
|---|---|---|---|---|
| Arranque | Samsung SBL → imagen Android `boot` | — | ✅ | `main.rs`, `empaquetar.ps1` |
| Memoria virtual y cachés | Cortex-A9 MMU, L1, L2 (PL310) | — | ✅ | `mmu.rs` |
| Excepciones y pánico | vectores propios | — | ✅ | `main.rs` |
| Temporizador base | contador de 32 kHz | MMIO | ✅ | `main.rs` (`io::ticks`) |
| Reposo del procesador | WFI + temporizador privado | MMIO / GIC | ✅ | `idle.rs` |
| Pantalla | DSS / DISPC (capa GFX) | MMIO | ✅ | `main.rs`, `draw.rs` |
| Luz de fondo | timer 10 (PWM) + GPIO 95 | MMIO | ✅ | `sens.rs` |
| Táctil | Melfas MMS-136 | I2C3 por software | ✅ | `hw.rs`, `ui.rs` |
| Botones | Encendido, Vol+, Vol− | GPIO | ✅ | `hw.rs` |
| Acelerómetro | Bosch BMA254 | I2C por software | ✅ | `sens.rs` |
| Sensor de luz | Lite-On AL3201 | I2C por software | ✅ | `sens.rs` |
| Batería | Maxim MAX17042 | I2C por software | ✅ | `sens.rs` |
| Cargador | estado por GPIO | GPIO | ⚠️ solo lectura | `sens.rs` |
| PMIC y reloj | TI TWL6032 | I2C1 (hardware) | ✅ | `reloj.rs` |
| WiFi | Broadcom BCM4330 | SDIO (MMC5) | ✅ | `sdio.rs`, `wifi.rs` |
| WPA2-PSK | suplicante propio | — | ✅ | `wpa.rs` |
| TCP/IP | smoltcp 0.14 | — | ✅ | `net.rs` |
| TLS 1.3 | rustls 0.23 + rustls-rustcrypto | — | ✅ | `tls.rs` |
| Memoria interna | eMMC (MMC2) | MMC | ⚠️ solo su zona | `flash.rs`, `store.rs` |
| Números aleatorios | ruido de relojes y eventos | — | ⚠️ ver notas | `rng.rs` |
| Registro de diagnóstico | RAM que sobrevive al reinicio | — | ✅ | `log.rs` |
| Sonido, cámaras, Bluetooth, USB, GPS, brújula, infrarrojo | — | — | ❌ | — |

---

## 2. Plataforma

### 2.1 Procesador y memoria

- **SoC:** TI OMAP4430, dos Cortex-A9. El kernel usa **un solo núcleo**: el segundo
  queda como lo deja el bootloader.
- **Sin interrupciones:** todo funciona por **sondeo** (polling). Las interrupciones
  quedan enmascaradas; para dormir alcanza con que una quede pendiente (ver 2.5).
- **Mapa de memoria del kernel** (`mmu.rs`, secciones de 1 MB):

| Rango | Tamaño | Uso | Atributos |
|---|---|---|---|
| `0x9000_0000` | 12 MB | kernel (≤ 4 MB), heap en `0x9040_0000` (4 MB), copia de pantalla en `0x9080_0000` | normal, caché write-back |
| `0xBEF0_0000` | 8 MB | framebuffer del bootloader (`sec_bootfb=8M@0xbef00000`) | normal sin caché, no ejecutable |
| `0xBF60_0000` | — | registro de diagnóstico (dentro de la reserva de video) | ídem |
| `0xBF62_0000` / `0xBF62_1000` / `0xBF62_2000` | — | red, sesión de HA, orientación y brillo | ídem |
| `0x4800_0000` | 4 MB | periféricos L4 | dispositivo |
| `0x4A00_0000` | 4 MB | periféricos L4-CFG/WKUP | dispositivo |
| `0x5800_0000` | 1 MB | DSS (video) | dispositivo |

  Cualquier acceso fuera de ese mapa da una excepción visible: es intencional.
- **Detalle importante:** el bootloader deja `SCTLR.A = 1` (accesos desalineados
  prohibidos). Se apaga al encender la MMU. El código se compila con
  `+strict-align,-neon` igual.
- **L2:** controlador PL310 en `0x4824_2000`. Se invalida antes de encenderla, por si
  quedaron datos del bootloader.

### 2.2 Cadena de arranque

1. El bootloader de Samsung (SBL) carga una **imagen Android** (`ANDROID!`, páginas
   de 2048) desde `boot` (`KERNEL`, mmcblk0p5) o desde `recovery` (mmcblk0p6).
2. El "kernel" se carga en `0x8180_8000`. Empieza con la firma de zImage
   (`0x016F2818`) para que el SBL lo acepte, y se copia a sí mismo a `0x9000_0000`.
3. Arranque en ensamblador: modo SVC sin interrupciones, MMU y caché de datos
   apagadas, copia a la dirección de enlace, limpieza de `.bss`, invalidación de
   caché de instrucciones y predicción de saltos, pila, vectores, VFP encendido y
   salto a `kmain` en Rust.
4. `empaquetar.ps1` arma la imagen: kernel, un ramdisk vacío de una página (por si
   el SBL exige tamaño distinto de cero) y la línea `androidboot.hardware=espresso`.
   El SBL avisa *"Current kernel is NOT official binary"*, pero arranca igual.

**Elección del arranque** (medido en la tablet):

| Dirección | Valor | Significado para el SBL |
|---|---|---|
| `0x4A32_6FF8` | `1` | próximo arranque normal (`boot`) |
| `0x4A32_6FF8` | `2` | próximo arranque en `recovery` (`g_nRebootReason = 0x2`) |
| `0x4A32_6FF4` | `"NORM"` | orden que deja Android al reiniciar normal |

Esa memoria (SAR) **sobrevive al apagado** mientras haya batería: la última marca
escrita manda también en el siguiente encendido. El reinicio se hace con
`PRM_RSTCTRL` (`0x4A30_7B00`, bit 0), igual que Linux.

### 2.3 Excepciones, pánico y diagnóstico

- Vectores propios: cada excepción guarda r0–r12, lr, spsr y sp y pasa a Rust
  (`trap_rust`), que muestra una pantalla roja con el tipo y los registros.
- `panic` muestra el mensaje en la misma pantalla. Si el error ocurre antes de
  tener pantalla, el **tiempo hasta el reinicio** es el diagnóstico (20 s: video
  encendido sin panel activo; 30 s: video apagado; 40 s: excepción o pánico).
- El **watchdog 2** (`0x4A31_4000`) se apaga al arrancar.
- **Registro** (`log.rs`): texto en `0xBF60_0000` (hasta 60 KB), dentro de la reserva
  de video que Linux no toca. Sobrevive al reinicio en caliente y se lee desde
  Android con `herramientas/src/bin/registro.rs`.

### 2.4 Tiempo

- **Base de tiempo:** contador sincrónico de 32 768 Hz en `0x4A30_4010`
  (`io::ticks`). Todas las esperas y medidas usan ese contador, así no dependen de
  la frecuencia del procesador.
- **Hora real:** RTC del TWL6032, leído por I2C1 al arrancar y una vez por hora
  (`reloj.rs`). Android lo lleva en UTC; la zona horaria la aplica el panel.

### 2.5 Reposo del procesador (`idle.rs`) ✅

- En vez de girar en vacío, el núcleo ejecuta **WFI** y lo despierta el
  **temporizador privado del Cortex-A9** (`0x4824_0600`, interrupción privada 29),
  con el GIC en `0x4824_1000` (distribuidor) y `0x4824_0100` (interfaz).
- Las interrupciones siguen enmascaradas en el procesador: la pendiente basta para
  salir de WFI y no hace falta rutina de atención.
- **Hallazgo:** el bootloader deja el núcleo 0 con próximo estado de energía
  "inactivo" (`PWRSTCTRL = 2`); con eso el reposo no anda. Se fuerza a **encendido
  (3)**, como hace Linux.
- **Medido:** 1 ms ≈ 300 279 cuentas del temporizador; 95–99 % del tiempo en reposo
  con la pantalla quieta, 70 % con la cámara en vivo.

---

## 3. Pantalla y luz

### 3.1 Video (DSS / DISPC) ✅

- No se reconfigura el panel ni los relojes: se **aprovecha lo que dejó encendido
  el bootloader** (panel LVDS de 1024 × 600).
- Se detecta qué canal tiene panel activo (`DISPC_CONTROL` o `CONTROL2`) y se apunta
  la **capa GFX** (`GFX_BA0/BA1`, tamaño, incrementos) al framebuffer en
  `0xBEF0_0000`, formato xRGB de 32 bits. Se apagan las capas de video.
- Se conservan FIFO y ráfagas que dejó el bootloader; se cambia canal, formato y se
  aplica con el bit GO.
- **Dibujo** (`draw.rs`, independiente del hardware): copia de trabajo en RAM con
  caché, ya girada como la ve el usuario, y `flush` copia a la pantalla **solo el
  rectángulo que cambió**: no parpadea. Incluye rectángulos redondeados con borde
  suavizado, texto con antialiasing (Roboto, convertida por `arte/generar.py`),
  íconos e imágenes escaladas.
- **Giro:** cuatro orientaciones por software; redibujar todo al girar tarda ~50 ms.

### 3.2 Luz de fondo ✅

- **Encendido/apagado:** GPIO 95.
- **Intensidad:** PWM con el **timer 10** (`0x4808_6000`), mismo período y modo que
  Android. Curva cuadrática de 1 a 100 (el ojo nota más los cambios con poca luz).
  Debajo de ~4 % de ciclo útil la luz se apaga.
- **Medido:** la pantalla al 97 % consume ~500 mA; al 44 %, ~236 mA en total con
  WiFi y cámara.

---

## 4. Entrada

### 4.1 Botones (`hw.rs`) ✅

| Botón | GPIO | Activo |
|---|---|---|
| Encendido | 3 (banco 1) | alto |
| Volumen − | 8 (banco 1) | bajo |
| Volumen + | 30 (banco 1) | bajo |

Lectura directa del banco GPIO1 (`0x4A31_0000`), sin interrupciones.

### 4.2 Táctil Melfas MMS-136 (`hw.rs`) ✅

- **Bus:** I2C3 por software (pines 130 = SCL, 131 = SDA), dirección `0x48`, ~100 kHz
  (la velocidad sale de contar lecturas de periférico, no de la frecuencia de CPU).
  Colector abierto: la salida siempre vale 0 y se conmuta la dirección del pin.
  Soporta que el chip estire el reloj.
- **Energía:** GPIO 54 (LDO del táctil). **Aviso de datos:** GPIO 46, en bajo.
- **Protocolo:** registro `0x0F` = cantidad de bytes; `0x10` = eventos de 6 bytes
  (id, presionado, X de 12 bits, Y de 12 bits). Hasta 10 dedos.
- El chip ya informa en el mismo sentido que la pantalla (1024 × 600).
- **Resultado:** toque y arrastre precisos (se usan en el teclado y en el
  deslizador de brillo). Por precaución, el arrastre se da por terminado si no hay
  novedades en 2 s, para que un aviso perdido no lo deje colgado.

---

## 5. Sensores, batería y energía (`sens.rs`, `reloj.rs`)

### 5.1 Energía de los sensores

Los sensores de luz, movimiento y brújula se alimentan de **LDO4 (2,8 V) y LDO5
(1,8 V) del TWL6032**. El kernel los enciende por I2C1 con los mismos valores que
Android, solo si estaban apagados (`reloj::sensors_on`).

### 5.2 Buses I2C por software

Los sensores se manejan pin a pin, sin usar los controladores I2C del OMAP (`Bus { scl, sda }`), con las mismas reglas que el táctil. Al terminar se
devuelven los pines como los espera Android (`sens::release`).

| Bus | SCL / SDA | Dispositivos |
|---|---|---|
| Sensores | GPIO 132 / 133 | BMA254 (`0x18`), AL3201 (`0x1C`) |
| Medidor de batería | GPIO 61 / 62 (se prueban también 65/66 y 99/98) | MAX17042 (`0x36`) |

### 5.3 Acelerómetro BMA254 ✅

- Configuración: despierto, rango ±2 g, filtro de 15 Hz. Lectura de 6 bytes desde el
  registro 2; 1024 = 1 g.
- **Ejes:** iguales a los de Android (orientación natural vertical,
  `ro.sf.hwrotation=270`). Como el montaje no es obvio, el panel pide **una
  calibración de un toque** la primera vez y la guarda.
- **Usos medidos:** giro con medio segundo de estabilidad; despertar la pantalla
  cuando alguien levanta o mueve la tablet (umbral 150 de suma de diferencias, sin
  falsos positivos en uso real).

### 5.4 Sensor de luz AL3201 ✅

- Configuración por registros 1, 2 y 0; lectura de 16 bits en `0x0C`/`0x0D`.
- Valor típico en interior: ~300. Se usa para el brillo automático
  (12 + 3·√luz, con la preferencia del usuario encima).

### 5.5 Batería: MAX17042 ✅

| Dato | Registro | Conversión |
|---|---|---|
| Porcentaje | `0x06` | byte alto |
| Tensión | `0x09` | `>> 3` × 0,625 mV |
| Corriente | `0x0B` | × 156,25 µA (con signo: negativo = descarga) |
| Temperatura | `0x08` | byte alto, °C |

- **Medido:** ~170 mA con la pantalla encendida y sin cámara; ~236 mA con cámara;
  ~9 mA con la pantalla apagada (una sola medición); +48 a +84 mA de carga con el cargador.

### 5.6 Cargador ⚠️

- Solo se **lee** el estado: conectado (GPIO 32, en bajo) y cargando (GPIO 142,
  en bajo). La carga la maneja el propio cargador por hardware y funciona.
- No se tocan corrientes ni límites del cargador (por seguridad, a propósito).

### 5.7 PMIC TWL6032 y reloj ✅

- **I2C1 por hardware** (`0x4807_0000`), 100 kHz, dirección `0x48`.
- Lectura del RTC con conversión a segundos Unix. Escritura limitada a encender
  LDO4/LDO5.

---

## 6. WiFi

### 6.1 Controlador SDIO (`sdio.rs`) ✅

- **Módulo MMC5** del OMAP4430 (`0x480D_5000`), por sondeo, **4 bits a 24 MHz**.
- Encendido del chip con **WL_EN = GPIO 104**: bajo 100 ms, alto y 250 ms de espera.
- Comandos CMD52 (un byte) y CMD53 (bloques), con verificación de índice y CRC y
  recuperación de las líneas de comando y datos tras un error.

### 6.2 Broadcom BCM4330 (`wifi.rs`) ✅

Secuencia basada en `brcmfmac` de Linux:

1. Identificación del chip y lectura de su tabla de bloques internos (EROM):
   802.11 (`0x812`), SOCRAM (`0x80E`), SDIO (`0x829`), Cortex-M3 (`0x82A`).
2. Reset del procesador interno, **carga del firmware** a su RAM (288 KB) con
   **relectura completa** para verificarla, y carga del **NVRAM** (calibración).
3. Arranque del firmware, espera del reloj HT y habilitación de la función 2.
4. Órdenes al firmware (`ioctl` e `iovar`): versión, dirección MAC, avisos, radio,
   búsqueda de redes, asociación, claves, ahorro de energía.

- **Firmware:** el mismo que usa Android (`/system/etc/wifi/bcmdhd_sta.bin` y
  `nvram_net.txt`). No se redistribuye; ver `kernel/firmware/LEEME.md`.
  Con `fw_bcmdhd.bin` la función 2 no se habilita.
- **MAC propia** de administración local (`02:54:41:42:32:01`): no se lee la de
  fábrica de `/efs`.
- **Recepción:** tramas de hasta 8 KB; las mayores se descartan sin cortar la
  conexión (el chip a veces manda avisos de más de 2 KB).
- **Control de flujo:** créditos del protocolo SDPCM.
- **Ahorro de energía:** `WLC_SET_PM = 2` con la pantalla baja.
- **Búsqueda:** elige el punto de acceso con mejor señal entre los del mismo nombre.

### 6.3 WPA2-PSK (`wpa.rs`) ✅

- **Suplicante propio:** el firmware no trae WPA2 incluido. Se deriva la PMK
  (PBKDF2-HMAC-SHA1, 4096 vueltas), se responde el **saludo de cuatro mensajes**
  (EAPOL) y se instalan en el chip la clave propia y la del grupo (CCMP/AES).
- Algoritmos de RustCrypto; el protocolo (IEEE 802.11i) es propio.
- Se verifica al arrancar con **vectores publicados del estándar** más un saludo
  completo contra un punto de acceso simulado.
- ❌ No soporta WPA3, WPA2-Enterprise ni redes abiertas.

### 6.4 TCP/IP (`net.rs`) ✅

- **smoltcp 0.14:** Ethernet, IPv4, DHCP, DNS y TCP.
- Dos canales TCP: uno general (16 KB de recepción) y uno para imágenes (64 KB).
- Reconexión automática al perder la red.
- **Medido:** conexión TCP con el servidor local en 5 a 40 ms.

### 6.5 TLS 1.3 (`tls.rs`) ✅

- **rustls 0.23** en modo *unbuffered* (sin `std`) con **rustls-rustcrypto**
  (versión preliminar, sin auditoría).
- Solo **ChaCha20-Poly1305**: sin instrucciones AES, es lo más rápido en este
  procesador.
- Certificados validados contra **ISRG Root X1 y X2** (Let's Encrypt), con la hora
  del RTC.
- Incluye cliente HTTP/1.1 y WebSocket (para la API de Home Assistant).
- **Medido:** negociación TLS ~435 ms; descifrar una imagen de 50 KB, ~8 ms.

### 6.6 Rendimiento de red medido

Por cada imagen JPEG de ~50 KB pedida a Home Assistant:

| Paso | Tiempo |
|---|---|
| Leer paquetes del chip (SDIO) | ~10 ms |
| TCP/IP | ~20 ms |
| Descifrar (TLS) | ~8 ms |
| Decodificar el JPEG (zune-jpeg) | ~64 ms |
| **Esperar al servidor** | **~300 ms** |

Conclusión: el WiFi de la tablet no es el cuello de botella; ~2 imágenes por
segundo están limitadas por el servidor y la cámara.

---

## 7. Almacenamiento (`flash.rs`, `store.rs`) ⚠️

- **eMMC por el módulo MMC2** (`0x480B_4000`), por sondeo, 1 bit a 24 MHz,
  direccionamiento por sectores.
- **Solo escribe en sus últimos 32 sectores (16 KB) de `boot`**, y únicamente
  después de comprobar que la partición empieza con `ANDROID!`, que el tamaño
  declarado deja libre esa zona y que los sectores 4, 12 y 600 coinciden con el
  kernel que está corriendo.
- **Formato:** dos copias alternadas (A/B), cada una con marca, número de versión,
  datos y SHA-1; se relee después de escribir. Un corte de energía durante la
  grabación deja sana la copia anterior.
- **Qué guarda:** red y clave WiFi, sesión de Home Assistant, calibración del
  acelerómetro y brillo. El contenido nunca va al registro de diagnóstico.
- ❌ No hay sistema de archivos ni acceso a otras particiones o a la microSD (a
  propósito).

---

## 8. Números aleatorios (`rng.rs`) ⚠️

El generador por hardware del OMAP4430 no está disponible desde este modo. Se junta
entropía de la **diferencia entre dos relojes independientes** (contador de ciclos
del procesador y cristal de 32 kHz) y de los **tiempos del WiFi y de los toques**,
mezclada con SHA-1. Alimenta WPA2 y TLS.

**Hipótesis no verificada:** la calidad es razonable para este uso, pero no se le
hicieron pruebas estadísticas. Es un punto a mejorar si el proyecto crece.

---

## 9. Lo que no está implementado

| Hardware | Qué haría falta | Dificultad estimada |
|---|---|---|
| **Sonido** (códec Wolfson WM8994 según ALSA de Android) | I2C para el códec, McBSP/McPDM para el audio, amplificador | alta |
| **Bluetooth** (en el mismo BCM4330) | UART propia, encendido, carga de `BCM4330.hcd`, pila HCI/L2CAP; para audio, A2DP y SBC | media (BLE) a muy alta (audio) |
| **Cámaras** (frontal y trasera) | ISS/CSI-2 del OMAP4 y los sensores | muy alta |
| **USB** (adb, accesorios) | controlador MUSB/OTG y su pila | alta |
| **Brújula** (Yamaha, "MS-x" en Android) | I2C, ya alimentada por LDO4/LDO5 | baja |
| **Infrarrojo** | **No confirmado que exista:** Android lo declara, pero su kernel no trae driver ni nodo en `/sys` | desconocida |
| **GPS** | UART y protocolo del módulo | media |
| **Segundo núcleo** | arranque del CPU1 y sincronización | media |
| **Interrupciones** | hoy todo es por sondeo | media |

---

## 10. Herramientas de desarrollo

- **`herramientas/`** corre en Android, como root:
  - `vista`: usa el mismo código de dibujo del kernel y genera capturas sin grabar
    nada.
  - `registro`: lee y borra el registro de diagnóstico.
  - `prueba_tactil` y `leer_i2c`: drivers probados sobre Android por `/dev/mem`.
- **`kernel/compilar.ps1 -Probar`**: compila una variante de prueba que vuelve sola a
  Android, la graba en `boot`, muestra el registro y reinstala la versión definitiva.
- **`grabar_boot.sh` / `grabar_recovery.sh`**: graban con controles de partición,
  tamaño y hash, y releen lo grabado. `grabar_boot.sh` nunca toca la zona de
  guardado.

---

## 11. Ideas para otros usos

Con lo que ya anda, la tablet es una computadora ARM (OMAP4430, hasta 1 GHz) con
pantalla táctil, WiFi con TLS, sensores y batería, que consume ~170 mA con la
pantalla encendida. Algunos
caminos posibles:

- **Biblioteca de drivers** (`crate`) para el OMAP4430 / GT-P3110, separada del panel.
- **Terminal de información** (paradas de transporte, tablero de un servicio,
  monitor de servidores) usando el mismo cliente HTTPS/WebSocket.
- **Marco de fotos** o **reloj despertador**, con brillo automático y sensor de
  movimiento.
- **Control de otros sistemas** por HTTP/MQTT (MQTT requeriría agregar el cliente).
- **Plataforma de aprendizaje** de sistemas operativos en Rust sobre hardware real y
  barato.
