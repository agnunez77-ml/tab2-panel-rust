//! Datos de tu casa: servidor de Home Assistant, entidades y botones.
//! `casa.ejemplo.rs` va en el repositorio; `casa.rs` es el tuyo y no se sube.
//! Si falta `casa.rs`, la compilacion copia el ejemplo (ver build.rs).
use crate::arte as a;
use crate::look::{t, Kind::*, Tile, AMBER, AQUA, MINT, PEACH};

/// Nombre del servidor tal como figura en su certificado TLS (Let's Encrypt).
pub const HA_NAME: &str = "homeassistant.example.org";
/// Su direccion IP en la red local: el panel se conecta directo, sin DNS.
pub const HA_IP: [u8; 4] = [192, 168, 1, 10];
/// Camara que se ve en vivo en el panel.
pub const CAMERA: &str = "camera.entrada";
/// Pronostico (entidad weather) y alerta de lluvia (binary_sensor).
pub const WEATHER: &str = "weather.casa";
pub const RAIN: &str = "binary_sensor.alerta_lluvia";
/// Huso horario, en segundos respecto de UTC.
pub const ZONE: i64 = -3 * 3600;

/// Botones: nombre, entidad, tipo, color e icono. Por ahora la grilla esta
/// pensada para 11 (ver `look::place`).
/// Toggle: un toque. Confirm: pide un segundo toque para encender (apagar es directo). Status: solo muestra.
pub static TILES: [Tile; 11] = [
    t("Jardín", "switch.luz_jardin", Toggle, AMBER, &a::FLOOD),
    t("Living", "light.living", Toggle, AMBER, &a::BULB),
    t("Garage", "switch.luz_garage", Toggle, AMBER, &a::GARAGE),
    t("Filtro", "switch.filtro_pileta", Confirm, AQUA, &a::WAVES),
    t("Calentador", "switch.calentador_pileta", Confirm, PEACH, &a::HEATER),
    t("Clima auto", "input_boolean.clima_automatico", Confirm, MINT, &a::AUTO),
    t("Bomba", "switch.bomba_riego", Status, AQUA, &a::PUMP),
    t("Válvula 1", "switch.valvula_1", Confirm, AQUA, &a::VALVE),
    t("Válvula 2", "switch.valvula_2", Confirm, AQUA, &a::VALVE),
    t("Válvula 3", "switch.valvula_3", Confirm, AQUA, &a::VALVE),
    t("Huerta", "switch.riego_huerta", Confirm, MINT, &a::SPROUT),
];
