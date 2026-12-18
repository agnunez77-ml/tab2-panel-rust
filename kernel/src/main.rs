//! Kernel minimo para la Galaxy Tab 2 7.0 (GT-P3110, OMAP4430).
//! Pizarra tactil sobre la pantalla que dejo encendida el bootloader.
//! En la eMMC solo escribe su zona al final de RECOVERY (flash.rs). Reinicia con Encendido, con SALIR o tras 2 minutos sin
//! uso; si no se ve nada, el tiempo hasta el reinicio es el diagnostico:
//!   20 s  el bloque de video esta encendido, pero sin panel activo
//!   30 s  el bloque de video esta apagado
//!   40 s  excepcion del procesador o panico
#![no_std]
#![no_main]
extern crate alloc;
#[allow(dead_code)]
mod app;
#[allow(dead_code)]
mod arte;
mod cam;
mod casa;
mod conf;
mod draw;
mod flash;
mod ha;
mod hw;
mod idle;
mod log;
mod look;
mod mmu;
mod net;
mod panel;
mod red;
mod reloj;
mod rng;
mod sdio;
mod sens;
mod store;
mod tls;
mod ui;
mod wifi;
mod wpa;

/// Lo que la pizarra le pide al sistema.
mod plat {
    pub use crate::mmu::{cache_is_on, cache_on};
    pub use crate::log::dec as note;
    /// Provoca un error: direccion sin mapear, o instruccion invalida sin MMU.
    pub fn fail() {
        unsafe {
            if cache_is_on() { (0xDEAD_0000 as *const u32).read_volatile(); }
            core::arch::asm!("udf #0");
        }
    }
}

/// Acceso directo al hardware (sin MMU, direccion fisica = direccion).
mod io {
    pub fn rd(a: usize) -> u32 { unsafe { (a as *const u32).read_volatile() } }
    pub fn wr(a: usize, v: u32) {
        unsafe {
            (a as *mut u32).write_volatile(v);
            core::arch::asm!("dsb", options(nostack, preserves_flags));
        }
    }
    pub fn rd16(a: usize) -> u16 { unsafe { (a as *const u16).read_volatile() } }
    pub fn wr16(a: usize, v: u16) {
        unsafe {
            (a as *mut u16).write_volatile(v);
            core::arch::asm!("dsb", options(nostack, preserves_flags));
        }
    }
    /// Contador de 32768 Hz, siempre encendido.
    pub fn ticks() -> u32 { rd(0x4A30_4010) }
}

use core::arch::global_asm;
use core::ffi::c_void;
use draw::{Screen, H, W};
use io::{rd, ticks, wr};

global_asm!(r#"
    .section .text.boot, "ax"
    .arm
    .global _start
_start:
    .rept 8
    mov   r0, r0
    .endr
    b     1f
    .word 0x016f2818            @ firma de zImage
    .word 0
    .word _image_size
1:  cpsid aif, #0x13            @ modo SVC, sin interrupciones
    mrc   p15, 0, r0, c1, c0, 0
    bic   r0, r0, #0x5          @ MMU y cache de datos apagadas
    mcr   p15, 0, r0, c1, c0, 0
    isb
    adr   r0, _start            @ copia a la direccion de enlace
    ldr   r1, =_start
    ldr   r2, =_data_end
    cmp   r0, r1
    beq   3f
2:  ldr   r3, [r0], #4
    str   r3, [r1], #4
    cmp   r1, r2
    blo   2b
3:  ldr   r1, =_data_end
    ldr   r2, =_bss_end
    mov   r3, #0
4:  cmp   r1, r2
    strlo r3, [r1], #4
    blo   4b
    dsb
    mcr   p15, 0, r3, c7, c5, 0 @ invalida cache de instrucciones
    mcr   p15, 0, r3, c7, c5, 6 @ invalida prediccion de saltos
    dsb
    isb
    ldr   pc, =5f
5:  ldr   sp, =_stack_top
    ldr   r0, =vectors
    mcr   p15, 0, r0, c12, c0, 0
    mrc   p15, 0, r0, c1, c0, 2 @ habilita VFP/NEON
    orr   r0, r0, #0xf00000
    mcr   p15, 0, r0, c1, c0, 2
    isb
    mov   r0, #0x40000000
    vmsr  fpexc, r0
    mrc   p15, 0, r0, c1, c0, 0 @ cache de instrucciones encendida
    orr   r0, r0, #0x1000
    mcr   p15, 0, r0, c1, c0, 0
    isb
    bl    kmain
6:  b     6b
    .ltorg

    .balign 32
vectors:
    b     trap0
    b     trap1
    b     trap2
    b     trap3
    b     trap4
    b     trap5
    b     trap6
    b     trap7
    @ Guarda r0-r12, lr, spsr y sp del kernel, y pasa tipo y puntero a Rust.
    .macro TRAP n
trap\n:
    ldr   sp, =_exc_stack_top
    sub   sp, sp, #8
    push  {{r0-r12, lr}}
    mrs   r1, spsr
    str   r1, [sp, #56]
    mrs   r2, cpsr
    cps   #0x13
    mov   r3, sp
    msr   cpsr_c, r2
    str   r3, [sp, #60]
    mov   r0, #\n
    b     trap_common
    .endm
    TRAP 0
    TRAP 1
    TRAP 2
    TRAP 3
    TRAP 4
    TRAP 5
    TRAP 6
    TRAP 7
trap_common:
    cpsid aif
    mov   r1, sp
    bl    trap_rust
7:  b     7b
    .ltorg

    @ mmu_on(tabla): invalida la cache de datos L1 (4 vias x 256 x 32 bytes),
    @ carga la tabla y enciende MMU, caches y prediccion de saltos.
    .global mmu_on
mmu_on:
    mov   r1, #0
    mcr   p15, 2, r1, c0, c0, 0
    isb
    mov   r2, #0
8:  mov   r3, #0
9:  orr   r12, r3, r2, lsl #30
    mcr   p15, 0, r12, c7, c6, 2
    add   r3, r3, #32
    cmp   r3, #0x2000
    blo   9b
    add   r2, r2, #1
    cmp   r2, #4
    blo   8b
    dsb
    mcr   p15, 0, r1, c2, c0, 2
    mcr   p15, 0, r0, c2, c0, 0
    mov   r2, #1
    mcr   p15, 0, r2, c3, c0, 0
    isb
    mcr   p15, 0, r1, c8, c7, 0
    mcr   p15, 0, r1, c7, c5, 0
    mcr   p15, 0, r1, c7, c5, 6
    dsb
    isb
    mrc   p15, 0, r2, c1, c0, 0
    bic   r2, r2, #0x30000000
    orr   r2, r2, #0x1800
    orr   r2, r2, #0x5
    bic   r2, r2, #0x2          @ el bootloader deja prohibidos los accesos desalineados
    mcr   p15, 0, r2, c1, c0, 0
    isb
    bx    lr
"#);

// Direcciones verificadas en la tablet el 2026-12-17, salvo WDT2.
/// Relojes de los bloques GPIO 1, 2 y 5; 1 = encendido automatico.
const GPIO_CLKCTRL: [usize; 3] = [0x4A30_7838, 0x4A00_9460, 0x4A00_9478];
const WDT2_CLKCTRL: usize = 0x4A30_7830;
const PRM_RSTCTRL: usize = 0x4A30_7B00;
const DSS_CLKCTRL: usize = 0x4A00_9120;
const BOOT_FLAG: usize = 0x4A32_6FF8;
const WDT2: usize = 0x4A31_4000;
const DISPC: usize = 0x5800_1000;
/// sec_bootfb=8M@0xbef00000 en la linea de arranque del bootloader.
const BOOTFB: usize = 0xBEF0_0000;

const CONTROL: usize = DISPC + 0x40;
const CONTROL2: usize = DISPC + 0x238;
const GFX_BA0: usize = DISPC + 0x80;
const GFX_BA1: usize = DISPC + 0x84;
const GFX_POSITION: usize = DISPC + 0x88;
const GFX_SIZE: usize = DISPC + 0x8C;
const GFX_ATTR: usize = DISPC + 0xA0;
const GFX_ROW_INC: usize = DISPC + 0xAC;
const GFX_PIXEL_INC: usize = DISPC + 0xB0;
const VID_ATTR: [usize; 3] = [DISPC + 0xCC, DISPC + 0x15C, DISPC + 0x370];
const GO: u32 = 1 << 5;

/// Version de prueba: sale sola por falta de uso y vuelve a Android.
pub const PRUEBA: bool = option_env!("TAB2_PRUEBA").is_some();
/// El usuario pidio ir a Android.
pub static TO_ANDROID: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn wait_secs(n: u32) { for _ in 0..n { hw::ms(1000) } }

fn reset() -> ! {
    wr(PRM_RSTCTRL, rd(PRM_RSTCTRL) | 1); // mismo reset en caliente que usa Linux
    loop {}
}

/// El bloque responde solo si su reloj no esta apagado ni en transicion.
fn clocked(clkctrl: usize) -> bool { matches!(rd(clkctrl) >> 16 & 3, 0 | 2) }

fn watchdog_off() {
    if !clocked(WDT2_CLKCTRL) { return; }
    for v in [0xAAAA, 0x5555] {
        wr(WDT2 + 0x48, v);
        let s = ticks();
        while rd(WDT2 + 0x34) & 0x10 != 0 && ticks().wrapping_sub(s) < 3276 {}
    }
}

/// Apunta la capa GFX a nuestra memoria en el canal que tenga panel activo.
fn take_screen() -> Option<Screen> {
    let (ctrl, chan) = if rd(CONTROL2) & 1 == 1 { (CONTROL2, 1u32 << 30) }
        else if rd(CONTROL) & 1 == 1 { (CONTROL, 0) }
        else { return None };
    let mut s = unsafe { Screen::new(BOOTFB as *mut u32) };
    s.rect(0, 0, W, H, 0x101828);
    for v in VID_ATTR {
        if rd(v) & 1 == 1 { wr(v, rd(v) & !1) }
    }
    wr(GFX_BA0, BOOTFB as u32);
    wr(GFX_BA1, BOOTFB as u32);
    wr(GFX_POSITION, 0);
    wr(GFX_SIZE, ((H as u32 - 1) << 16) | (W as u32 - 1));
    wr(GFX_ROW_INC, 1);
    wr(GFX_PIXEL_INC, 1);
    // Conserva FIFO y rafagas; cambia canal, rotacion, formato (8 = xRGB) y encendido.
    let keep = rd(GFX_ATTR) & !(3 << 30 | 1 << 8 | 3 << 12 | 0xf << 1);
    wr(GFX_ATTR, keep | chan | 8 << 1 | 1);
    wr(ctrl, rd(ctrl) | GO);
    unsafe { (&raw mut SCREEN_ON).write_volatile(true) };
    Some(s)
}

/// Mide dibujo y memoria sin y con cache, y verifica que los datos no cambien.
fn selftest(s: &mut Screen) {
    static mut BUF: [u32; 8192] = [0; 8192];
    let b = (&raw mut BUF).cast::<u32>();
    let us = |t: u32| ticks().wrapping_sub(t) * 15625 / 512;
    for pass in 0..2 {
        if pass == 1 {
            log::line(b"enciendo cache");
            match mmu::cache_on() {
                Ok(()) => log::line(b"cache encendida"),
                Err(m) => { log::line(m); return; }
            }
        }
        let t = ticks();
        s.rect(0, 0, W, H, 0x101828);
        log::dec(b"pantalla_us", us(t));
        let t = ticks();
        let mut bad = 0;
        for round in 0..16u32 {
            for i in 0..8192 { unsafe { b.add(i).write_volatile(i as u32 ^ round << 20) } }
            for i in 0..8192 {
                if unsafe { b.add(i).read_volatile() } != i as u32 ^ round << 20 { bad += 1; }
            }
        }
        log::dec(b"memoria_us", us(t));
        log::dec(b"memoria_errores", bad);
    }
}

#[no_mangle]
extern "C" fn kmain() -> ! {
    log::init();
    log::line(b"kernel v30 iniciado");
    // Pide que el proximo arranque sea normal (Android). Direccion y valores
    // del codigo de Samsung: indicador y orden "RESE".
    log::hex(b"marca_arranque_previa", rd(BOOT_FLAG));
    log::hex(b"marca_orden_previa", rd(BOOT_FLAG - 4));
    // 1: el proximo arranque es normal (este panel). 2: recovery (Android).
    // La version de prueba vuelve siempre a Android, para leer el registro.
    wr(BOOT_FLAG, if PRUEBA { 2 } else { 1 });
    wr(BOOT_FLAG - 4, 0x4553_4552);
    let sctlr: u32;
    unsafe { core::arch::asm!("mrc p15, 0, {}, c1, c0, 0", out(reg) sctlr) };
    log::hex(b"sctlr", sctlr);
    log::hex(b"l2_control", rd(0x4824_2100));
    log::hex(b"dss_clkctrl", rd(DSS_CLKCTRL));
    log::hex(b"wdt2_clkctrl", rd(WDT2_CLKCTRL));
    log::hex(b"mmc5_clkctrl", rd(0x4A00_9560));
    watchdog_off();
    if !clocked(DSS_CLKCTRL) {
        wait_secs(30);
        reset();
    }
    match take_screen() {
        Some(mut s) => {
            for c in GPIO_CLKCTRL { wr(c, rd(c) & !3 | 1); }
            hw::ms(1);
            selftest(&mut s);
            sens::init();
            sens::report();
            unsafe { (*HEAP.0.get()).init(0x9040_0000 as *mut u8, 4 << 20) };
            idle::init();
            store::restore();
            // Copia de trabajo de la pantalla, a continuacion de la memoria dinamica.
            if mmu::cache_is_on() { s = unsafe { Screen::buffered(0x9080_0000 as *mut u32, BOOTFB as *mut u32) }; }
            red::run(&mut s);
            log::line(b"fin, reinicio");
            if TO_ANDROID.load(core::sync::atomic::Ordering::Relaxed) { wr(BOOT_FLAG, 2); log::line(b"  hacia Android"); }
            sens::release();
        }
        None => wait_secs(20),
    }
    reset()
}

/// Memoria dinamica: 4 MB a continuacion del kernel. Un solo hilo.
struct Heap(core::cell::UnsafeCell<linked_list_allocator::Heap>);
unsafe impl Sync for Heap {}
unsafe impl core::alloc::GlobalAlloc for Heap {
    unsafe fn alloc(&self, l: core::alloc::Layout) -> *mut u8 {
        (*self.0.get()).allocate_first_fit(l).map_or(core::ptr::null_mut(), |p| p.as_ptr())
    }
    unsafe fn dealloc(&self, p: *mut u8, l: core::alloc::Layout) {
        (*self.0.get()).deallocate(core::ptr::NonNull::new_unchecked(p), l)
    }
}
/// Memoria dinamica en uso, en KB.
pub fn heap_kb() -> u32 { unsafe { ((*HEAP.0.get()).used() / 1024) as u32 } }

#[global_allocator]
static HEAP: Heap = Heap(core::cell::UnsafeCell::new(linked_list_allocator::Heap::empty()));

static mut SCREEN_ON: bool = false;
static mut FAULTED: bool = false;

/// Prepara la pantalla de error. Sin pantalla, o si el error ocurre mientras
/// se muestra otro, vuelve al aviso por tiempo: 40 s y reinicio.
fn error_screen() -> Screen {
    unsafe {
        if !(&raw const SCREEN_ON).read_volatile() || (&raw const FAULTED).read_volatile() {
            wait_secs(40);
            reset();
        }
        (&raw mut FAULTED).write_volatile(true);
        let mut s = Screen::new(BOOTFB as *mut u32);
        s.rect(0, 0, W, H, 0x7a271a);
        s.text(32, 24, 6, b"ERROR DEL KERNEL", 0xffffff);
        s
    }
}

fn error_end(s: &mut Screen) -> ! {
    s.text(32, 560, 3, b"ENCENDIDO REINICIA - SOLO EN 60 SEGUNDOS", 0xfecdca);
    let t = ticks();
    while hw::keys().power && ticks().wrapping_sub(t) < 60 * 32768 {}
    while !hw::keys().power && ticks().wrapping_sub(t) < 60 * 32768 {}
    reset()
}

/// `f`: r0-r12, lr, spsr y sp guardados por el vector.
#[no_mangle]
extern "C" fn trap_rust(kind: u32, f: &[u32; 16]) -> ! {
    let (dfsr, dfar, ifsr, ifar): (u32, u32, u32, u32);
    unsafe {
        core::arch::asm!("mrc p15, 0, {}, c5, c0, 0", out(reg) dfsr);
        core::arch::asm!("mrc p15, 0, {}, c6, c0, 0", out(reg) dfar);
        core::arch::asm!("mrc p15, 0, {}, c5, c0, 1", out(reg) ifsr);
        core::arch::asm!("mrc p15, 0, {}, c6, c0, 2", out(reg) ifar);
    }
    log::dec(b"EXCEPCION tipo", kind);
    log::hex(b"lr", f[13]);
    log::hex(b"sp", f[15]);
    log::hex(b"dfsr", dfsr);
    log::hex(b"dfar", dfar);
    log::hex(b"ifsr", ifsr);
    let mut s = error_screen();
    let (name, back): (&[u8], u32) = match kind {
        1 => (b"INSTRUCCION INVALIDA", 4),
        2 => (b"LLAMADA AL SISTEMA", 4),
        3 => (b"SALTO A DIRECCION INVALIDA", 4),
        4 => (b"ACCESO A MEMORIA INVALIDO", 8),
        6 => (b"INTERRUPCION INESPERADA", 4),
        7 => (b"INTERRUPCION RAPIDA INESPERADA", 4),
        _ => (b"EXCEPCION DESCONOCIDA", 0),
    };
    s.text(32, 90, 4, name, 0xffd23f);
    let mut line = |x: i32, y: i32, n: &[u8], v: u32| {
        s.text(x, y, 4, n, 0xfecdca);
        s.num(x + 150, y, 4, v, 16, 8, 0xffffff);
    };
    line(32, 150, b"PC", f[13].wrapping_sub(back));
    line(532, 150, b"SP", f[15]);
    line(32, 190, b"CPSR", f[14]);
    let (st, ad) = if kind == 3 { (ifsr, ifar) } else { (dfsr, dfar) };
    if kind == 3 || kind == 4 {
        line(532, 190, b"DIR", ad);
        line(32, 230, b"CAUSA", st);
    }
    for i in 0..13 {
        let n = [b'R', if i > 9 { b'1' } else { b'0' + i as u8 }, if i > 9 { b'0' + i as u8 - 10 } else { b' ' }];
        line(32 + (i as i32 % 2) * 500, 290 + (i as i32 / 2) * 36, &n, f[i]);
    }
    error_end(&mut s)
}

#[panic_handler]
fn panic(p: &core::panic::PanicInfo) -> ! {
    log::line(b"PANICO");
    if let Some(l) = p.location() {
        log::line(l.file().as_bytes());
        log::dec(b"linea", l.line());
    }
    let mut s = error_screen();
    s.text(32, 90, 4, b"PANICO EN RUST", 0xffd23f);
    if let Some(l) = p.location() {
        s.text(32, 150, 4, b"ARCHIVO", 0xfecdca);
        s.text(32, 190, 3, l.file().as_bytes(), 0xffffff);
        s.text(32, 240, 4, b"LINEA", 0xfecdca);
        s.num(182, 240, 4, l.line(), 10, 1, 0xffffff);
    }
    error_end(&mut s)
}

// Los pide el `core` precompilado para tablas de excepciones que no se usan.
#[no_mangle]
extern "C" fn __aeabi_unwind_cpp_pr0() {}
#[no_mangle]
extern "C" fn __aeabi_unwind_cpp_pr1() {}

// El compilador los puede invocar y no hay libc. Volatil para que no los
// reemplace por una llamada a si mismos.
#[no_mangle]
unsafe extern "C" fn memset(d: *mut c_void, v: i32, n: usize) -> *mut c_void {
    let (mut p, mut n, v) = (d.cast::<u8>(), n, v as u8);
    while n > 0 && p as usize & 3 != 0 { p.write_volatile(v); p = p.add(1); n -= 1; }
    let w = u32::from_ne_bytes([v; 4]);
    while n >= 4 { p.cast::<u32>().write_volatile(w); p = p.add(4); n -= 4; }
    while n > 0 { p.write_volatile(v); p = p.add(1); n -= 1; }
    d
}
#[no_mangle]
unsafe extern "C" fn memcpy(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void {
    let (mut p, mut q, mut n) = (d.cast::<u8>(), s.cast::<u8>(), n);
    while n > 0 && p as usize & 3 != 0 { p.write_volatile(q.read()); p = p.add(1); q = q.add(1); n -= 1; }
    if q as usize & 3 == 0 {
        if n >= 32 {
            core::arch::asm!("2:", "ldmia {q}!, {{r3-r5, r8-r10, r12, lr}}", "stmia {p}!, {{r3-r5, r8-r10, r12, lr}}",
                "subs {n}, {n}, #32", "cmp {n}, #32", "bhs 2b", p = inout(reg) p, q = inout(reg) q, n = inout(reg) n,
                out("r3") _, out("r4") _, out("r5") _, out("r8") _, out("r9") _, out("r10") _, out("r12") _, out("lr") _);
        }
        while n >= 4 { p.cast::<u32>().write_volatile(q.cast::<u32>().read()); p = p.add(4); q = q.add(4); n -= 4; }
    } else if mmu::cache_is_on() {
        // Lectura desalineada: valida en memoria normal con la MMU encendida.
        while n >= 4 {
            let v: u32;
            core::arch::asm!("ldr {}, [{}]", out(reg) v, in(reg) q, options(nostack, readonly, preserves_flags));
            p.cast::<u32>().write_volatile(v);
            p = p.add(4); q = q.add(4); n -= 4;
        }
    }
    while n > 0 { p.write_volatile(q.read()); p = p.add(1); q = q.add(1); n -= 1; }
    d
}
#[no_mangle]
unsafe extern "C" fn memmove(d: *mut c_void, s: *const c_void, n: usize) -> *mut c_void {
    if (d as usize) <= s as usize { return memcpy(d, s, n); }
    for i in (0..n).rev() { d.cast::<u8>().add(i).write_volatile(s.cast::<u8>().add(i).read()); }
    d
}
#[no_mangle]
unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    for i in 0..n {
        let d = a.cast::<u8>().add(i).read_volatile() as i32 - b.cast::<u8>().add(i).read_volatile() as i32;
        if d != 0 { return d; }
    }
    0
}
#[no_mangle]
unsafe extern "C" fn bcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 { memcmp(a, b, n) }
/// Lo nombra `alloc`, pero con `panic = "abort"` nunca se llega a usar.
#[no_mangle]
extern "C" fn _Unwind_Resume() -> ! { panic!("unwind") }
