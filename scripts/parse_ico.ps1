$SRC = "C:\Users\main\Downloads\wave-sound.ico"
$OUT_DIR = "C:\Users\main\Documents\Ai Projects\BD-TTS\assets"
New-Item -ItemType Directory -Force -Path $OUT_DIR | Out-Null

$bytes = [System.IO.File]::ReadAllBytes($SRC)
Write-Host "src bytes:" $bytes.Length
$icon_type=[System.BitConverter]::ToUInt16($bytes,0)
$count=[System.BitConverter]::ToUInt16($bytes,2)
Write-Host "type:" $icon_type "(0=AND,1=PNG)" "frames:" $count

$frames=@()
for($k=0;$k -lt $count;$k++){
    $of=4+$k*16
    $fr=@{} 
    $fr.idx=$k
    $fr.xor_off=[System.BitConverter]::ToUInt32($bytes,$of+4)
    $fr.mask_off=[System.BitConverter]::ToUInt32($bytes,$of+8)
    $fr.w_dir=[System.BitConverter]::ToUInt16($bytes,$of+12)
    $fr.h_dir=[System.BitConverter]::ToUInt16($bytes,$of+14)
    $fr.planes=[System.BitConverter]::ToUInt16($bytes,$of+16)
    $fr.bpp=[System.BitConverter]::ToUInt16($bytes,$of+18)
    $fr.size=[System.BitConverter]::ToUInt32($bytes,$of+20)
    $fr.reserved=[System.BitConverter]::ToUInt32($bytes,$of+24)
    $fr.id=[System.BitConverter]::ToUInt32($bytes,$of+28)
    $frames+=$fr
}

function Test-PngSig([byte[]]$img,[int]$len){
    if($len -lt 8){return $false}
    if($img[0] -ne 0x89 -or $img[1] -ne 0x50 -or $img[2] -ne 0x4E -or $img[3] -ne 0x47 -or $img[4] -ne 0x0D -or $img[5] -ne 0x0A -or $img[6] -ne 0x1A -or $img[7] -ne 0x0A){return $false}
    return $true
}

$big,$big_w,$big_h=$null,0,0
foreach($fr in $frames){
    $off=$fr.xor_off; $size=$fr.size
    $img=$bytes[$off..($off+$size-1)]
    if(-not (Test-PngSig $img $size)){continue}
    $fr.type="PNG"
    $head=$img[8..($img.Length-1)]
    $chunk_type=[BitConverter]::ToString($head[4..7]).Replace('-','')
    if($chunk_type -ne "IHDR"){continue}
    $w=[System.BitConverter]::ToUInt32($head,8)
    $h=[System.BitConverter]::ToUInt32($head,12)
    $depth=$head[16]; $color=$head[17]; $comp=$head[18]; $filt=$head[19]; $inter=$head[20]
    $fr.real_wh=@{w=$w;h=$h}
    $fr.bit_depth=$depth; $fr.color=$color; $fr.comp=$comp; $fr.filt=$filt; $fr.inter=$inter
    Write-Host "frame" $fr.idx ": dir w=$($fr.w_dir) h=$($fr.h_dir) bpp=$($fr.bpp) planes=$($fr.planes) size=$($fr.size)"
    Write-Host "   -> PNG IHDR w=$w h=$h bit_depth=$depth color_type=$color comp=$comp filter=$filt interlace=$inter"
    if($big -eq $null -or $w*$h -gt $big_w*$big_h){$big=$fr; $big_w=$w; $big_h=$h}
}

if($big -eq $null){Write-Host "no readable dimension";exit 1}
Write-Host ""
Write-Host "largest frame:" $big.idx "real_wh w=$big_w h=$big_h" "type=" $big.type
$png_data=$bytes[$big.xor_off..($big.xor_off+$big.size-1)]
$out=Join-Path $OUT_DIR "icon.png"
[System.IO.File]::WriteAllBytes($out,$png_data)
Write-Host "wrote" $out $png_data.Length "bytes"
$head2=$png_data[8..($png_data.Length-1)]
$w2=[System.BitConverter]::ToUInt32($head2,8); $h2=[System.BitConverter]::ToUInt32($head2,12)
Write-Host "verified icon.png IHDR w=$w2 h=$h2"
