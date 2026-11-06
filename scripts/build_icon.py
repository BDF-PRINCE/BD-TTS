#!/usr/bin/env python3
"""
Generate a multi-size ICO file from a source PNG.
Uses Lanczos resampling for high-quality downscaling.
Produces frames at 256, 128, 64, 48, 32, 24, 16 px (all 32-bit RGBA).
"""
import struct
import sys
from pathlib import Path
from PIL import Image

def create_icon_frame(img: Image.Image, size: int) -> bytes:
    """Create a 32-bit DIB frame of the given size, with proper BMP header."""
    # Downscale with Lanczos
    resized = img.resize((size, size), Image.Resampling.LANCZOS)
    
    # Ensure RGBA
    if resized.mode != 'RGBA':
        resized = resized.convert('RGBA')
    
    # Use PIL to save as BMP, then extract the DIB part
    import io
    buf = io.BytesIO()
    resized.save(buf, format='BMP')
    bmp_data = buf.getvalue()
    
    # BMP file structure:
    # - File header: 14 bytes (BM, file size, reserved, offset to pixel data)
    # - DIB header (BITMAPINFOHEADER): 40 bytes
    # - Color table: 0 bytes for 32-bit
    # - Pixel data
    
    # For ICO, we need DIB header + color table + pixel data (no file header)
    dib_header_size = struct.unpack_from("<I", bmp_data, 14)[0]
    pixel_offset = struct.unpack_from("<I", bmp_data, 10)[0]
    
    # Extract DIB header (40 bytes for BITMAPINFOHEADER)
    dib_header = bmp_data[14:14 + dib_header_size]
    
    # Extract pixel data
    pixel_data = bmp_data[pixel_offset:]
    
    return dib_header + pixel_data

def write_ico(frames: list[bytes], sizes: list[int], output_path: Path):
    """Write ICO file with multiple frames."""
    # Calculate offsets
    dir_size = len(frames) * 16
    offsets = []
    current_offset = dir_size + 6  # ICO header is 6 bytes
    
    for frame_data in frames:
        offsets.append(current_offset)
        current_offset += len(frame_data)
    
    with open(output_path, "wb") as f:
        # ICO header: reserved(2), type(2), count(2)
        f.write(struct.pack("<HHH", 0, 1, len(frames)))
        
        # Directory entries (16 bytes each)
        for i, (frame_data, size) in enumerate(zip(frames, sizes)):
            width = size if size < 256 else 0  # 0 means 256 in ICO
            height = size if size < 256 else 0
            f.write(struct.pack("<BBBBHHII", 
                width, height,     # width, height (1 byte each, 0 = 256)
                0,                  # colorCount (0 for 32-bit)
                0,                  # reserved
                1,                  # planes
                32,                 # bpp
                len(frame_data),    # imageSize
                offsets[i]          # offset
            ))
        
        # Frame data
        for frame_data in frames:
            f.write(frame_data)
    
    print(f"Wrote ICO with {len(frames)} frames to {output_path}")
    print(f"  Total size: {output_path.stat().st_size} bytes")

if __name__ == "__main__":
    source_png = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("assets/icon.png")
    output_ico = Path(sys.argv[2]) if len(sys.argv) > 2 else Path("assets/icon.ico")
    
    if not source_png.exists():
        print(f"Error: Source PNG not found: {source_png}")
        sys.exit(1)
    
    # Open source image
    img = Image.open(source_png)
    print(f"Source image: {source_png} ({img.size[0]}x{img.size[1]}, mode={img.mode})")
    
    # Target sizes
    sizes = [256, 128, 64, 48, 32, 24, 16]
    
    frames = []
    for size in sizes:
        frame_data = create_icon_frame(img, size)
        frames.append(frame_data)
        print(f"  Frame {size}x{size}: {len(frame_data)} bytes")
    
    write_ico(frames, sizes, output_ico)
    print(f"\nDone: {output_ico}")
