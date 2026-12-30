# Third-party notices

## Dust

Dust (this package's application source and binary) is licensed under the GNU
General Public License, version 3. The full license text is in `LICENSE`
(copied from the Dust repository root).

## Blood UI / Blood standard library

The desktop UI is built with the official Blood `ui` and `ui.tokens` packages
and the Blood compiler/runtime (`blood` 0.0.26). Blood is distributed under the
MIT License:

```text
MIT License

Copyright (c) 2026 Anomaly

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Dynamically linked libraries (not bundled)

- `libwgpu_native.so` from wgpu-native v29 (MIT/Apache-2.0) is required at
  runtime and is not distributed in this tarball.
- System libraries such as Wayland client, XCB, xkbcommon, FreeType, HarfBuzz,
  Fontconfig, ALSA and Vulkan drivers are provided by the host system and are
  not distributed in this tarball.

## ROMs and firmware

No Nintendo DS, 3DS or Switch ROM, BIOS, firmware or other copyrighted console
files are included in this package.
