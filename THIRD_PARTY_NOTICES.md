# Third-party notices

This inventory covers the full Cargo.lock dependency graph, including build tools
and target-specific packages. A given binary uses a subset. Numbers refer to
sections in [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt).

Local changes to egui and egui-winit are documented in [vendor/PATCHES.md](vendor/PATCHES.md).
The epaint entries include licenses for Hack, Ubuntu, Noto Emoji and emoji icons.
Entries marked reference supply shared license text when an archive omits a
standalone file. Review the upstream attribution for those packages before
distributing binaries. Cargo author metadata is informational.

Run `cargo fetch --locked` then `python scripts/notices.py` from the repository root.
Review changes to licenses, assets and bundled notices before release.

| Package | Version | Declared license | Text IDs |
| --- | --- | --- | --- |
| ab_glyph | 0.2.32 | Apache-2.0 | 1 |
| ab_glyph_rasterizer | 0.1.10 | Apache-2.0 | 1 |
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | 2, 3, 4 |
| ahash | 0.8.12 | MIT OR Apache-2.0 | 5, 6 |
| android-activity | 0.5.2 | MIT OR Apache-2.0 | 7 |
| android-properties | 0.2.2 | MIT | 8 |
| anyhow | 1.0.104 | MIT OR Apache-2.0 | 9, 4 |
| arboard | 3.6.1 | MIT OR Apache-2.0 | 1, 10 |
| as-raw-xcb-connection | 1.0.1 | MIT OR Apache-2.0 | 11, 12 |
| ashpd | 0.8.1 | MIT | 13 |
| async-broadcast | 0.7.2 | MIT OR Apache-2.0 | 14, 15 |
| async-channel | 2.5.0 | Apache-2.0 OR MIT | 5, 4 |
| async-executor | 1.13.3 | Apache-2.0 OR MIT | 5, 4 |
| async-fs | 2.2.0 | Apache-2.0 OR MIT | 5, 4 |
| async-io | 2.6.0 | Apache-2.0 OR MIT | 5, 4 |
| async-lock | 3.4.2 | Apache-2.0 OR MIT | 5, 4 |
| async-net | 2.0.0 | Apache-2.0 OR MIT | 5, 4 |
| async-process | 2.5.0 | Apache-2.0 OR MIT | 5, 4 |
| async-recursion | 1.1.1 | MIT OR Apache-2.0 | 5, 4 |
| async-signal | 0.2.13 | Apache-2.0 OR MIT | 5, 4 |
| async-task | 4.7.1 | Apache-2.0 OR MIT | 5, 4 |
| async-trait | 0.1.92 | MIT OR Apache-2.0 | 9, 4 |
| atomic-waker | 1.1.2 | Apache-2.0 OR MIT | 5, 4, 16 |
| autocfg | 1.5.1 | Apache-2.0 OR MIT | 5, 17 |
| bitflags | 1.3.2 | MIT/Apache-2.0 | 5, 18 |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | 5, 18 |
| block | 0.1.6 | MIT | 19 |
| block-buffer | 0.10.4 | MIT OR Apache-2.0 | 20, 21 |
| block-sys | 0.2.1 | MIT | 22 |
| block2 | 0.3.0 | MIT | 23 |
| blocking | 1.6.2 | Apache-2.0 OR MIT | 5, 4 |
| bumpalo | 3.20.3 | MIT OR Apache-2.0 | 5, 24 |
| bytemuck | 1.25.2 | Zlib OR Apache-2.0 OR MIT | 25, 26, 27 |
| bytemuck_derive | 1.10.2 | Zlib OR Apache-2.0 OR MIT | 25, 26, 27 |
| byteorder | 1.5.0 | Unlicense OR MIT | 28, 29 |
| byteorder-lite | 0.1.0 | Unlicense OR MIT | 29 |
| bytes | 1.12.1 | MIT | 30 |
| calloop | 0.12.4 | MIT | 31 |
| calloop | 0.14.3 | MIT | 31 |
| calloop-wayland-source | 0.2.0 | MIT | 32 |
| calloop-wayland-source | 0.4.1 | MIT | 32 |
| cc | 1.8.0 | MIT OR Apache-2.0 | 5, 33 |
| cesu8 | 1.1.0 | Apache-2.0/MIT | 34 |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | 5, 33 |
| cfg_aliases | 0.1.1 | MIT | 35, 36 |
| cfg_aliases | 0.2.2 | MIT | 35, 36 |
| cgl | 0.3.2 | MIT / Apache-2.0 | 37, 5, 38 |
| clipboard-win | 5.4.1 | BSL-1.0 | 39 |
| cocoa | 0.25.0 | MIT OR Apache-2.0 | 5, 38 |
| cocoa-foundation | 0.1.2 | MIT OR Apache-2.0 | 5, 38 |
| color_quant | 1.1.0 | MIT | 40 |
| combine | 4.6.7 | MIT | 41 |
| concurrent-queue | 2.5.0 | Apache-2.0 OR MIT | 5, 4 |
| core-foundation | 0.9.4 | MIT OR Apache-2.0 | 5, 38 |
| core-foundation-sys | 0.8.7 | MIT OR Apache-2.0 | 5, 38 |
| core-graphics | 0.23.2 | MIT OR Apache-2.0 | 5, 38 |
| core-graphics-types | 0.1.3 | MIT OR Apache-2.0 | 5, 38 |
| cpufeatures | 0.2.17 | MIT OR Apache-2.0 | 20, 42 |
| crc32fast | 1.5.2 | MIT OR Apache-2.0 | 43, 44 |
| crossbeam-utils | 0.8.23 | MIT OR Apache-2.0 | 5, 45 |
| crunchy | 0.2.4 | MIT | 46 |
| crypto-common | 0.1.7 | MIT OR Apache-2.0 | 20, 47 |
| cursor-icon | 1.2.0 | MIT OR Apache-2.0 OR Zlib | 48, 49, 50 |
| digest | 0.10.7 | MIT OR Apache-2.0 | 20, 51 |
| dispatch | 0.2.0 | MIT | 52 |
| dispatch2 | 0.3.0 | Zlib OR Apache-2.0 OR MIT | 34 |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 | 5, 4 |
| dlib | 0.5.2 | MIT | 53 |
| document-features | 0.2.12 | MIT OR Apache-2.0 | 54, 55 |
| downcast-rs | 1.2.1 | MIT/Apache-2.0 | 34, 56 |
| ecolor | 0.27.2 | MIT OR Apache-2.0 | 34, 57 |
| eframe | 0.27.2 | MIT OR Apache-2.0 | 34, 57 |
| egui | 0.27.2 | MIT OR Apache-2.0 | 34, 57 |
| egui-winit | 0.27.2 | MIT OR Apache-2.0 | 34, 57 |
| egui_glow | 0.27.2 | MIT OR Apache-2.0 | 34, 57 |
| emath | 0.27.2 | MIT OR Apache-2.0 | 34, 57 |
| encoding_rs | 0.8.35 | (Apache-2.0 OR MIT) AND BSD-3-Clause | 11, 58, 59 |
| endi | 1.1.1 | MIT | 4 |
| enumflags2 | 0.7.12 | MIT OR Apache-2.0 | 60, 61 |
| enumflags2_derive | 0.7.12 | MIT OR Apache-2.0 | 62, 63 |
| epaint | 0.27.2 | (MIT OR Apache-2.0) AND OFL-1.1 AND LicenseRef-UFL-1.0 | 34, 57, 64, 65, 66, 67 |
| equivalent | 1.0.2 | Apache-2.0 OR MIT | 5, 68 |
| errno | 0.3.14 | MIT OR Apache-2.0 | 5, 69 |
| error-code | 3.3.2 | BSL-1.0 | 39 |
| event-listener | 5.4.2 | Apache-2.0 OR MIT | 5, 4 |
| event-listener-strategy | 0.5.4 | Apache-2.0 OR MIT | 5, 4 |
| fastrand | 2.5.0 | Apache-2.0 OR MIT | 5, 4 |
| fax | 0.2.7 | MIT | 70 |
| fdeflate | 0.3.7 | MIT OR Apache-2.0 | 1, 71 |
| find-msvc-tools | 0.1.14 | MIT OR Apache-2.0 | 5, 33 |
| flate2 | 1.1.10 | MIT OR Apache-2.0 | 5, 72 |
| foreign-types | 0.5.0 | MIT/Apache-2.0 | 43, 73 |
| foreign-types-macros | 0.2.3 | MIT/Apache-2.0 | 43, 73 |
| foreign-types-shared | 0.3.1 | MIT/Apache-2.0 | 43, 73 |
| form_urlencoded | 1.2.2 | MIT OR Apache-2.0 | 5, 74 |
| futures-channel | 0.3.34 | MIT OR Apache-2.0 | 75, 76 |
| futures-core | 0.3.34 | MIT OR Apache-2.0 | 75, 76 |
| futures-io | 0.3.34 | MIT OR Apache-2.0 | 75, 76 |
| futures-lite | 2.6.1 | Apache-2.0 OR MIT | 5, 4, 16 |
| futures-macro | 0.3.34 | MIT OR Apache-2.0 | 75, 76 |
| futures-sink | 0.3.34 | MIT OR Apache-2.0 | 75, 76 |
| futures-task | 0.3.34 | MIT OR Apache-2.0 | 75, 76 |
| futures-util | 0.3.34 | MIT OR Apache-2.0 | 75, 76 |
| generic-array | 0.14.7 | MIT | 77 |
| gethostname | 1.1.0 | Apache-2.0 | 5 |
| getrandom | 0.2.17 | MIT OR Apache-2.0 | 78, 79 |
| getrandom | 0.3.4 | MIT OR Apache-2.0 | 78, 80 |
| getrandom | 0.4.3 | MIT OR Apache-2.0 | 78, 81 |
| gif | 0.14.2 | MIT OR Apache-2.0 | 5, 82 |
| gl_generator | 0.14.0 | Apache-2.0 | 34 |
| glow | 0.13.1 | MIT OR Apache-2.0 OR Zlib | 5, 4, 83 |
| glutin | 0.31.3 | Apache-2.0 | 84 |
| glutin-winit | 0.4.2 | MIT | 85 |
| glutin_egl_sys | 0.6.0 | Apache-2.0 | 84 |
| glutin_glx_sys | 0.5.0 | Apache-2.0 | 84 |
| glutin_wgl_sys | 0.5.0 | Apache-2.0 | 84 |
| half | 2.7.1 | MIT OR Apache-2.0 | 1, 86 |
| hashbrown | 0.17.1 | MIT OR Apache-2.0 | 5, 87 |
| hermit-abi | 0.5.2 | MIT OR Apache-2.0 | 5, 4 |
| hex | 0.4.3 | MIT OR Apache-2.0 | 43, 88 |
| home | 0.5.11 | MIT OR Apache-2.0 | 3, 4 |
| icrate | 0.0.4 | MIT | 89 |
| icu_collections | 2.3.0 | Unicode-3.0 | 90 |
| icu_locale_core | 2.3.0 | Unicode-3.0 | 90 |
| icu_normalizer | 2.3.0 | Unicode-3.0 | 90 |
| icu_normalizer_data | 2.3.0 | Unicode-3.0 | 90 |
| icu_properties | 2.3.0 | Unicode-3.0 | 90 |
| icu_properties_data | 2.3.0 | Unicode-3.0 | 90 |
| icu_provider | 2.3.1 | Unicode-3.0 | 90 |
| idna | 1.1.0 | MIT OR Apache-2.0 | 5, 91 |
| idna_adapter | 1.2.2 | Apache-2.0 OR MIT | 5, 92 |
| image | 0.24.9 | MIT OR Apache-2.0 | 1, 71 |
| image | 0.25.10 | MIT OR Apache-2.0 | 1, 71 |
| indexmap | 2.14.2 | Apache-2.0 OR MIT | 5, 93 |
| jni | 0.21.1 | MIT/Apache-2.0 | 5, 94 |
| jni-sys | 0.3.0 | MIT/Apache-2.0 | 43, 95 |
| jobserver | 0.1.35 | MIT OR Apache-2.0 | 5, 33 |
| js-sys | 0.3.104 | MIT OR Apache-2.0 | 5, 33 |
| khronos_api | 3.1.0 | Apache-2.0 | 34 |
| libc | 0.2.190 | MIT OR Apache-2.0 | 9, 96 |
| libloading | 0.8.9 | ISC | 97 |
| libredox | 0.1.12 | MIT | 98 |
| linux-raw-sys | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 5, 99, 4 |
| linux-raw-sys | 0.4.15 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 5, 99, 4 |
| litemap | 0.8.3 | Unicode-3.0 | 90 |
| litrs | 1.0.0 | MIT OR Apache-2.0 | 9, 100 |
| lock_api | 0.4.14 | MIT OR Apache-2.0 | 5, 101 |
| log | 0.4.34 | MIT OR Apache-2.0 | 5, 18 |
| malloc_buf | 0.0.6 | MIT | 102 |
| memchr | 2.8.3 | Unlicense OR MIT | 28, 29 |
| memmap2 | 0.9.9 | MIT OR Apache-2.0 | 103, 104 |
| memoffset | 0.9.1 | MIT | 105 |
| miniz_oxide | 0.8.9 | MIT OR Zlib OR Apache-2.0 | 106, 1, 107, 108 |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 | 106, 1, 107, 108 |
| moxcms | 0.8.1 | BSD-3-Clause OR Apache-2.0 | 109, 110 |
| ndk | 0.8.0 | MIT OR Apache-2.0 | 34 |
| ndk-context | 0.1.1 | MIT OR Apache-2.0 | 34 |
| ndk-sys | 0.5.0+25.2.9519653 | MIT OR Apache-2.0 | 34 |
| nix | 0.29.0 | MIT | 111 |
| nohash-hasher | 0.2.0 | Apache-2.0 OR MIT | 11, 112 |
| num-traits | 0.2.19 | MIT OR Apache-2.0 | 5, 18 |
| num_enum | 0.7.5 | BSD-3-Clause OR MIT OR Apache-2.0 | 9, 113, 4 |
| num_enum_derive | 0.7.5 | BSD-3-Clause OR MIT OR Apache-2.0 | 9, 113, 4 |
| objc | 0.2.7 | MIT | 114 |
| objc-foundation | 0.1.1 | MIT | 115 |
| objc-sys | 0.3.5 | MIT | 116 |
| objc2 | 0.4.1 | MIT | 117 |
| objc2 | 0.6.3 | MIT | 118 |
| objc2-app-kit | 0.3.2 | Zlib OR Apache-2.0 OR MIT | 34 |
| objc2-core-foundation | 0.3.2 | Zlib OR Apache-2.0 OR MIT | 34 |
| objc2-core-graphics | 0.3.2 | Zlib OR Apache-2.0 OR MIT | 34 |
| objc2-encode | 3.0.0 | MIT | 119 |
| objc2-encode | 4.1.0 | MIT | 120 |
| objc2-foundation | 0.3.2 | MIT | 121 |
| objc2-io-surface | 0.3.2 | Zlib OR Apache-2.0 OR MIT | 34 |
| objc_id | 0.1.1 | MIT | 122 |
| once_cell | 1.21.4 | MIT OR Apache-2.0 | 5, 4 |
| orbclient | 0.3.55 | MIT | 123 |
| ordered-stream | 0.2.0 | MIT OR Apache-2.0 | 5, 4 |
| owned_ttf_parser | 0.25.1 | Apache-2.0 | 1 |
| parking | 2.2.1 | Apache-2.0 OR MIT | 5, 4, 124 |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 | 5, 101 |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 | 5, 101 |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | 5, 91 |
| pin-project-lite | 0.2.17 | Apache-2.0 OR MIT | 1, 4 |
| piper | 0.2.4 | MIT OR Apache-2.0 | 5, 4 |
| pkg-config | 0.3.34 | MIT OR Apache-2.0 | 5, 33 |
| png | 0.17.16 | MIT OR Apache-2.0 | 5, 125 |
| png | 0.18.1 | MIT OR Apache-2.0 | 5, 125 |
| polling | 3.11.0 | Apache-2.0 OR MIT | 5, 4 |
| pollster | 0.3.0 | Apache-2.0/MIT | 5, 126 |
| potential_utf | 0.1.6 | Unicode-3.0 | 90 |
| ppv-lite86 | 0.2.21 | MIT OR Apache-2.0 | 127, 128 |
| proc-macro-crate | 3.5.0 | MIT OR Apache-2.0 | 3, 4 |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | 9, 4 |
| pxfm | 0.1.30 | BSD-3-Clause OR Apache-2.0 | 109, 110 |
| quick-error | 2.0.1 | MIT/Apache-2.0 | 43, 129 |
| quick-xml | 0.38.4 | MIT | 130 |
| quote | 1.0.47 | MIT OR Apache-2.0 | 9, 4 |
| r-efi | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | 34 |
| r-efi | 6.0.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | 34 |
| rand | 0.8.8 | MIT OR Apache-2.0 | 131, 132 |
| rand_chacha | 0.3.1 | MIT OR Apache-2.0 | 78, 132 |
| rand_core | 0.6.4 | MIT OR Apache-2.0 | 133, 132 |
| raw-window-handle | 0.5.2 | MIT OR Apache-2.0 OR Zlib | 1, 134, 135 |
| raw-window-handle | 0.6.2 | MIT OR Apache-2.0 OR Zlib | 1, 134, 135 |
| redox_syscall | 0.3.5 | MIT | 136 |
| redox_syscall | 0.5.18 | MIT | 136 |
| redox_syscall | 0.7.0 | MIT | 136 |
| rfd | 0.14.1 | MIT | 137 |
| rustix | 0.38.44 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 5, 99, 4 |
| rustix | 1.1.4 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 5, 99, 4 |
| rustversion | 1.0.23 | MIT OR Apache-2.0 | 9, 4 |
| same-file | 1.0.6 | Unlicense/MIT | 28, 138 |
| scoped-tls | 1.0.1 | MIT/Apache-2.0 | 5, 33 |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 | 5, 139 |
| serde | 1.0.229 | MIT OR Apache-2.0 | 9, 4 |
| serde_core | 1.0.229 | MIT OR Apache-2.0 | 9, 4 |
| serde_derive | 1.0.229 | MIT OR Apache-2.0 | 9, 4 |
| serde_repr | 0.1.21 | MIT OR Apache-2.0 | 9, 4 |
| sha1 | 0.10.7 | MIT OR Apache-2.0 | 20, 140 |
| shlex | 2.0.1 | MIT OR Apache-2.0 | 141, 142 |
| signal-hook-registry | 1.4.8 | MIT OR Apache-2.0 | 5, 143 |
| simd-adler32 | 0.3.10 | MIT | 144 |
| slab | 0.4.12 | MIT | 145 |
| slotmap | 1.1.1 | Zlib | 146 |
| smallvec | 1.16.3 | MIT OR Apache-2.0 | 5, 147 |
| smithay-client-toolkit | 0.18.1 | MIT | 31 |
| smithay-client-toolkit | 0.20.0 | MIT | 31 |
| smithay-clipboard | 0.7.3 | MIT | 148 |
| smol_str | 0.2.2 | MIT OR Apache-2.0 | 5, 4 |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 | 5, 149 |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 | 11, 150 |
| syn | 2.0.119 | MIT OR Apache-2.0 | 9, 4 |
| syn | 3.0.9 | MIT OR Apache-2.0 | 9, 4 |
| synstructure | 0.14.0 | MIT | 151 |
| tempfile | 3.27.0 | MIT OR Apache-2.0 | 5, 152 |
| thiserror | 1.0.69 | MIT OR Apache-2.0 | 9, 4 |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | 9, 4 |
| thiserror-impl | 1.0.69 | MIT OR Apache-2.0 | 9, 4 |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 | 9, 4 |
| tiff | 0.11.3 | MIT | 153 |
| tinystr | 0.8.4 | Unicode-3.0 | 90 |
| toml_datetime | 1.1.2+spec-1.1.0 | MIT OR Apache-2.0 | 154, 155 |
| toml_edit | 0.25.13+spec-1.1.0 | MIT OR Apache-2.0 | 43, 155 |
| toml_parser | 1.1.5+spec-1.1.0 | MIT OR Apache-2.0 | 154, 155 |
| tracing | 0.1.44 | MIT | 156 |
| tracing-attributes | 0.1.31 | MIT | 156 |
| tracing-core | 0.1.36 | MIT | 156 |
| ttf-parser | 0.25.1 | MIT OR Apache-2.0 | 5, 157 |
| typed-path | 0.12.3 | MIT OR Apache-2.0 | 9, 4 |
| typenum | 1.20.1 | MIT OR Apache-2.0 | 158, 159, 160 |
| uds_windows | 1.1.0 | MIT | 161 |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | 9, 4, 162 |
| unicode-segmentation | 1.13.3 | MIT OR Apache-2.0 | 5, 163 |
| url | 2.5.8 | MIT OR Apache-2.0 | 5, 91 |
| urlencoding | 2.1.3 | MIT | 164 |
| utf8_iter | 1.0.4 | Apache-2.0 OR MIT | 11, 58 |
| version_check | 0.9.5 | MIT/Apache-2.0 | 5, 165 |
| walkdir | 2.5.0 | Unlicense/MIT | 28, 29 |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 5, 99, 4 |
| wasip2 | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 5, 99, 4 |
| wasm-bindgen | 0.2.127 | MIT OR Apache-2.0 | 5, 33 |
| wasm-bindgen-futures | 0.4.77 | MIT OR Apache-2.0 | 5, 33 |
| wasm-bindgen-macro | 0.2.127 | MIT OR Apache-2.0 | 5, 33 |
| wasm-bindgen-macro-support | 0.2.127 | MIT OR Apache-2.0 | 5, 33 |
| wasm-bindgen-shared | 0.2.127 | MIT OR Apache-2.0 | 5, 33 |
| wayland-backend | 0.3.12 | MIT | 166 |
| wayland-client | 0.31.12 | MIT | 166 |
| wayland-csd-frame | 0.3.0 | MIT | 49 |
| wayland-cursor | 0.31.12 | MIT | 166 |
| wayland-protocols | 0.31.2 | MIT | 166 |
| wayland-protocols | 0.32.10 | MIT | 166 |
| wayland-protocols-experimental | 20250721.0.1 | MIT | 166 |
| wayland-protocols-misc | 0.3.10 | MIT | 166 |
| wayland-protocols-plasma | 0.2.0 | MIT | 167 |
| wayland-protocols-wlr | 0.2.0 | MIT | 168 |
| wayland-protocols-wlr | 0.3.10 | MIT | 166 |
| wayland-scanner | 0.31.8 | MIT | 166 |
| wayland-sys | 0.31.8 | MIT | 166 |
| web-sys | 0.3.104 | MIT OR Apache-2.0 | 5, 33 |
| web-time | 0.2.4 | MIT OR Apache-2.0 | 169, 170 |
| webbrowser | 0.8.15 | MIT OR Apache-2.0 | 171, 172 |
| weezl | 0.1.12 | MIT OR Apache-2.0 | 5, 173 |
| winapi | 0.3.9 | MIT/Apache-2.0 | 43, 174 |
| winapi-i686-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | 34 |
| winapi-util | 0.1.11 | Unlicense OR MIT | 28, 138 |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | 34 |
| windows-link | 0.2.1 | MIT OR Apache-2.0 | 175, 176 |
| windows-sys | 0.45.0 | MIT OR Apache-2.0 | 175, 176 |
| windows-sys | 0.48.0 | MIT OR Apache-2.0 | 175, 176 |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 | 175, 176 |
| windows-sys | 0.59.0 | MIT OR Apache-2.0 | 175, 176 |
| windows-sys | 0.60.2 | MIT OR Apache-2.0 | 175, 176 |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 | 175, 176 |
| windows-targets | 0.42.2 | MIT OR Apache-2.0 | 175, 176 |
| windows-targets | 0.48.5 | MIT OR Apache-2.0 | 175, 176 |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows-targets | 0.53.5 | MIT OR Apache-2.0 | 175, 176 |
| windows_aarch64_gnullvm | 0.42.2 | MIT OR Apache-2.0 | 175, 176 |
| windows_aarch64_gnullvm | 0.48.5 | MIT OR Apache-2.0 | 175, 176 |
| windows_aarch64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows_aarch64_gnullvm | 0.53.1 | MIT OR Apache-2.0 | 175, 176 |
| windows_aarch64_msvc | 0.42.2 | MIT OR Apache-2.0 | 175, 176 |
| windows_aarch64_msvc | 0.48.5 | MIT OR Apache-2.0 | 175, 176 |
| windows_aarch64_msvc | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows_aarch64_msvc | 0.53.1 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_gnu | 0.42.2 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_gnu | 0.48.5 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_gnu | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_gnu | 0.53.1 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_gnullvm | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_gnullvm | 0.53.1 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_msvc | 0.42.2 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_msvc | 0.48.5 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_msvc | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows_i686_msvc | 0.53.1 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_gnu | 0.42.2 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_gnu | 0.48.5 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_gnu | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_gnu | 0.53.1 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_gnullvm | 0.42.2 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_gnullvm | 0.48.5 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_gnullvm | 0.53.1 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_msvc | 0.42.2 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_msvc | 0.48.5 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 | 175, 176 |
| windows_x86_64_msvc | 0.53.1 | MIT OR Apache-2.0 | 175, 176 |
| winit | 0.29.15 | Apache-2.0 | 43 |
| winnow | 1.0.4 | MIT | 177 |
| wit-bindgen | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 5, 99, 4 |
| writeable | 0.6.4 | Unicode-3.0 | 90 |
| x11-dl | 2.21.0 | MIT | 4 |
| x11rb | 0.13.2 | MIT OR Apache-2.0 | 11, 178 |
| x11rb-protocol | 0.13.2 | MIT OR Apache-2.0 | 11, 178 |
| xcursor | 0.3.10 | MIT | 179 |
| xdg-home | 1.3.0 | MIT | 4 |
| xkbcommon-dl | 0.4.2 | MIT | 180 |
| xkeysym | 0.2.1 | MIT OR Apache-2.0 OR Zlib | 181, 182, 183 |
| xml-rs | 0.8.28 | MIT | 184 |
| yoke | 0.8.3 | Unicode-3.0 | 90 |
| yoke-derive | 0.8.4 | Unicode-3.0 | 90 |
| zbus | 4.4.0 | MIT | 185 |
| zbus_macros | 4.4.0 | MIT | 185 |
| zbus_names | 3.0.0 | MIT | 4 |
| zerocopy | 0.8.62 | BSD-2-Clause OR Apache-2.0 OR MIT | 186, 187, 188 |
| zerocopy-derive | 0.8.62 | BSD-2-Clause OR Apache-2.0 OR MIT | 186, 187, 188 |
| zerofrom | 0.1.8 | Unicode-3.0 | 90 |
| zerofrom-derive | 0.1.8 | Unicode-3.0 | 90 |
| zerotrie | 0.2.5 | Unicode-3.0 | 90 |
| zerovec | 0.11.8 | Unicode-3.0 | 90 |
| zerovec-derive | 0.11.6 | Unicode-3.0 | 90 |
| zip | 7.2.0 | MIT | 189 |
| zlib-rs | 0.6.8 | Zlib | 190 |
| zune-core | 0.5.3 | MIT OR Apache-2.0 OR Zlib | 11, 191, 192 |
| zune-jpeg | 0.5.15 | MIT OR Apache-2.0 OR Zlib | 11, 191, 192 |
| zvariant | 4.2.0 | MIT | 185 |
| zvariant_derive | 4.2.0 | MIT | 185 |
| zvariant_utils | 2.1.0 | MIT | 4 |
