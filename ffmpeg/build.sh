#!/usr/bin/env bash
# Builds the FFmpeg the Windows and macOS downloads carry: all that FFmpeg reads by itself, and of what it writes only what Curio and yt-dlp ask for.
#   bash ffmpeg/build.sh windows <folder>   on Ubuntu 24.04: g++-mingw-w64-x86-64-posix nasm meson ninja-build cmake pkg-config
#   bash ffmpeg/build.sh macos <folder>     on a Mac, for its own processor: meson ninja cmake pkgconf, and nasm for Intel
#   bash ffmpeg/build.sh sources <folder>   the sources alone, for the release's source archive
#   bash ffmpeg/build.sh check <folder>     whether the programs in it write and read what Curio needs, on the system they are for
# WORK is the folder for the sources and the unfinished build (default: <folder>-build), JOBS how many compilers run at once.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
what=${1:?windows, macos, sources or check}
mkdir -p "${2:?a folder}"
out=$(cd "$2" && pwd)

sha256() { if command -v sha256sum > /dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d ' ' -f 1; }

fetch() {
  local name version sum url file
  while read -r name version sum url; do
    case $name in '' | '#') continue ;; esac
    file="$1/$name-$version.tar.${url##*.tar.}"
    [ -e "$file" ] && [ "$(sha256 "$file")" = "$sum" ] && continue
    curl -fsSL --retry 5 --retry-all-errors -o "$file" "$url"
    [ "$(sha256 "$file")" = "$sum" ] || { echo "$url doesn't match its SHA-256" >&2; exit 1; }
  done < "$here/sources.txt"
}

# paths stay relative, since programs for Windows don't know those of the shell that runs this
check() {
  local dir f found
  dir=$(mktemp -d)
  cd "$dir"
  ffmpeg() { "$out/ffmpeg" -v error -nostdin -y "$@"; }
  ffmpeg -filter_complex "testsrc2=s=320x240:r=25:d=1;sine=d=1" -c:v libx264 -pix_fmt yuv420p -c:a aac video.mp4
  ffmpeg -i video.mp4 -c copy stream.mpd
  ffmpeg -i stream.mpd -c copy video.mkv
  ffmpeg -i video.mkv -frames:v 1 picture.png
  ffmpeg -i video.mp4 -vn sound.mp3
  ffmpeg -i video.mp4 -vn sound.opus
  base64 --decode <<< "/wpPBgATiAIAvAC1n+AljM32wiAhAC4g73gxxrvGseYA4NyCpEdAMNTMZxAFgBgAJt+SFQBSgkwlCQ==" > picture.jxl
  ffmpeg -i picture.jxl jxl.png
  found=$(for f in video.mkv picture.png sound.mp3 sound.opus jxl.png; do "$out/ffprobe" -v error -show_entries stream=codec_name -of csv=p=0 "$f"; done | tr -d '\r' | xargs)
  [ "$found" = "h264 aac png mp3 opus png" ] || { echo "This FFmpeg made $found" >&2; exit 1; }
  case $("$out/ffmpeg" -v error -protocols) in *https*) ;; *) echo "This FFmpeg has no https" >&2; exit 1 ;; esac
  cd /
  rm -rf "$dir"
}

case $what in
  sources) fetch "$out"; exit ;;
  check) check; exit ;;
  windows)
    host=x86_64-w64-mingw32
    # Ubuntu has mingw with two kinds of threads, and libjxl needs the POSIX ones
    CC=$(command -v $host-gcc-posix || command -v $host-gcc)
    CXX=$(command -v $host-g++-posix || command -v $host-g++)
    # GCC doesn't align the stack for AVX on Windows (GCC bug 54412), which ends a program that relies on it
    CFLAGS="-ffunction-sections -fdata-sections -Wa,-muse-unaligned-vector-move"
    configure="--host=$host" tools="--cross-prefix=$host-"
    ;;
  macos)
    CC=clang CXX=clang++ CFLAGS="" configure="" tools=""
    MACOSX_DEPLOYMENT_TARGET=$(sed -n 's/.*"minimumSystemVersion": *"\([0-9.]*\)".*/\1/p' "$here/../tauri.macos.conf.json")
    export MACOSX_DEPLOYMENT_TARGET
    ;;
  *) echo "windows, macos, sources or check, not $what" >&2; exit 1 ;;
esac

mkdir -p "${WORK:=$out-build}"
work=$(cd "$WORK" && pwd)
sources=$work/sources libs=$work/libs
jobs=${JOBS:-$(getconf _NPROCESSORS_ONLN)}
rm -rf "$libs"
mkdir -p "$sources" "$libs/lib/pkgconfig" "$libs/include"
fetch "$sources"
# only the libraries built here, none of the computer's; CFLAGS leaves how much to optimize to those that choose it themselves
export CC CXX CFLAGS CXXFLAGS="$CFLAGS" PKG_CONFIG_LIBDIR="$libs/lib/pkgconfig" PKG_CONFIG_PATH=""
# a source names itself after the Git repository it lies in, which may be Curio's
export GIT_CEILING_DIRECTORIES="$work"
# the same sources in the same place make the same files
export SOURCE_DATE_EPOCH=0

version() { awk -v name="$1" '$1 == name { print $2 }' "$here/sources.txt"; }

unpack() { rm -rf "$2"; mkdir -p "$2"; tar xf "$sources/$1-$(version "$1")".tar.* -C "$2" --strip-components 1; }

# each part in a folder and a log of its own
build() {
  local code=0
  echo "$(date +%T) $1"
  unpack "$1" "$work/$1"
  set +e
  (set -e; cd "$work/$1"; "build_$1") > "$work/$1.log" 2>&1
  code=$?
  set -e
  [ $code = 0 ] || { tail -n 60 "$work/$1.log" >&2; exit $code; }
}

build_zlib() {
  make -f win32/Makefile.gcc PREFIX="$host-" CC="$CC" CFLAGS="-O2 $CFLAGS" -j"$jobs" libz.a
  cp libz.a "$libs/lib/"
  cp zlib.h zconf.h "$libs/include/"
}

build_x264() {
  # shellcheck disable=SC2086
  ./configure $configure $tools --prefix="$libs" --enable-static --enable-pic --disable-cli --disable-opencl --disable-interlaced --bit-depth=8
  make -j"$jobs"
  make install
}

build_dav1d() {
  local cross=""
  if [ "$what" = windows ]; then
    cross="--cross-file $work/meson.ini"
    printf '%s\n' "[binaries]" "c = '$CC'" "ar = '$host-ar'" "strip = '$host-strip'" "windres = '$host-windres'" "[host_machine]" "system = 'windows'" "cpu_family = 'x86_64'" "cpu = 'x86_64'" "endian = 'little'" > "$work/meson.ini"
  fi
  # shellcheck disable=SC2086
  meson setup out $cross --prefix "$libs" --libdir lib --buildtype release --default-library static -Denable_tools=false -Denable_tests=false
  ninja -C out -j"$jobs" install
}

build_lame() {
  # shellcheck disable=SC2086
  CFLAGS="-O2 $CFLAGS" ./configure $configure --prefix="$libs" --enable-static --disable-shared --disable-frontend --disable-decoder --disable-gtktest
  make -j"$jobs"
  make install
}

build_opus() {
  # shellcheck disable=SC2086
  CFLAGS="-O2 $CFLAGS" ./configure $configure --prefix="$libs" --enable-static --disable-shared --disable-doc --disable-extra-programs
  make -j"$jobs"
  make install
}

build_libxml2() {
  # shellcheck disable=SC2086
  CFLAGS="-O2 $CFLAGS" ./configure $configure --prefix="$libs" --enable-static --disable-shared --with-minimum
  make -j"$jobs"
  make install
}

build_libjxl() {
  local cross="" name
  for name in highway brotli skcms; do unpack $name "third_party/$name"; done
  if [ "$what" = windows ]; then
    cross="-DCMAKE_TOOLCHAIN_FILE=$work/cmake.txt -DCMAKE_EXE_LINKER_FLAGS=-static"
    printf 'set(%s)\n' "CMAKE_SYSTEM_NAME Windows" "CMAKE_SYSTEM_PROCESSOR AMD64" "CMAKE_C_COMPILER $CC" "CMAKE_CXX_COMPILER $CXX" "CMAKE_RC_COMPILER $host-windres" "CMAKE_FIND_ROOT_PATH $libs /usr/$host" "CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER" "CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY" "CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY" > "$work/cmake.txt"
  fi
  # shellcheck disable=SC2086
  cmake -S . -B out -G Ninja $cross -DCMAKE_INSTALL_PREFIX="$libs" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DBUILD_TESTING=OFF -DJPEGXL_ENABLE_TOOLS=OFF -DJPEGXL_ENABLE_DOXYGEN=OFF -DJPEGXL_ENABLE_MANPAGES=OFF -DJPEGXL_ENABLE_BENCHMARK=OFF -DJPEGXL_ENABLE_EXAMPLES=OFF -DJPEGXL_ENABLE_JNI=OFF -DJPEGXL_ENABLE_SJPEG=OFF -DJPEGXL_ENABLE_OPENEXR=OFF -DJPEGXL_ENABLE_JPEGLI=OFF -DJPEGXL_ENABLE_SKCMS=ON -DJPEGXL_BUNDLE_LIBPNG=OFF
  ninja -C out -j"$jobs" install
}

encoders="libx264 aac ac3 alac flac libmp3lame libopus pcm_s16le pcm_s24le pcm_s32le pcm_f32le pcm_u8 pcm_s16be png apng mjpeg gif bmp tiff rawvideo wrapped_avframe ffv1 ass ssa subrip srt webvtt movtext text"

build_ffmpeg() {
  local name platform
  if [ "$what" = windows ]; then
    encoders="$encoders h264_mf"
    # found here first, the compiler's own libraries go into the build instead of being asked for on a computer that hasn't got them
    cp "$("$CXX" -print-file-name=libstdc++.a)" "$("$CC" -print-file-name=libwinpthread.a)" "$libs/lib/"
    cp "$libs/lib/libwinpthread.a" "$libs/lib/libpthread.a"
    platform=(--arch=x86_64 --target-os=mingw32 "$tools" --pkg-config=pkg-config --enable-schannel --enable-mediafoundation --extra-ldflags="-L$libs/lib -static-libgcc -Wl,--gc-sections" --extra-libs="-lstdc++")
  else
    encoders="$encoders h264_videotoolbox"
    # the libraries lie beside the programs, wherever the app is
    platform=(--install-name-dir=@loader_path --enable-securetransport --enable-videotoolbox --extra-ldflags="-L$libs/lib" --extra-libs="-lc++")
  fi
  ./configure --prefix="$work/installed" --cc="$CC" --cxx="$CXX" --pkg-config-flags=--static --extra-version=curio --enable-gpl --enable-version3 --enable-shared --disable-static --disable-debug --disable-doc --disable-ffplay --disable-indevs --disable-outdevs --enable-indev=lavfi --disable-autodetect --enable-zlib --enable-libx264 --enable-libdav1d --enable-libmp3lame --enable-libopus --enable-libjxl --enable-libxml2 --disable-encoders --enable-encoder="${encoders// /,}" --disable-decoder=libopus --extra-cflags="$CFLAGS -I$libs/include" "${platform[@]}"
  # FFmpeg goes on without what it doesn't know or can't build
  for name in $encoders; do grep -qi "^#define CONFIG_${name}_ENCODER 1" config_components.h || { echo "The encoder $name is missing"; return 1; }; done
  make -j"$jobs"
  make install
}

[ "$what" = macos ] || build zlib
for name in x264 dav1d lame opus libxml2 libjxl ffmpeg; do build $name; done

rm -f "$out"/ff* "$out"/*.dll "$out"/*.dylib "$out/LICENSE.txt"
if [ "$what" = windows ]; then
  cp "$work"/installed/bin/*.exe "$work"/installed/bin/*.dll "$out/"
  foreign=$("$host-objdump" -p "$out"/*.exe "$out"/*.dll | awk '/DLL Name: lib/ { print $3 }' | sort -u)
else
  cp "$work"/installed/bin/ff* "$out/"
  # libavcodec.63.dylib is a link to the file with the whole version, and the programs ask for the link's name
  for name in "$work"/installed/lib/lib*.*.dylib; do case ${name##*/} in *.*.*.*) ;; *) cp -L "$name" "$out/" ;; esac; done
  # an Apple Silicon Mac runs nothing unsigned
  codesign --force --sign - "$out"/*
  foreign=$(for name in "$out"/*; do otool -L "$name" | awk 'NR > 1 && $1 !~ /^(@loader_path|\/usr\/lib|\/System)\// { print $1 }'; vtool -show-build "$name" | awk -v oldest="$MACOSX_DEPLOYMENT_TARGET" '$1 == "minos" && $2 + 0 > oldest + 0 { print "macOS " $2 }'; done | sort -u)
fi
[ -z "$foreign" ] || { echo "This FFmpeg needs what other computers don't have:" "$foreign" >&2; exit 1; }

# the terms of everything compiled in
{
  echo "FFmpeg $(version ffmpeg) as Curio builds it, under the GNU General Public License, version 3, which follows, with these libraries under their own terms after it: x264 and LAME (GNU licenses), dav1d, Opus, libxml2, libjxl with Highway, Brotli and skcms, and on Windows zlib."
  echo "The sources and the build script are in the release's Curio-<version>-ffmpeg-source.tar and at https://github.com/Erehr/curio."
  for name in ffmpeg/COPYING.GPLv3 x264/COPYING lame/COPYING dav1d/COPYING opus/COPYING libxml2/Copyright libjxl/LICENSE libjxl/PATENTS libjxl/third_party/highway/LICENSE-BSD3 libjxl/third_party/brotli/LICENSE libjxl/third_party/skcms/LICENSE zlib/LICENSE; do
    [ ! -e "$work/$name" ] || { printf '\n\n===== %s =====\n\n' "$name"; cat "$work/$name"; }
  done
} > "$out/LICENSE.txt"
[ "$what" = windows ] || check
echo "$(date +%T) done"
du -k "$out"/* | sort -n
