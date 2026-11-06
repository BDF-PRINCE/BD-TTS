#!/usr/bin/env python3
"""
Analyze ICO file frames, extract the largest one to PNG.
Reads PNG-compressed frames via IHDR for true dimensions.
"""
import struct
import sys
import os
from pathlib import Path

def read_ico_frames(ico_path: Path) -> list[dict]:
    """Parse ICO directory entries and return frame info."""
    with open(ico_path, "rb") as f:
        data = f.read()
    
    if len(data) < 6:
        raise ValueError(f"ICO file too small: {len(data)} bytes")
    
    # ICO header: reserved(2), type(2), count(2)
    reserved, ico_type, num_images = struct.unpack_from("<HHH", data, 0)
    
    frames = []
    offset = 6
    for i in range(num_images):
        if offset + 16 > len(data):
            break
        
        # ICO directory entry is 16 bytes:
        # uint8_t width;          (0 means 256)
        # uint8_t height;         (0 means 256)
        # uint8_t colorCount;     (0 means 256 colors or truecolor)
        # uint8_t reserved;       (must be 0)
        # uint16_t planes;        (color planes, usually 1)
        # uint16_t bpp;           (bits per pixel, usually 32 or 0)
        # uint32_t imageSize;     (size of image data in bytes)
        # uint32_t offset;        (offset to image data from start of file)
        width = data[offset]
        height = data[offset + 1]
        color_count = data[offset + 2]
        reserved = data[offset + 3]
        planes = struct.unpack_from("<H", data, offset + 4)[0]
        bpp = struct.unpack_from("<H", data, offset + 6)[0]
        image_size = struct.unpack_from("<I", data, offset + 8)[0]
        data_offset = struct.unpack_from("<I", data, offset + 12)[0]
        
        # width/height: 0 means 256
        real_width = 256 if width == 0 else width
        real_height = 256 if height == 0 else height
        
        frames.append({
            "index": i,
            "width": real_width,
            "height": real_height,
            "color_count": color_count,
            "reserved": reserved,
            "planes": planes,
            "bpp": bpp,
            "image_size": image_size,
            "data_offset": data_offset,
        })
        offset += 16
    
    return frames

def get_png_dimensions(png_data: bytes) -> tuple[int, int, int]:
    """Read PNG IHDR to get real width, height, and color type."""
    if len(png_data) < 24:
        return (0, 0, 0)
    
    # Check PNG signature
    if png_data[:8] != b'\x89PNG\r\n\x1a\n':
        return (0, 0, 0)
    
    # IHDR chunk: length(4) + type(4) + width(4) + height(4) + bit_depth(1) + color_type(1) + ...
    if png_data[12:16] != b'IHDR':
        return (0, 0, 0)
    
    width = struct.unpack_from(">I", png_data, 16)[0]
    height = struct.unpack_from(">I", png_data, 20)[0]
    bit_depth = png_data[24]
    color_type = png_data[25]
    
    return (width, height, color_type)

def extract_largest_frame(ico_path: Path, output_png: Path) -> dict:
    """Extract the largest frame from ICO to PNG."""
    frames = read_ico_frames(ico_path)
    
    if not frames:
        raise ValueError("No frames found in ICO file")
    
    print(f"ICO file: {ico_path} ({ico_path.stat().st_size} bytes)")
    print(f"Frames in directory: {len(frames)}")
    
    # Read the ICO data once
    with open(ico_path, "rb") as f:
        ico_data = f.read()
    
    # For each frame, read the image data and determine true dimensions
    frame_details = []
    for frame in frames:
        offset = frame["data_offset"]
        size = frame["image_size"]
        
        if offset + size > len(ico_data):
            print(f"Warning: frame {frame['index']} image data out of bounds (offset={offset}, size={size}, file={len(ico_data)}), skipping")
            continue
        
        image_data = ico_data[offset:offset + size]
        
        print(f"  Frame {frame['index']}: dir={frame['width']}x{frame['height']}, planes={frame['planes']}, bpp={frame['bpp']}, image_size={size}, offset={offset}")
        
        # Check if it's PNG-compressed
        if image_data[:8] == b'\x89PNG\r\n\x1a\n':
            png_w, png_h, color_type = get_png_dimensions(image_data)
            frame_details.append({
                **frame,
                "is_png": True,
                "png_width": png_w,
                "png_height": png_h,
                "color_type": color_type,
                "image_data": image_data,
            })
            print(f"    -> PNG: {png_w}x{png_h}, color_type={color_type}")
        else:
            # BMP DIB format - use directory dimensions
            frame_details.append({
                **frame,
                "is_png": False,
                "png_width": frame["width"],
                "png_height": frame["height"],
                "color_type": 0,
                "image_data": image_data,
            })
            print(f"    -> BMP DIB (using dir dimensions)")
    
    if not frame_details:
        raise ValueError("No valid frames could be read")
    
    # Find the largest frame by area (using PNG dimensions when available)
    largest = max(frame_details, key=lambda f: f["png_width"] * f["png_height"])
    
    print(f"\nFrame list ({len(frame_details)} frames analyzed):")
    for fd in frame_details:
        if fd["is_png"]:
            print(f"  Frame {fd['index']}: {fd['png_width']}x{fd['png_height']} (PNG, color_type={fd['color_type']}, dir_w={fd['width']}, dir_h={fd['height']})")
        else:
            print(f"  Frame {fd['index']}: {fd['width']}x{fd['height']} (BMP, dir_w={fd['width']}, dir_h={fd['height']})")
    
    print(f"\nLargest frame: Frame {largest['index']} - {largest['png_width']}x{largest['png_height']}")
    
    # Write PNG data if it's a PNG frame
    if largest["is_png"]:
        with open(output_png, "wb") as f:
            f.write(largest["image_data"])
        print(f"Extracted PNG to {output_png} ({output_png.stat().st_size} bytes)")
        return largest
    else:
        # For BMP frames, we'd need to convert - but our source is PNG
        raise ValueError("Largest frame is not PNG-compressed")

if __name__ == "__main__":
    ico_path = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("assets/source-icon.ico")
    output_png = Path(sys.argv[2]) if len(sys.argv) > 2 else Path("assets/icon.png")
    
    result = extract_largest_frame(ico_path, output_png)
    
    # Summary
    print(f"\nSummary:")
    print(f"  Source ICO: {ico_path} ({ico_path.stat().st_size} bytes)")
    print(f"  Largest frame: {result['png_width']}x{result['png_height']}")
    print(f"  Output PNG: {output_png} ({output_png.stat().st_size} bytes)")
