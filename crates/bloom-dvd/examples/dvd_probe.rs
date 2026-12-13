//! Describe a DVD and read its first blocks: `cargo run -p bloom-dvd --example dvd_probe -- /dev/sr0`.

use bloom_dvd::{Dvd, Read, ps};

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| "/dev/sr0".into());
    let path = std::path::Path::new(&path);
    println!("is_dvd: {}", bloom_dvd::is_dvd(path));
    println!("libdvdcss: {}", bloom_dvd::css_available());
    println!("css protected: {:?}", bloom_dvd::css_protected(path));
    let mut dvd = match Dvd::open(path) {
        Ok(d) => d,
        Err(e) => return println!("{e}"),
    };
    println!(
        "title {:?} serial {:?}",
        dvd.title_string(),
        dvd.serial_string()
    );
    for t in dvd.titles() {
        println!("  {t:?}");
    }
    let (mut blocks, mut scrambled) = (0, 0);
    for _ in 0..20_000 {
        match dvd.read() {
            Ok(Read::Block { data, nav }) => {
                blocks += 1;
                scrambled += usize::from(ps::parse(data).scrambled);
                if nav && blocks < 4000 && blocks % 400 == 0 {
                    println!(
                        "  nav {:?} title {:?}",
                        dvd.nav_timing(),
                        dvd.title_and_chapter()
                    );
                }
            }
            Ok(Read::Event(bloom_dvd::Event::Still(d))) => {
                println!(
                    "still {d:?} after {blocks} blocks; audio {:?} spu {:?} video {:?} hl {:?}",
                    dvd.audio_streams(),
                    dvd.spu_streams(),
                    dvd.video_format(),
                    dvd.highlight(false)
                );
                break;
            }
            Ok(Read::Event(e)) => println!("{e:?}"),
            Err(e) => {
                println!("error after {blocks} blocks: {e}");
                break;
            }
        }
    }
    println!("{blocks} blocks, {scrambled} scrambled");
}
