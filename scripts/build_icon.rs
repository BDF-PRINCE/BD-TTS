use std::fs;
use std::path::Path;

fn main() {
    let orig = r"C:\Users\main\Downloads\wave-sound.ico";
    let out_dir = r"C:\Users\main\Documents\Ai Projects\BD-TTS\assets";
    fs::create_dir_all(out_dir).unwrap();

    let data = fs::read(orig).unwrap();
    eprintln!("orig bytes: {}", data.len());

    let png_sig: [u8; 8] = [0x89,0x50,0x4E,0x47,0x0D,0x0A,0x1A,0x0A];
    // Find first PNG occurrence only (there's only one PNG inside)
    let mut first_png = None;
    for pos in 0..data.len()-7 {
        if data[pos]   == 0x89 && data[pos+1] == 0x50 && data[pos+2] == 0x4E &&
           data[pos+3] == 0x47 && data[pos+4] == 0x0D && data[pos+5] == 0x0A &&
           data[pos+6] == 0x1A && data[pos+7] == 0x0A {
            first_png = Some(pos);
            break;
        }
    }
    let pos = match first_png {
        Some(p) => p,
        None => { eprintln!("no PNG signature found"); std::process::exit(1); }
    };
    eprintln!("PNG signature at offset {}", pos);

    // Read IHDR at pos+8 (length) +12 (type) +16 (data)
    if pos+20 > data.len() { eprintln!("file too short for IHDR"); std::process::exit(1); }
    let chunk_type = &data[pos+12..pos+16];
    if chunk_type != b"IHDR" { eprintln!("first PNG block is not IHDR"); std::process::exit(1); }
    let w = u32::from_be_bytes([data[pos+16], data[pos+17], data[pos+18], data[pos+19]]);
    let h = u32::from_be_bytes([data[pos+20], data[pos+21], data[pos+22], data[pos+23]]);
    let bit_depth = data[pos+24];
    let color_type = data[pos+25];
    eprintln!("IHDR w={} h={} bit_depth={} color_type={}", w, h, bit_depth, color_type);

    // Walk chunks to find IEND
    let mut cursor = pos;
    loop {
        if cursor+12 > data.len() {
            eprintln!("IEND not found; using file tail");
            break;
        }
        let cl = u32::from_be_bytes([data[cursor], data[cursor+1], data[cursor+2], data[cursor+3]]) as usize;
        let ct = &data[cursor+4..cursor+8];
        if ct == b"IEND" {
            let end = cursor+8+cl;
            eprintln!("IEND at offset {}; png total bytes = {} - {} = {}", cursor, end, pos, end - pos);
            let png_data = data[pos..end].to_vec();
            let out_png = Path::new(out_dir).join("icon.png");
            fs::write(&out_png, &png_data).unwrap();
            eprintln!("wrote icon.png {} bytes", png_data.len());

            // verify
            let v = fs::read(&out_png).unwrap();
            assert_eq!(&v[..8], b"\x89PNG\r\n\x1a\n");
            let vw = u32::from_be_bytes([v[16], v[17], v[18], v[19]]);
            let vh = u32::from_be_bytes([v[20], v[21], v[22], v[23]]);
            eprintln!("verified icon.png w={} h={}", vw, vh);

            eprintln!("");
            eprintln!("FRAME_LIST:");
            eprintln!("  frame 0: PNG IHDR w={} h={} bit_depth={} color_type={} (single PNG frame)", vw, vh, bit_depth, color_type);
            eprintln!("  dir entry (ICO): w_dir=0 h_dir=86 bpp=8224 planes=0 (corrupt ICONDIR — not used)");
            return;
        }
        cursor += 12 + cl;
    }
    eprintln!("reached file end without IEND");
    std::process::exit(1);
}
