# Curio licensing

Copyright (c) 2026 Erehr

Curio is free software: you may redistribute it and/or modify it under the terms of the GNU General Public License, version 3 only, as published by the Free Software Foundation. That covers the whole repository: the program, the API client in `src/core/api/client/`, the plugin templates and the code examples in the documentation.

Curio is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.

The GNU GPL version 3 is in [LICENSE](LICENSE); if it is missing, see https://www.gnu.org/licenses/gpl-3.0.html.

## Third-party material

Dependencies, vendored components and reference projects keep their own licenses and notices. Among those shipped with Curio:

- FFmpeg (https://ffmpeg.org) on Windows (`resources/ffmpeg/`) and macOS (`resources/ffmpeg/` in the app's `Contents/Resources`), under the GPL version 3. Curio builds it from unchanged sources with `ffmpeg/build.sh`, which leaves out most of what FFmpeg can write. It is a separate program Curio runs, and plugins may run it too.
- Compiled into that FFmpeg: x264 (GPL version 2 or later), LAME (LGPL), dav1d (BSD 2-clause), Opus, libjxl, Highway and skcms (BSD 3-clause), Brotli and libxml2 (MIT) and, on Windows, zlib (zlib license). `ffmpeg/sources.txt` has their versions, addresses and SHA-256, and `LICENSE.txt` beside the programs has their terms.
- The release carrying a Windows or macOS download also carries `Curio-<version>-ffmpeg-source.tar`: the complete source of that FFmpeg and its libraries, and the script that builds it.
- Vue, OpenVue and Tabler Icons (MIT) in the window.
- pdf.js (Apache-2.0) and foliate-js (MIT, Readest fork) in `web/public/vendor/` for the built-in PDF and ebook reader.
- three.js (MIT), Draco (Apache-2.0), meshoptimizer (MIT) and fflate (MIT) in `web/public/vendor/three/` for the built-in 3D model viewer and thumbnails.
- libwebp (BSD 3-clause) for writing thumbnails.
- QuickJS-ng (MIT) and rquickjs (MIT) for running plugin pages without a window.
- hayro and hayro-syntax (Apache-2.0 or MIT) for native PDF cover thumbnails and metadata extraction.

No trademark rights are granted. Copies received earlier under other terms keep the permissions given with them.
