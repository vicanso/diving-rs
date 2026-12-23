# Changelog

All notable changes to this project will be documented in this file.

## [v0.15.1](https://github.com/vicanso/diving-rs/compare/v0.15.0...v0.15.1) (2026-12-23)

### Bug Fixes

- **ui**: point desktop self-updater at vicanso/diving-rs releases ([e61cdb4](https://github.com/vicanso/diving-rs/commit/e61cdb440bbdf4dd9693b35d901417062a50dec6))

### CI & Build

- **nightly**: stagger daily schedule to off-peak 06:37 UTC ([2912a7a](https://github.com/vicanso/diving-rs/commit/2912a7a9a97fd950f05e9c297d3d5ee3ca7dfe3c))

**Full Changelog**: https://github.com/vicanso/diving-rs/compare/v0.15.0...v0.15.1

## [v0.15.0](https://github.com/vicanso/diving-rs/compare/v0.14.0...v0.15.0) (2026-12-22)

### Features

- **ui**: adopt nsh_base TextView for Markdown rendering in file preview ([89a9784](https://github.com/vicanso/diving-rs/commit/89a9784d4b999204d67c9a9338facb5ccc4c61e0))
- **ui**: adopt nsh_base NumberInput for arbitrary base-layer skip count in diff ([4172bc5](https://github.com/vicanso/diving-rs/commit/4172bc5bc0b9640a217aaacb385ecaa4c2a0c4bf))
- **ui,model**: add syntax-highlighted Dockerfile diff panel in image diff workspace ([ede04e1](https://github.com/vicanso/diving-rs/commit/ede04e14e3e2eb54e6f957af5d7e5bf154f918a3))
- **ui**: wire native macOS and Windows popup backdrops on menus, popovers, and selects ([855c310](https://github.com/vicanso/diving-rs/commit/855c31091acafc6280bbfba02b5968f7b0606897))

### Performance

- optimize memory layout, tree merge, diff overlay, and upgrade rustls/tokio ([f9e4aaf](https://github.com/vicanso/diving-rs/commit/f9e4aaf926e39aedb13cff7cec2e33bd01210f07))

### Refactoring

- **ui**: adopt nsh_base DataTable across tabular views ([137b7bc](https://github.com/vicanso/diving-rs/commit/137b7bc60c09c8c72a8b4858d1774510b69c2b8c))
- **ui**: simplify menu trigger tooltip suppression with NSH 0.10.1 disabled reset ([b59872a](https://github.com/vicanso/diving-rs/commit/b59872ad3df569f1272f42375ad6ddc6a90c3db1))
- **ui**: replace static scroll linear masks with NSH 0.10.1 FadingEdge ([f67285c](https://github.com/vicanso/diving-rs/commit/f67285cbeef0c9a306d359670d7d79c0c6fd1218))

### Chores & Tests

- **deps**: upgrade NSH to 0.10.1, replace chrono with jiff, and update dependencies ([a82f5c3](https://github.com/vicanso/diving-rs/commit/a82f5c341918b7c5138dc8536b2a0c0dff654f56))

**Full Changelog**: https://github.com/vicanso/diving-rs/compare/v0.14.0...v0.15.0

## [v0.14.0](https://github.com/vicanso/diving-rs/compare/v0.13.0...v0.14.0) (2026-12-12)

### Features

- **ui,app**: refine UI with Apple Design materials and motion, and upgrade NSH to 0.9.0 ([2c2cab9](https://github.com/vicanso/diving-rs/commit/2c2cab9b6973b0a56d96728e0d2f84baa21cd7a2))
- **ui,app**: upgrade NSH to 0.8.1, adopt built-in components, and update dependencies ([d4c937a](https://github.com/vicanso/diving-rs/commit/d4c937ab30f864f3a01613b67cc7e0d420e00a49))
- **tui**: replace ratatui TUI with shared NSH diving-ui ([2e5b974](https://github.com/vicanso/diving-rs/commit/2e5b9749aae26383a418f89b79e93671bccad80c))
- **web,app,model**: unify Web UI onto NSH wasm32 and retire React SPA ([e81ca01](https://github.com/vicanso/diving-rs/commit/e81ca01873c0fd45ae6b5c89bed83a1bb9957445))

### Bug Fixes

- **ui**: tighten command inspector max height and scroll bounds ([acbcc1f](https://github.com/vicanso/diving-rs/commit/acbcc1f5a8ecceb7e386abb68acd04f8e0d6c5a5))
- **ui**: restrict is_writable_bundle_dest to macOS ([5ee6abf](https://github.com/vicanso/diving-rs/commit/5ee6abf744dbeb208645356889f53f22c89a24ee))
- **ui**: import std::thread under cfg(test) in updater ([29eb1dd](https://github.com/vicanso/diving-rs/commit/29eb1ddfe98b23e8c4555c97b5945d63f46290ce))
- **app**: bound command inspector, metric ribbon, and modal scroll heights ([2801cfc](https://github.com/vicanso/diving-rs/commit/2801cfcb8d66ad20c75b1c778f9927feeefa6a4d))
- **app**: gate desktop platform crates behind standalone-bin feature ([ef2cc32](https://github.com/vicanso/diving-rs/commit/ef2cc321a121720116cb09fa832d017722529b0f))

### Performance

- **core,model,ui,web**: add binary layer/analysis caches, single-pass scanning, and hot-path optimizations ([2107090](https://github.com/vicanso/diving-rs/commit/210709007dd5266bea70b8b9d71782dbc8bebef2))

### Chores & Tests

- **deps,docs,cli**: update serde to 1.0.230 and clean up pre-release lint and doc warnings ([049e372](https://github.com/vicanso/diving-rs/commit/049e372331ce3a429b1056c5e5e911dcebfd5647))
- **deps**: update blake3, brotli-decompressor, clap, lru, rmcp, and zstd ([854bdb6](https://github.com/vicanso/diving-rs/commit/854bdb69fac88a1639d4c8165156b3811f6ad54b))

**Full Changelog**: https://github.com/vicanso/diving-rs/compare/v0.13.0...v0.14.0

## [v0.13.0](https://github.com/vicanso/diving-rs/compare/v0.12.3...v0.13.0) (2026-11-29)

### Features

- **core,app**: add runtime install ordering, column sorting, and image deletion in local picker ([ebd1f26](https://github.com/vicanso/diving-rs/commit/ebd1f262034491ce55d294d83786b818df08e993))
- **core,app,web**: add Apple container CLI local image runtime support ([b089fb1](https://github.com/vicanso/diving-rs/commit/b089fb1e5430b40d151dc730ce7a8ad3e543890e))
- **core,app,web**: auto-format minified JS/CSS/markup with raw data toggle ([cd4652f](https://github.com/vicanso/diving-rs/commit/cd4652fdffb29fdd7a747c75beb0e01dd75efa3c))
- **core,app,web**: add rich file previews for images, archives, binaries, and media ([8da60e9](https://github.com/vicanso/diving-rs/commit/8da60e93f72b47916ff7354689060e7b75840430))
- **app,web,cli**: default layers to reverse order and select upper layer ([b60d3e1](https://github.com/vicanso/diving-rs/commit/b60d3e147f536fc627fd67077b90914faba106f3))
- **core,app,web**: add per-domain private registry auth, headers, and desktop UI ([1f4653b](https://github.com/vicanso/diving-rs/commit/1f4653bd0e382d21e2cd75292567d2397c595d20))
- **app**: add semantic file-type icons and theme tokens ([3426c17](https://github.com/vicanso/diving-rs/commit/3426c174b0a112d73d9fba26bf028edc7cf777a2))
- **app,web,core**: enable wrap by default and auto-format shell/Dockerfile commands ([c432dd0](https://github.com/vicanso/diving-rs/commit/c432dd0acaca2d1fdf1c6b85595ab8ae4aca29f0))
- **app,core,web**: add desktop auto-updater and resolve pre-release QA findings ([797b4c0](https://github.com/vicanso/diving-rs/commit/797b4c0e7263a3fbec07442bf4260963e3617eb1))
- **diff**: add multi-arch diff with base-layer skipping and parity checks ([194734c](https://github.com/vicanso/diving-rs/commit/194734c1deea3888f481d3ed95d7e16e4fbc75e3))
- complete Phase 3 core perf/content-secrets/rules and desktop drag-drop/provenance/what-if ([c19620a](https://github.com/vicanso/diving-rs/commit/c19620af01c3b0a07d8ce994673d8419467693ba))
- complete Phase 2 desktop performance, keyboard nav, and feature parity ([d57c4c1](https://github.com/vicanso/diving-rs/commit/d57c4c1e8b47de85ad74995296d9c8eb9bcf2a12))
- complete Phase 1 desktop stability, web SSRF/auth hardening, and TUI safety fixes ([c61fa76](https://github.com/vicanso/diving-rs/commit/c61fa7665df21e47b7f903b3486bb113384071b7))
- **app**: redesign Diving Desktop v2 UI, HIG Dock icon, and wider Layers pane ([00e02e1](https://github.com/vicanso/diving-rs/commit/00e02e1d07e37b8a49b79ebef0a06d98300179f1))
- **app**: add native Diving Desktop app built with NSH 0.6.1 ([726bf70](https://github.com/vicanso/diving-rs/commit/726bf70b552a08e7a0986fd927ab00744d70be93))
- add registry push webhook and multi-channel notifications ([5763d8f](https://github.com/vicanso/diving-rs/commit/5763d8f066af72b674006cf202e275ee7ff40bc2))

### UI & UX

- **app**: streamline inspector KPI strip, file tree toolbar, and metadata layers ([52a3357](https://github.com/vicanso/diving-rs/commit/52a3357b2808b5f5c5c9eadd471144bac049b948))
- **app**: fix Light-theme treemap/header layout and refresh desktop showcase screenshots ([787b3fd](https://github.com/vicanso/diving-rs/commit/787b3fd4be458d42ce887dc8e3d3b8bf025e11dc))

### Bug Fixes

- **app**: show full repository tooltip on hover when truncated in local picker ([6f585a8](https://github.com/vicanso/diving-rs/commit/6f585a8cf68a78779acd97319c019d6df3cbd323))
- **app**: fix more actions menu click target and disposed signal crashes ([ece903c](https://github.com/vicanso/diving-rs/commit/ece903cff5b7fadd212f35734e8ebe4dd3494c49))
- **app,core**: polish desktop defaults, diff, contrast, and release packaging ([5a271ca](https://github.com/vicanso/diving-rs/commit/5a271cae038dbe96d74a2ea2463c7c8369f5f82e))
- **app/ui**: dismiss menu trigger tooltip when menu opens ([5932a56](https://github.com/vicanso/diving-rs/commit/5932a565240ed5583a7acb64d64a4dee86cea315))
- **app/inspector**: guard file_tree debounce timer and strip markdown in findings hints ([ca2a9bf](https://github.com/vicanso/diving-rs/commit/ca2a9bf4797e89a242759defec8a36570b7cc722))
- **app/i18n**: localize docker/podman daemon CLI errors without raw backticks ([02e3105](https://github.com/vicanso/diving-rs/commit/02e31056b2080e0ccf53c73c4253fe871e474d60))
- **app/inspector**: fix copy timer SIGABRT, virtual_list, filters, treemap, and i18n ([9bd4407](https://github.com/vicanso/diving-rs/commit/9bd4407022a1fcce12ba19aacde22cf31773c852))
- **app/shell**: fix diff, local picker, sidebar, title bar, and palette issues ([d5d1f66](https://github.com/vicanso/diving-rs/commit/d5d1f66d27f2c3c923db427bf5c4b9b8d41d98bb))
- **app/core**: resolve state, shortcuts, i18n, windows path, and release workflow issues ([8c2043f](https://github.com/vicanso/diving-rs/commit/8c2043f30159eb24872e4931d4b040539419190b))
- **app/ui**: resolve theme contrast, menu trigger, controls, and polish issues ([6a267d2](https://github.com/vicanso/diving-rs/commit/6a267d2991ba305a865baedb272d5016ae4c7328))
- resolve standalone cargo check failures for diving-core and diving-app ([7c2fd7b](https://github.com/vicanso/diving-rs/commit/7c2fd7b1a9934dc410c1440567f32743b2096a79))
- **app**: resolve 6 visual, whiteout preview, and live i18n QA defects ([5c40d19](https://github.com/vicanso/diving-rs/commit/5c40d19d9235cdb9742d5d4a0e18d8be5bd230f1))

### Refactoring

- split into workspace for lib, cli bin, and docker web ([fd2be2c](https://github.com/vicanso/diving-rs/commit/fd2be2cccc9ae54a923a04d25f2c9ea7ba94b5f7))

### Documentation

- embed Diving Desktop demo video in READMEs ([e7c0cef](https://github.com/vicanso/diving-rs/commit/e7c0cef2d253888f52609af38207282706827ae5))
- rewrite READMEs for Diving Desktop GUI-first tour and v0.12.3 features ([2393209](https://github.com/vicanso/diving-rs/commit/2393209a27224f6b3db00aad919230b93574ca5f))

### CI & Build

- **nightly**: add make nightly tag trigger and honor DIVING_APP_VERSION in updater ([346896c](https://github.com/vicanso/diving-rs/commit/346896c7f62bd761e21ae321a5d9100b25b729c2))
- **app**: enable release LTO/strip profile for desktop and add Windows ARM64 builds ([60b7640](https://github.com/vicanso/diving-rs/commit/60b7640edca0d5adb9005d9985c7d6fa3636f903))
- pin Rust toolchain to 1.100.0 across all build workflows ([f58e0c8](https://github.com/vicanso/diving-rs/commit/f58e0c84d29f8dd0125bba3a51fa181497bee98b))
- add macOS universal signing, DMG, and notarization for Diving Desktop ([cce0ebc](https://github.com/vicanso/diving-rs/commit/cce0ebcb2bd5ebb0c527054c32e7e4fbd5abeb5d))
- add daily change-gated nightly build and pre-release workflow ([c27cc22](https://github.com/vicanso/diving-rs/commit/c27cc22746e5e370ecaedc4648da446c19f055ca))

### Chores & Tests

- **app**: upgrade NSH to v0.7.0 and optimize release size ([b54acbb](https://github.com/vicanso/diving-rs/commit/b54acbb22aa37e252332436f28f60b192832cd4d))
- **app**: align provenance Esc assertion with 2-step search Esc semantics ([7fabbdf](https://github.com/vicanso/diving-rs/commit/7fabbdfc6dd2a449510764e7273ce095f126c4eb))

**Full Changelog**: https://github.com/vicanso/diving-rs/compare/v0.12.3...v0.13.0
