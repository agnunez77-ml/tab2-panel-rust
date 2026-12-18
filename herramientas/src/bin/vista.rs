//! Vista previa del panel: escribe imagenes PPM con los mismos archivos de
//! dibujo que usa el kernel. Uso: vista <carpeta>
extern crate alloc;
#[path = "../../../kernel/src/arte.rs"]
#[allow(dead_code)]
mod arte;
#[path = "../../../kernel/src/draw.rs"]
#[allow(dead_code)]
mod draw;
#[path = "../../../kernel/src/casa.rs"]
#[allow(dead_code)]
mod casa;
#[path = "../../../kernel/src/look.rs"]
#[allow(dead_code)]
mod look;
#[path = "../../../kernel/src/ui.rs"]
#[allow(dead_code, static_mut_refs)]
mod ui;
// Hardware simulado: el boton de encendido se aprieta solo y cierra el teclado.
mod hw {
    #[derive(Clone, Copy)]
    pub struct Touch { pub id: usize, pub down: bool, pub x: i32, pub y: i32 }
    pub const NO_TOUCH: Touch = Touch { id: 0, down: false, x: 0, y: 0 };
    pub struct Keys { pub power: bool }
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    pub fn keys() -> Keys { Keys { power: N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 2 == 1 } }
    pub fn keys_init() {}
    pub fn touch_init() -> Result<(), u8> { Ok(()) }
    pub fn touch_poll(_: &mut [Touch; 10]) -> Result<usize, u8> { Ok(0) }
}
mod io { pub fn ticks() -> u32 { 0 } }
mod rng { pub fn add(_: u32) {} }
mod idle { pub fn nap(_: u32) {} }
use draw::{Screen, Turn, H, W};
use look::*;

fn main() {
    let dir = std::env::args().nth(1).expect("carpeta");
    let on = Cell { val: Val::On, ..EMPTY };
    let off = Cell { val: Val::Off, ..EMPTY };
    let mut c = [off; N];
    c[0] = on; c[2] = on; c[3] = on; c[5] = on;
    c[6] = on;
    c[7].note = Note::Ask;
    c[8].want = Some(true);
    c[9].note = Note::Failed;
    c[10].val = Val::Gone;
    let info = Info { minute: 20804 * 1440 + 20 * 60 + 48, temp: "23.4".into(), humidity: "61".into(), sky: "partlycloudy".into(), rain: Val::On, battery: Some((84, true)), link: Link::Live };
    let calm = Info { minute: 20806 * 1440 + 9 * 60 + 5, temp: "-2.5".into(), sky: "lightning".into(), rain: Val::Off, battery: Some((9, false)), link: Link::Opening, ..info.clone() };
    {
        let (mut back, mut fb) = (vec![0u32; (W * H) as usize], vec![0u32; (W * H) as usize]);
        let mut s = unsafe { Screen::buffered(back.as_mut_ptr(), fb.as_mut_ptr()) };
        let mut b = *b"ejemplo_de_texto@largo";
        ui::edit(&mut s, &mut ui::Pad::new(), b"Clave de ese usuario", &mut b, 22);
        let mut f = format!("P6\n{W} {H}\n255\n").into_bytes();
        for p in fb { f.extend(&p.to_be_bytes()[1..]); }
        std::fs::write(format!("{dir}/teclado.ppm"), f).unwrap();
    }
    let cam: Vec<u32> = (0..320 * 180).map(|k| { let (x, y) = (k % 320, k / 320); ((x * 255 / 320) << 16 | (y * 255 / 180) << 8 | 0x60) as u32 }).collect();
    for (name, turn, i, cells) in [("ancho", Turn::Wide, &info, c), ("alto", Turn::Tall, &info, c), ("ancho2", Turn::Wide, &calm, [off; N]), ("alto2", Turn::Tall, &calm, [on; N])] {
        let (mut back, mut fb) = (vec![0u32; (W * H) as usize], vec![0u32; (W * H) as usize]);
        let mut s = unsafe { Screen::buffered(back.as_mut_ptr(), fb.as_mut_ptr()) };
        s.rotate(turn);
        all(&mut s, i, &cells);
        camera(&mut s, if name.ends_with('2') { None } else { Some((320, 180, &cam[..])) }, if name.ends_with('2') { "Conectando" } else { "" });
        if name == "ancho" { sheet(&mut s, true, 62); }
        if name == "alto2" { sheet(&mut s, false, 30); }
        if name == "alto" { exit_button(&mut s, true); leave_hint(&mut s); }
        s.flush();
        let (w, h) = (s.w, s.h);
        // Lee la pantalla fisica y deshace el giro: prueba tambien `view`.
        let mut out = vec![0u8; (w * h * 3) as usize];
        for y in 0..H { for x in 0..W {
            let (vx, vy) = turn.view(x, y);
            let p = fb[(y * W + x) as usize].to_be_bytes();
            out[((vy * w + vx) * 3) as usize..][..3].copy_from_slice(&p[1..]);
        } }
        let mut f = format!("P6\n{w} {h}\n255\n").into_bytes();
        f.extend(out);
        std::fs::write(format!("{dir}/{name}.ppm"), f).unwrap();
    }
    for t in &TILES { assert!(arte::B18.width(t.name) <= 100, "{}", t.name); }
    for t in ["Automática", "No responde", "Prendiendo", "¿Confirmás?", "Encendido"] { println!("{t} {}", arte::T15.width(t)); }
}
