//! Descanso del procesador: en vez de dar vueltas, duerme (WFI) hasta que el
//! temporizador privado lo despierta. Las interrupciones siguen enmascaradas:
//! alcanza con que quede una pendiente, no hay rutina que atender.
use crate::io::{rd, ticks, wr};
use crate::log;

const CPU: usize = 0x4824_0100; // interfaz del controlador de interrupciones
const TIMER: usize = 0x4824_0600;
const DIST: usize = 0x4824_1000;
const ID: u32 = 29;

static mut PER_MS: u32 = 0; // 0 = no disponible
static mut SLEPT: u32 = 0;

fn stop() {
    wr(TIMER + 8, 0);
    wr(TIMER + 12, 1);
    let i = rd(CPU + 0x0C);
    if i & 0x3FF == ID { wr(CPU + 0x10, i); }
    wr(DIST + 0x280, 1 << ID);
}

/// Mide el temporizador y comprueba que su aviso llega antes de confiar en el.
pub fn init() {
    // El procesador y su zona deben quedar encendidos mientras duerme.
    // Como lo deja Linux: el nucleo 0 encendido (el arranque lo deja en inactivo).
    if rd(0x4824_3400) & 3 == 2 { wr(0x4824_3400, rd(0x4824_3400) | 3); }
    let power = (rd(0x4A30_6300) & 3, rd(0x4824_3400) & 3);
    for i in 0..5 { wr(DIST + 0x180 + i * 4, !0); }
    wr(TIMER + 8, 0);
    wr(TIMER + 12, 1);
    wr(TIMER, !0);
    wr(TIMER + 4, !0);
    wr(TIMER + 8, 1);
    let t = ticks();
    while ticks() == t {}
    let (t, c) = (ticks(), rd(TIMER + 4));
    while ticks().wrapping_sub(t) < 328 {}
    let per_ms = (c - rd(TIMER + 4)) / 10;
    stop();
    wr(DIST + 0x400 + 28, rd(DIST + 0x400 + 28) & !0xFF00 | 0x8000);
    wr(DIST + 0x100, 1 << ID);
    wr(DIST, 1);
    wr(CPU + 4, 0xF0);
    wr(CPU, 1);
    wr(TIMER + 4, per_ms);
    wr(TIMER + 8, 5);
    let t = ticks();
    let mut ok = false;
    while ticks().wrapping_sub(t) < 100 { if rd(CPU + 0x18) & 0x3FF == ID { ok = true; break; } }
    for (n, v) in [(&b"energia_mpu"[..], power.0 << 4 | power.1), (b"t_estado", rd(TIMER + 12)), (b"t_control", rd(TIMER + 8)), (b"pendientes", rd(DIST + 0x200)),
        (b"habilitadas", rd(DIST + 0x100)), (b"prioridad", rd(DIST + 0x41C)), (b"d_control", rd(DIST)), (b"c_control", rd(CPU)), (b"mascara", rd(CPU + 4)),
        (b"mas_alta", rd(CPU + 0x18)), (b"grupo", rd(DIST + 0x80)), (b"tipo", rd(DIST + 4))] { log::hex(n, v); }
    stop();
    log::dec(b"temporizador_por_ms", per_ms);
    log::dec(b"descanso_disponible", (ok && power == (3, 3)) as u32);
    if ok && power == (3, 3) && per_ms > 1000 { unsafe { (&raw mut PER_MS).write(per_ms) }; }
}

pub fn nap(ms: u32) {
    let per = unsafe { (&raw const PER_MS).read() };
    if per == 0 || ms == 0 { return; }
    let t = ticks();
    wr(TIMER + 4, per * ms);
    wr(TIMER + 8, 5);
    while rd(TIMER + 12) & 1 == 0 { unsafe { core::arch::asm!("dsb", "wfi", options(nostack)) }; }
    stop();
    unsafe { (&raw mut SLEPT).write((&raw const SLEPT).read().wrapping_add(ticks().wrapping_sub(t))) };
}

/// Tiempo dormido acumulado, en ticks.
pub fn slept() -> u32 { unsafe { (&raw const SLEPT).read() } }
