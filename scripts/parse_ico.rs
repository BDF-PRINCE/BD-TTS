use std::fs;
use std::path::Path;

fn main() {
    let src = r"C:\Users\main\Downloads\wave-sound.ico";
    let out_dir = r"C:\Users\main\Documents\Ai Projects\BD-TTS\assets";
    fs::create_dir_all(out_dir).unwrap();

    let data = fs::read(src).unwrap();
    eprintln!("src bytes: {}", data.len());

    if data.len() < 6 {
        eprintln!("too short");
        std::process::exit(1);
    }
    let icon_type = u16::from_le_bytes([data[0], data[1]]);
    let count = u16::from_le_bytes([data[2], data[3]]);
    eprintln!("type: {} (0=AND,1=PNG) frames: {}", icon_type, count);

    let mut frames: Vec<(u16,u32,u32,u16,u16,u16,u16,u32)> = Vec::new();
    let mut png_pos = None;
    for i in 0..count {
        let base = 4 + (i as usize) * 16;
        let xor_off  = u32::from_le_bytes([data[base+4], data[base+5], data[base+6], data[base+7]]);
        let mask_off = u32::from_le_bytes([data[base+8], data[base+9], data[base+10], data[base+11]]);
        let w_dir    = u16::from_le_bytes([data[base+12], data[base+13]]);
        let h_dir    = u16::from_le_bytes([data[base+14], data[base+15]]);
        let planes   = u16::from_le_bytes([data[base+16], data[base+17]]);
        let bpp      = u16::from_le_bytes([data[base+18], data[base+19]]);
        let size     = u32::from_le_bytes([data[base+20], data[base+21], data[base+22], data[base+23]]);
        eprintln!("frame {}: dir w={} h={} planes={} bpp={} size={} xor_off={} mask_off={}", i, w_dir, h_dir, planes, bpp, size, xor_off, mask_off);
        frames.push((i as u16, xor_off, mask_off, w_dir, h_dir, planes, bpp, size));

        // Scan for PNG signature at file offset
        if png_pos.is_none() {
            for pos in 0..data.len()-8 {
                if data[pos]   == 0x89 && data[pos+1] == 0x50 && data[pos+2] == 0x4E &&
                   data[pos+3] == 0x47 && data[pos+4] == 0x0D && data[pos+5] == 0x0A &&
                   data[pos+6] == 0x1A && data[pos+7] == 0x0A {
                    png_pos = Some(pos);
                    eprintln!("found PNG signature at file offset {}", pos);
                    break;
                }
            }
        }
    }

    // No PNG in dir entries? Try the scan position to get IHDR
    if let Some(pos) = png_pos {
        let img = &data[pos..data.len()];
        if img.len() >= 16+4+4 {
            let chunk_type = &img[12..16];
            if chunk_type == b"IHDR" {
                let w = u32::from_be_bytes([img[16], img[17], img[18], img[19]]);
                let h = u32::from_be_bytes([img[20], img[21], img[22], img[23]]);
                let depth = img[24];
                let color = img[25];
                eprintln!("PNG at {}: IHDR w={} h={} bit_depth={} color_type={}", pos, w, h, depth, color);
                // Treat as the single frame
                eprintln!("\nlargest frame: index 0 area={} px", (w as u64)*(h as u64));
                let png_data = &data[pos..data.len()];
                fs::write(Path::new(out_dir).join("icon.png"), png_data).unwrap();
                eprintln!("wrote {} {} bytes (scan-based)", out_dir, png_data.len());
                return;
            }
        }
    }

    let png_sig: [u8; 8] = [0x89,0x50,0x4E,0x47,0x0D,0x0A,0x1A,0x0A];
    let mut big_idx: Option<usize> = None;
    let mut big_area: u64 = 0;

    for (i, xor_off, _m, w_dir, h_dir, _p, _b, size) in &frames {
        let off = *xor_off as usize;
        let sz  = *size as usize;
        if off > data.len() || off + sz > data.len() {
            eprintln!("frame {} dir coords invalid off={} sz={} filelen={}", i, off, sz, data.len());
            continue;
        }
        let img = &data[off..off+sz];
        if sz >= 8 && img[..8] == png_sig {
            if sz < 8+4+4+4 { eprintln!("frame {} png too small for IHDR", i); continue; }
            let chunk_type = &img[12..16];
            if chunk_type != b"IHDR" {
                eprintln!("frame {} first chunk not IHDR (got {:?})", i, &img[12..16]);
                continue;
            }
            let w = u32::from_be_bytes([img[16], img[17], img[18], img[19]]);
            let h = u32::from_be_bytes([img[20], img[21], img[22], img[23]]);
            let depth = img[24];
            let color = img[25];
            eprintln!("frame {}: dir w={} h={} bpp={} planes={} size={} -> PNG IHDR w={} h={} bit_depth={} color_type={}", i, w_dir, h_dir, _b, _p, size, w, h, depth, color);
            let area = (w as u64) * (h as u64);
            if area > big_area {
                big_area = area;
                big_idx = Some(*i as usize);
            }
        }
    }

    let big_idx = match big_idx {
        Some(i) => i,
        None => { eprintln!("no readable PNG frame"); std::process::exit(1); }
    };

    eprintln!("\nlargest frame: {} area={} px", big_idx, big_area);
    let (_, xor_off, _m2, _w3, _h3, _p4, _b5, size) = frames[big_idx].clone();
    let off = xor_off as usize;
    let sz = size as usize;
    if off < data.len() && off + sz <= data.len() {
        let png_data = &data[off..off+sz];
        fs::write(Path::new(out_dir).join("icon.png"), png_data).unwrap();
        eprintln!("wrote {} {} bytes (dir-based)", out_dir, png_data.len());
    } else {
        eprintln!("dir offsets invalid; abort");
        std::process::exit(1);
    }
}
