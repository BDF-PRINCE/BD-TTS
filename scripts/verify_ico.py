#!/usr/bin/env python3
"""
Verify ICO file by parsing and validating each frame.
"""
import struct
import sys
from pathlib import Path

def verify_ico(ico_path: Path):
    """Verify ICO file structure and report frame details."""
    with open(ico_path, "rb") as f:
        data = f.read()
    
    if len(data) < 6:
        print(f"Error: ICO file too small ({len(data)} bytes)")
        return False
    
    # Parse ICO header
    reserved, ico_type, num_frames = struct.unpack_from("<HHH", data, 0)
    
    if ico_type != 1:
        print(f"Error: Not an ICO file (type={ico_type})")
        return False
    
    print(f"ICO file: {ico_path}")
    print(f"  File size: {len(data)} bytes")
    print(f"  Frames: {num_frames}")
    
    if num_frames == 0:
        print("  Warning: No frames in ICO")
        return False
    
    # Parse directory entries
    frames = []
    offset = 6
    for i in range(num_frames):
        if offset + 16 > len(data):
            print(f"  Error: Directory truncated at frame {i}")
            return False
        
        width = data[offset]
        height = data[offset + 1]
        color_count = data[offset + 2]
        reserved = data[offset + 3]
        planes = struct.unpack_from("<H", data, offset + 4)[0]
        bpp = struct.unpack_from("<H", data, offset + 6)[0]
        image_size = struct.unpack_from("<I", data, offset + 8)[0]
        data_offset = struct.unpack_from("<I", data, offset + 12)[0]
        
        # 0 in width/height means 256
        real_width = 256 if width == 0 else width
        real_height = 256 if height == 0 else height
        
        frames.append({
            'index': i,
            'width': real_width,
            'height': real_height,
            'planes': planes,
            'bpp': bpp,
            'image_size': image_size,
            'data_offset': data_offset,
        })
        
        offset += 16
    
    print(f"\nFrames ({len(frames)}):")
    for frame in frames:
        # Validate frame
        valid = True
        issues = []
        
        if frame['planes'] != 1:
            issues.append(f"planes={frame['planes']} (expected 1)")
            valid = False
        
        if frame['bpp'] not in (1, 4, 8, 16, 24, 32, 0):
            issues.append(f"bpp={frame['bpp']} (unusual)")
        
        if frame['data_offset'] + frame['image_size'] > len(data):
            issues.append(f"image data exceeds file size")
            valid = False
        
        status = "OK" if valid else f"ISSUES: {', '.join(issues)}"
        print(f"  Frame {frame['index']}: {frame['width']}x{frame['height']} "
              f"(planes={frame['planes']}, bpp={frame['bpp']}, "
              f"size={frame['image_size']}B, offset=0x{frame['data_offset']:X})")
        if issues:
            print(f"    -> {status}")
    
    # Check frame data integrity
    print(f"\nFrame data integrity check:")
    for frame in frames:
        offset = frame['data_offset']
        size = frame['image_size']
        
        if offset + size > len(data):
            print(f"  Frame {frame['index']}: INVALID - data out of bounds")
            continue
        
        # Check if it's a PNG frame
        if size >= 8 and data[offset:offset+8] == b'\x89PNG\r\n\x1a\n':
            print(f"  Frame {frame['index']}: PNG compressed (valid signature)")
        else:
            # Check for BMP/DIB signature
            if size >= 2:
                if data[offset:offset+2] == b'BM':
                    print(f"  Frame {frame['index']}: BMP with file header")
                elif size >= 4:
                    dib_sig = struct.unpack_from("<I", data, offset)[0]
                    if dib_sig in (12, 40, 64, 108, 124):
                        print(f"  Frame {frame['index']}: DIB (BITMAP{({12: 'CORE', 40: 'INFOHEADER', 64: 'V2', 108: 'V3', 124: 'V4'}.get(dib_sig, 'UNKNOWN'))})")
                    else:
                        print(f"  Frame {frame['index']}: Unknown format (first bytes: {data[offset:offset+4].hex()})")
                else:
                    print(f"  Frame {frame['index']}: Unknown format")
    
    print(f"\n--- Verification complete ---")
    return True

if __name__ == "__main__":
    ico_path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("assets/icon.ico")
    verify_ico(ico_path)
