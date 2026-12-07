//! Every container in created-shaders.bin translated as for a host of 32-lane waves: its hash, stage and DXIL bytes.
fn main() {
    let file = std::env::args().nth(1).expect("created-shaders.bin");
    larp_shader::emit::set_host_max_wave(32);
    let bytes = std::fs::read(file).unwrap();
    let mut containers = Vec::new();
    let mut at = 8usize;
    while at + 4 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        at += 4;
        let Some(c) = bytes.get(at..at + len) else { break };
        at += len;
        containers.push(c);
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let lines = std::sync::Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                larp_shader::emit::set_host_max_wave(32);
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(c) = containers.get(i) else { break };
                    let hash = blake3::hash(c).to_hex()[..16].to_owned();
                    let line = match std::panic::catch_unwind(|| larp_shader::emit::translate(c)) {
                        Ok(Ok(t)) => format!("{hash}\t{:?}\t{}", t.stage, t.dxil.len()),
                        _ => format!("{hash}\tfail\t0"),
                    };
                    lines.lock().unwrap().push(line);
                }
            });
        }
    });
    for l in lines.into_inner().unwrap() {
        println!("{l}");
    }
}
