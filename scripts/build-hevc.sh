#!/usr/bin/env bash
# LGPL HEVC and AAC-ELD decoding and AAC-LC encoding, with no network or file I/O.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
dir="${HEVC_BUILD_DIR:-${CARGO_TARGET_DIR:-target}/hevc}"
mkdir -p "$dir"
cd "$dir"
ver=ffmpeg-8.1.4
if ! test -f "$ver.tar.xz"; then
  curl -fLsS --retry 2 "https://ffmpeg.org/releases/$ver.tar.xz" -o "$ver.tar.xz"
fi
echo "8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac  $ver.tar.xz" | sha256sum -c -
test -d "$ver" || tar -xf "$ver.tar.xz"
mode=${1:-arm64}
mkdir -p "$mode"
cd "$mode"
args=(--disable-everything --disable-autodetect --disable-network --disable-programs --disable-doc --disable-avformat --disable-avdevice --disable-avfilter --disable-swresample --disable-debug --disable-shared --enable-static --enable-pic --enable-decoder=hevc,aac --enable-encoder=aac --enable-small --enable-swscale)
case "$mode" in
 arm64|x64)
  arch=aarch64
  if [[ "$mode" == x64 ]]; then
    arch=x86_64
    command -v nasm >/dev/null || { echo "Install NASM for the x64 codec build." >&2; exit 1; }
  fi
  cc="$arch-w64-mingw32-clang"
  args+=(--enable-cross-compile --target-os=mingw32 --arch="$arch" --cross-prefix="$arch-w64-mingw32-" --cc="$cc" --enable-w32threads --enable-d3d11va --enable-hwaccel=hevc_d3d11va --enable-hwaccel=hevc_d3d11va2)
  ;;
 linux) args+=(--disable-x86asm --enable-pthreads);;
 *) exit 1;;
esac
if [[ ! -f ffbuild/config.mak || "$root/scripts/build-hevc.sh" -nt ffbuild/config.mak ]] ||
   ! grep -qx 'CONFIG_AAC_DECODER=yes' ffbuild/config.mak ||
   ! grep -qx 'CONFIG_AAC_ENCODER=yes' ffbuild/config.mak; then
  "../$ver/configure" "${args[@]}"
fi
grep -qx 'CONFIG_AAC_ENCODER=yes' ffbuild/config.mak
make -j"${JOBS:-4}" libavcodec/libavcodec.a libswscale/libswscale.a libavutil/libavutil.a
src="$root/crates/native/codec"
opts=(-O3 -Wall -Wextra -Werror -I. -I"../$ver" "$src/decoder.c" "$src/audio.c" libavcodec/libavcodec.a libswscale/libswscale.a libavutil/libavutil.a)
if [[ "$mode" == arm64 || "$mode" == x64 ]]; then
  grep -q '^CONFIG_HEVC_D3D11VA2_HWACCEL=yes' ffbuild/config.mak
  if [[ "$mode" == arm64 ]]; then
    grep -q '^HAVE_NEON=yes' ffbuild/config.mak
  else
    grep -q '^HAVE_X86ASM=yes' ffbuild/config.mak
  fi
  "$cc" -shared -o DeviceSteerHEVC.dll "${opts[@]}" -lole32 -luuid -ldxguid -lbcrypt -lwinmm -lm -Wl,--gc-sections -s
else
  gcc -fPIC -Wl,-Bsymbolic -shared -o libhevc.so "${opts[@]}" -pthread -lm
fi
