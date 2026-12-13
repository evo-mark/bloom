//! Go to a DVD's title menu and decode its buttons: `cargo run -p bloom-dvd --example dvd_menu -- /dev/sr0`.

use bloom_dvd::{Dvd, Event, Read, ps, spu::Assembler};

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/dev/sr0".into());
    let mut dvd = Dvd::open(std::path::Path::new(&path)).expect("open");
    let _ = dvd.read();
    println!("title menu: {:?}", dvd.title_menu());
    let mut asm: Vec<Assembler> = (0..32).map(|_| Assembler::default()).collect();
    let mut palette = [0u32; 16];
    let mut blocks = 0;
    for _ in 0..50_000 {
        match dvd.read() {
            Ok(Read::Block { data, .. }) => {
                blocks += 1;
                let done: Vec<_> = ps::parse(data)
                    .subpictures
                    .into_iter()
                    .filter_map(|(s, pts, payload)| {
                        asm[s as usize].push(pts, payload).map(|sp| (s, sp))
                    })
                    .collect();
                for (s, sp) in done {
                    {
                        let hl = dvd.highlight(false);
                        let px = sp.render(&palette, hl.as_ref());
                        let visible = px.iter().filter(|p| *p >> 24 != 0).count();
                        println!(
                            "spu stream {s} at {} {}x{}+{}+{} forced {} visible {visible} hl {hl:?}",
                            sp.pts, sp.width, sp.height, sp.x, sp.y, sp.forced
                        );
                    }
                }
            }
            Ok(Read::Event(Event::Still(d))) => {
                println!(
                    "still {d:?} after {blocks} blocks; in_title {} video {:?} spu {:?}",
                    dvd.in_title(),
                    dvd.video_format(),
                    dvd.active_spu()
                );
                println!(
                    "press down: {:?}, highlight now {:?}",
                    dvd.press(bloom_dvd::Button::Down),
                    dvd.highlight(false)
                );
                break;
            }
            Ok(Read::Event(Event::Palette(p))) => palette = p,
            Ok(Read::Event(e)) => println!("{e:?}"),
            Err(e) => {
                println!("error after {blocks} blocks: {e}");
                break;
            }
        }
    }
}
