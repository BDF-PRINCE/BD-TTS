import struct, os, sys, zlib

SRC = r"C:\Users\main\Downloads\wave-sound.ico"
OUT_DIR = r"C:\Users\main\Documents\Ai Projects\BD-TTS\assets"
os.makedirs(OUT_DIR, exist_ok=True)

data = open(SRC,"rb").read()
print("src bytes:", len(data))
led, count = struct.unpack("<HH", data[:4])
print("type:", led, "(0=AND,1=PNG)", "frames:", count)

frames=[]
for i in range(count):
    b=struct.unpack("<BBBBHHHHHH", data[4+i*16:4+(i+1)*16])
    frames.append({
        "idx":i,
        "xor_off":b[1],"mask_off":b[2],
        "w_dir":b[4],"h_dir":b[5],
        "planes":b[6],"bpp":b[7],
        "size":b[8],"reserved":b[9],"id":b[10],
    })

for fr in frames:
    off=fr["xor_off"]; size=fr["size"]
    img=data[off:off+size]
    if size>=8 and img[:8]==b"\x89PNG\r\n\x1a\n":
        fr["type"]="PNG"
        head=img[8:]
        chunk_len=struct.unpack(">I",head[:4])[0]
        chunk_type=head[4:8]
        if chunk_type==b"IHDR":
            w=struct.unpack(">I",head[8:12])[0]
            h=struct.unpack(">I",head[12:16])[0]
            depth=head[16]
            color=head[17]
            comp=head[18]
            filt=head[19]
            inter=head[20]
            fr["real_wh"]=(w,h)
            fr["bit_depth"]=depth; fr["color_type"]=color; fr["comp"]=comp; fr["filt"]=filt; fr["inter"]=inter
            print(f"frame {fr['idx']}: dir w={fr['w_dir']} h={fr['h_dir']} bpp={fr['bpp']} planes={fr['planes']} size={size}")
            print(f"   -> PNG IHDR w={w} h={h} bit_depth={depth} color_type={color} comp={comp} filter={filt} interlace={inter}")
        else:
            print(f"frame {fr['idx']}: PNG but first chunk is {chunk_type.hex()}")
    else:
        fr["type"]="DIB"
        if size>=2 and img[0]==0x28:
            w=struct.unpack("<I",img[18:22])[0]
            h=struct.unpack("<i",img[22:26])[0]
            fr["real_wh"]=(w,abs(h))
            print(f"frame {fr['idx']}: DIB w={w} h={abs(h)} dir_w={fr['w_dir']} dir_h={fr['h_dir']} bpp={fr['bpp']}")
        else:
            print(f"frame {fr['idx']}: DIB unknown header first={img[:8].hex()}")

big=None
for fr in frames:
    if "real_wh" in fr:
        ar=fr["real_wh"][0]*fr["real_wh"][1]
        if big is None or ar>big[1]:
            big=(fr,ar)

if big is None:
    print("no readable dimension; abort")
    sys.exit(1)
fr,ar=big
print("\nlargest frame:", fr["idx"], "real_wh", fr["real_wh"])
print("type:", fr["type"])

if fr["type"]!="PNG":
    print("Largest frame is not PNG-based; abort")
    sys.exit(2)

png_data=data[fr["xor_off"]:fr["xor_off"]+fr["size"]]
out=os.path.join(OUT_DIR,"icon.png")
open(out,"wb").write(png_data)
print("wrote", out, len(png_data),"bytes")
assert png_data[:8]==b"\x89PNG\r\n\x1a\n"
w=struct.unpack(">I",png_data[16:20])[0]; h=struct.unpack(">I",png_data[20:24])[0]
print("verified icon.png IHDR w=%d h=%d"%(w,h))
