//! Enter a DVD's title and list its streams: `cargo run -p bloom-dvd --example dvd_title -- /dev/sr0 5`.
use bloom_dvd::Dvd;
fn main() {
    let mut a = std::env::args().skip(1);
    let path = a.next().unwrap_or_else(|| "/dev/sr0".into());
    let title: u32 = a.next().and_then(|t| t.parse().ok()).unwrap_or(1);
    let mut dvd = Dvd::open(std::path::Path::new(&path)).expect("open");
    println!("before start: {:?}", dvd.play_title(title));
    let _ = dvd.read();
    println!("after a read: {:?}", dvd.play_title(title));
    println!(
        "audio {:#?}\nspu {:?}\nvideo {:?}",
        dvd.audio_streams(),
        dvd.spu_streams(),
        dvd.video_format()
    );
}
