//! The console code and the translation of chosen programs of larp's list of the title's shaders,
//! translated as for a host of 32-lane waves (NVIDIA), for reading the translation's cost.
//!
//!     cargo run --release -p larp-shader --example dump_shaders -- <created-shaders.bin> <out dir> <hash>...
//!
//! A hash is the first 16 hex digits of a container's BLAKE3 (larp's GPU zones "compute <hash>").
//! Writes `<hash>.sp3` (the console program, SP3 text), `<hash>.dxil` (the translated container,
//! for `dxc -dumpbin`) and prints hash, stage, console instructions, wave64 and DXIL bytes.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, out, hashes @ ..] = args.as_slice() else {
        eprintln!("usage: dump_shaders <created-shaders.bin> <out dir> <hash>...");
        std::process::exit(2);
    };
    larp_shader::emit::set_host_max_wave(32);
    let bytes = std::fs::read(file).expect("read the shaders file");
    std::fs::create_dir_all(out).expect("make the out dir");
    let mut at = 8usize;
    while at + 4 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        at += 4;
        let Some(container) = bytes.get(at..at + len) else { break };
        at += len;
        let hash = blake3::hash(container).to_hex()[..16].to_owned();
        if !hashes.iter().any(|h| *h == hash) {
            continue;
        }
        let Ok(c) = larp_shader::Container::parse(container) else { continue };
        let Some(part) = c.part(larp_shader::FourCC::DXIL) else { continue };
        let Ok(programs) = larp_shader::native_programs(part.data) else { continue };
        let Some(p) = programs.into_iter().find(|p| {
            matches!(p.stage, larp_shader::HwStage::Vs | larp_shader::HwStage::Ps | larp_shader::HwStage::Cs | larp_shader::HwStage::Ms)
        }) else {
            continue;
        };
        let code = p.patched_code();
        let insts = larp_shader::gfx10::decode(&code).unwrap_or_default();
        let text: String = insts.iter().map(|i| i.text(p.wave64) + "\n").collect();
        std::fs::write(format!("{out}/{hash}.sp3"), text).unwrap();
        let dxil = match larp_shader::emit::translate(container) {
            Ok(t) => {
                std::fs::write(format!("{out}/{hash}.dxil"), &t.dxil).unwrap();
                t.dxil.len()
            }
            Err(e) => {
                eprintln!("{hash}: {e}");
                0
            }
        };
        println!("{hash}\t{:?}\t{}\twave64={}\tvgprs={}\t{dxil}", p.stage, insts.len(), p.wave64, p.vgprs);
    }
}
