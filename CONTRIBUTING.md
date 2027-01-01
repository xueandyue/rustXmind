# Contributing to RustXmind

English and Chinese reports are welcome. Please read the [community guidelines](CODE_OF_CONDUCT.md) and [architecture notes](docs/architecture.md).

1. Start with a focused issue describing what a user should be able to do. Discuss format changes before implementing them.
2. Branch from the default branch. Use stable Rust and the platform prerequisites in the [README](README.md).
3. Add a regression test. For file changes, save and reopen a synthetic map and check attachment bytes, IDs and links. Never commit private maps, screenshots of personal folders or local acceptance manifests.
4. Run the [checks](docs/testing.md). Keep Cargo.lock in sync. With dependency changes regenerate the [notices](THIRD_PARTY_NOTICES.md). Record local egui fixes in [vendor/PATCHES.md](vendor/PATCHES.md).
5. Describe observable behavior, test commands and the platforms you actually checked. Include a demo screenshot for UI changes.

Submit work you can share under the project's MIT license. Preserve any third-party notices.
