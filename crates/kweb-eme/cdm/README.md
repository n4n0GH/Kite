# The Content Decryption Module interface

`content_decryption_module.h` and `content_decryption_module_export.h` are Chromium's interface
between a browser and a Content Decryption Module (Widevine's `libwidevinecdm.so`), from
<https://chromium.googlesource.com/chromium/cdm> at d6c4e1ea4c8fc3dcd98ac3ab5a981f63067223a4
(2026-07-07), unchanged; their licence is Chromium's (`LICENSE`, BSD). `host.cpp` is kweb's
host of a CDM through it (version 10, as the Widevine CDM has it), each call of the CDM's
handed to Rust (`src/widevine.rs`).
