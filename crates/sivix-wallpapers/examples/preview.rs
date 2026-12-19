//! Dev tool: `cargo run --release -p sivix-wallpapers --example preview -- <out_dir> [w h]`
//! writes each design as raw BGRA (<id>.bgra) for quick inspection on any OS.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(args.get(1).cloned().unwrap_or_else(|| ".".into()));
    let w: u32 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(1280);
    let h: u32 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(720);
    std::fs::create_dir_all(&dir).unwrap();
    for d in sivix_wallpapers::DESIGNS {
        let t = std::time::Instant::now();
        let px = sivix_wallpapers::render_bgra(d.id, w, h);
        std::fs::write(dir.join(format!("{}.bgra", d.id)), px).unwrap();
        println!("{} {}x{} in {:?}", d.id, w, h, t.elapsed());
    }
}
