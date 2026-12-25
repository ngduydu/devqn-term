# Third-party software

DevQN Term is built with these libraries. Each keeps its own license; the source is available from npm and crates.io.

## Interface

- @codemirror/language: MIT
- @codemirror/language-data: MIT
- @codemirror/merge: MIT
- @codemirror/state: MIT
- @codemirror/theme-one-dark: MIT
- @codemirror/view: MIT
- @novnc/novnc: MPL-2.0
- @tauri-apps/api: Apache-2.0 OR MIT
- @tauri-apps/plugin-clipboard-manager: MIT OR Apache-2.0
- @tauri-apps/plugin-dialog: MIT OR Apache-2.0
- @tauri-apps/plugin-opener: MIT OR Apache-2.0
- @xterm/addon-fit: MIT
- @xterm/addon-search: MIT
- @xterm/addon-web-links: MIT
- @xterm/addon-webgl: MIT
- @xterm/xterm: MIT
- codemirror: MIT
- svelte: MIT

noVNC is used unmodified under MPL-2.0: https://github.com/novnc/noVNC

## Backend

**(Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0) AND (Apache-2.0 OR ISC) AND Apache-2.0 AND BSD-3-Clause AND ISC AND MIT**: aws-lc-sys

**(Apache-2.0 OR ISC) AND ISC**: aws-lc-rs

**(Apache-2.0 OR MIT) AND Unicode-3.0**: unicode-ident

**0BSD OR Apache-2.0 OR MIT**: adler2

**Apache-2.0**: cryptoki, cryptoki-sys, flagset, gethostname, pageant, russh, russh-cryptovec, russh-sftp, russh-util, sync_wrapper, tao

**Apache-2.0 AND ISC**: ring

**Apache-2.0 AND MIT**: dpi

**Apache-2.0 OR Apache-2.0 WITH LLVM-exception OR MIT**: linux-raw-sys, rustix, wasi, wasip2, wit-bindgen

**Apache-2.0 OR BSD-1-Clause OR MIT**: fiat-crypto

**Apache-2.0 OR BSD-2-Clause**: serial2

**Apache-2.0 OR BSD-2-Clause OR MIT**: mach2, zerocopy, zerocopy-derive

**Apache-2.0 OR BSD-3-Clause**: moxcms, pxfm, yuv

**Apache-2.0 OR BSD-3-Clause OR MIT**: num_enum, num_enum_derive

**Apache-2.0 OR CC0-1.0 OR MIT-0**: dunce

**Apache-2.0 OR ISC OR MIT**: hyper-rustls, rustls, rustls-native-certs

**Apache-2.0 OR LGPL-2.1-or-later OR MIT**: r-efi

**Apache-2.0 OR MIT**: aead, aes, aes-gcm, aes-kw, android_system_properties, anyhow, arboard, argon2, asn1-rs, asn1-rs-derive, asn1-rs-impl, async-broadcast, async-channel, async-executor, async-io, async-lock, async-process, async-recursion, async-signal, async-task, async-trait, atomic-polyfill, atomic-waker, autocfg, base16ct, base64, base64ct, bcrypt-pbkdf, bit-set, bit-vec, bit_field, bitflags, blake2, block-buffer, block-padding, blocking, blowfish, bumpalo, camino, cargo-platform, cargo_toml, cbc, cc, cesu8, cfg-expr, cfg-if, chacha20, cipher, cmake, cmov, concurrent-queue, const-oid, cookie, core-foundation, core-foundation-sys, core-graphics, core-graphics-types, cpubits, cpufeatures, crc32fast, critical-section, crossbeam-channel, crossbeam-utils, crypto-bigint, crypto-common, crypto-mac, crypto-primes, ctor, ctr, ctutils, curve25519-dalek-derive, dbus, dbus-secret-service, delegate, der, der-parser, der_derive, deranged, des, digest, dirs, dirs-sys, displaydoc, downcast-rs, dtoa, dyn-clone, ecdsa, ed25519, either, elliptic-curve, embed_plist, enum_dispatch, enumflags2, enumflags2_derive, equivalent, erased-serde, errno, event-listener, event-listener-strategy, fastrand, fdeflate, ff, field-offset, find-msvc-tools, fixedbitset, flate2, fnv, foreign-types, foreign-types-macros, foreign-types-shared, form_urlencoded, futures, futures-channel, futures-core, futures-executor, futures-io, futures-lite, futures-macro, futures-sink, futures-task, futures-util, getrandom, ghash, glob, gloo-timers, group, half, hash32, hashbrown, heapless, heck, hermit-abi, hex, hex-literal, hkdf, hmac, html5ever, http, httparse, hybrid-array, ident_case, idna, idna_adapter, image, indexmap, inout, io-kit-sys, ipnet, ironrdp, ironrdp-async, ironrdp-bulk, ironrdp-cfg, ironrdp-client, ironrdp-cliprdr, ironrdp-cliprdr-format, ironrdp-cliprdr-native, ironrdp-connector, ironrdp-core, ironrdp-displaycontrol, ironrdp-dvc, ironrdp-echo, ironrdp-egfx, ironrdp-egfx-native, ironrdp-error, ironrdp-graphics, ironrdp-input, ironrdp-mstsgu, ironrdp-pdu, ironrdp-propertyset, ironrdp-rail, ironrdp-rdcleanpath, ironrdp-rdpei, ironrdp-rdpemsc, ironrdp-rdpsec, ironrdp-session, ironrdp-str, ironrdp-svc, ironrdp-tls, ironrdp-tokio, iso7816, itoa, jni, jni-macros, jni-sys, jni-sys-macros, jobserver, js-sys, json-patch, jsonptr, keccak, kem, keyboard-types, keyring, lazy_static, libappindicator, libappindicator-sys, libc, libdbus-sys, libz-sys, link-section, lock_api, log, markup5ever, md-5, md4, md5, mime, minimal-lexical, ml-dsa, ml-kem, module-lattice, muda, ndk, ndk-context, ndk-sys, num, num-bigint, num-complex, num-conv, num-derive, num-integer, num-iter, num-rational, num-traits, oid, once_cell, openssl-probe, ordered-stream, p256, p384, p521, parking, parking_lot, parking_lot_core, password-hash, pbkdf2, pem-rfc7468, percent-encoding, petgraph, phc, picky, picky-asn1, picky-asn1-der, picky-asn1-x509, picky-krb, pin-project, pin-project-internal, pin-project-lite, pin-utils, piper, pkcs1, pkcs5, pkcs8, pkg-config, png, polling, poly1305, polyval, portable-atomic, portable-atomic-util, powerfmt, ppv-lite86, primefield, primeorder, proc-macro-crate, proc-macro2, quick-error, quinn, quinn-proto, quinn-udp, quote, rand, rand_chacha, rand_core, rand_pcg, rc2, rc4, regex, regex-automata, regex-syntax, reqwest, rfc6979, roxmltree, rsa, rustc-hash, rustc_version, rusticata-macros, rustls-pki-types, rustls-platform-verifier, rustls-platform-verifier-android, rustversion, salsa20, scopeguard, scrypt, sec1, secrecy, secret-service, security-framework, security-framework-sys, semver, serde, serde-untagged, serde_bytes, serde_core, serde_derive, serde_derive_internals, serde_json, serde_repr, serde_spanned, serde_with, serde_with_macros, serdect, serialize-to-javascript, serialize-to-javascript-impl, servo_arc, sha1, sha2, sha3, shake, shared_library, shell-words, shlex, signal-hook-registry, signature, simd_cesu8, simdutf8, siphasher, smallvec, socket2, spki, sponge-cursor, ssh-cipher, ssh-derive, ssh-encoding, ssh-key, sspi, stable_deref_trait, static_assertions, string_cache, string_cache_codegen, suppaftp, swift-rs, syn, system-configuration, system-configuration-sys, system-deps, tao-macros, tauri, tauri-build, tauri-codegen, tauri-macros, tauri-plugin, tauri-plugin-clipboard-manager, tauri-plugin-dialog, tauri-plugin-fs, tauri-plugin-opener, tauri-runtime, tauri-runtime-wry, tauri-utils, tempfile, tendril, thiserror, thiserror-impl, time, time-core, time-macros, tls_codec, tls_codec_derive, tokio-rustls, toml, toml_datetime, toml_edit, toml_parser, toml_writer, tray-icon, tungstenite, typeid, typenum, unicode-segmentation, universal-hash, url, utf8_iter, utf_types, uuid, uuid-rng-internal, vcpkg, version_check, wasm-bindgen, wasm-bindgen-futures, wasm-bindgen-macro, wasm-bindgen-macro-support, wasm-bindgen-shared, wasm-streams, web-sys, web-time, web_atoms, weezl, widestring, winapi, winapi-i686-pc-windows-gnu, winapi-x86_64-pc-windows-gnu, window-vibrancy, windows, windows-collections, windows-core, windows-future, windows-implement, windows-interface, windows-link, windows-numerics, windows-registry, windows-result, windows-strings, windows-sys, windows-targets, windows-threading, windows-version, windows_aarch64_gnullvm, windows_aarch64_msvc, windows_i686_gnu, windows_i686_gnullvm, windows_i686_msvc, windows_x86_64_gnu, windows_x86_64_gnullvm, windows_x86_64_msvc, winscard, wl-clipboard-rs, wnaf, wry, x11rb, x11rb-protocol, x509-cert, zeroize, zeroize_derive

**Apache-2.0 OR MIT OR Zlib**: bytemuck, dispatch2, lru-slab, miniz_oxide, objc2-app-kit, objc2-cloud-kit, objc2-core-data, objc2-core-foundation, objc2-core-graphics, objc2-core-image, objc2-core-location, objc2-core-text, objc2-exception-helper, objc2-io-surface, objc2-quartz-core, objc2-ui-kit, objc2-uniform-type-identifiers, objc2-user-notifications, objc2-web-kit, raw-window-handle, safe_arch, static_vcruntime, tinyvec, wide, zune-core, zune-jpeg

**Apache-2.0 WITH LLVM-exception**: target-lexicon

**BSD-3-Clause**: alloc-no-stdlib, alloc-stdlib, curve25519-dalek, ed25519-dalek, subtle, x25519-dalek

**BSD-3-Clause AND MIT**: brotli

**BSD-3-Clause OR MIT**: brotli-decompressor

**BSL-1.0**: clipboard-win, error-code

**CDLA-Permissive-2.0**: webpki-root-certs

**GPL-3.0 OR MIT**: unescaper

**ISC**: iso7816-tlv, libloading, rustls-webpki, untrusted

**MIT**: async-dnssd, atk, atk-sys, bitvec, block2, bytes, cairo-rs, cairo-sys-rs, cargo_metadata, cfb, cfg_aliases, combine, crunchy, darling, darling_core, darling_macro, dashmap, data-encoding, derive_more, derive_more-impl, dlopen2, dlopen2_derive, dom_query, embed-resource, endi, fax, filedescriptor, funty, gdk, gdk-pixbuf, gdk-pixbuf-sys, gdk-sys, gdkwayland-sys, gdkx11, gdkx11-sys, generic-array, gio, gio-sys, glib, glib-macros, glib-sys, gobject-sys, gtk, gtk-sys, gtk3-macros, h2, http-body, http-body-util, hyper, hyper-util, ico, infer, is-docker, is-wsl, javascriptcore-rs, javascriptcore-rs-sys, lazy-regex, lazy-regex-proc_macros, libredox, memoffset, mio, new_debug_unreachable, nix, nom, objc-sys, objc2, objc2-app-kit, objc2-core-data, objc2-core-image, objc2-encode, objc2-foundation, objc2-metal, objc2-quartz-core, open, os_pipe, pango, pango-sys, phf, phf_codegen, phf_generator, phf_macros, phf_shared, plist, portable-pty, precomputed-hash, quick-xml, radium, redox_syscall, redox_users, rfd, schannel, schemars, schemars_derive, simd-adler32, slab, soup3, soup3-sys, spin, strsim, synstructure, tap, tauri-winres, tiff, tokio, tokio-macros, tokio-socks, tokio-tungstenite, tokio-util, tower, tower-http, tower-layer, tower-service, tracing, tracing-attributes, tracing-core, trash, tree_magic_mini, try-lock, uds_windows, urlencoding, urlpattern, version-compare, vswhom, vswhom-sys, want, wayland-backend, wayland-client, wayland-protocols, wayland-protocols-wlr, wayland-scanner, wayland-sys, webkit2gtk, webkit2gtk-sys, webview2-com, webview2-com-macros, webview2-com-sys, winnow, winreg, wyz, x11, x11-dl, xdg-home, zbus, zbus_macros, zbus_names, zcheapstr, zmij, zvariant, zvariant_derive, zvariant_utils

**MIT OR Unlicense**: aho-corasick, byteorder, byteorder-lite, jiff, jiff-core, jiff-static, jiff-tzdb, jiff-tzdb-platform, memchr, same-file, walkdir, winapi-util

**MPL-2.0**: cssparser, cssparser-macros, dtoa-short, option-ext, selectors, serialport

**Unicode-3.0**: icu_collections, icu_locale_core, icu_normalizer, icu_normalizer_data, icu_properties, icu_properties_data, icu_provider, litemap, potential_utf, tinystr, writeable, yoke, yoke-derive, zerofrom, zerofrom-derive, zerotrie, zerovec, zerovec-derive

**Unlicense**: portpicker

**Zlib**: foldhash, zlib-rs

## Sound in remote desktops

alsa, alsa-sys, coreaudio-rs, cpal, dasp_sample, ironrdp-rdpeai, ironrdp-rdpev, ironrdp-rdpsnd, ironrdp-rdpsnd-native, num-derive, opus2, ringbuf and objc2 audio crates: MIT, Apache-2.0 or both. libopus_sys: MIT; it contains the Opus codec, BSD-3-Clause.
