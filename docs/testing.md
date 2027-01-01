# Verification for 0.2.0

On 2026-12-31, 212 tests passed locally on Windows x64 with the locked dependencies. This covers the public sample round trips, attachment cleanup, CSS dependency tracking, clipboard transfers, document recovery and editing. The demo screenshot was rendered with the Windows application. See [the original v0.1 report](验收报告.md) for historical results only.

Run from the repository root with stable Rust and Python 3.10+.

```sh
cargo fmt --all -- --check
cargo test --locked
cargo clippy --locked --all-targets
cargo fetch --locked
python scripts/notices.py --check
# Windows x64, PowerShell 7 and the .NET Framework 4.x compiler
python tests/release.py
```

To regenerate the three synthetic maps, run `cargo run --locked --example generate`. This overwrites the examples with new document IDs. Review the results before committing.

The release tests include changed public content, late installation ownership, portable archive failure recovery and the required main application component. Windows CI additionally runs the built installer in silent portable mode. It checks both an obsolete ownership record and a replaced executable.

The Windows package tests check both offline guides and their links, conflicts at the two reserved transaction paths, and directory ownership across upgrades, including older v3 records. They use a real Windows junction to check that the Start menu link and its target survive upgrades and removal. They also verify cleanup retries with a pre-existing empty cleanup folder.

The installer build tests simulate interrupted NSIS output, a locked checksum file and a locked build record. They verify rollback of the application and installer together and reject a ZIP containing files from different builds.

The source package tests deny access to an input during ZIP creation and supply mismatched installer hashes, malformed checksums and incorrect filenames. They verify that a previous ZIP remains unchanged and a subsequent retry succeeds.

Regression cases cover missing registry ownership markers, conflicting versions and command arguments, case-only path changes, reinstalling alongside personal documents, missing or customized shortcuts, preservation of read-only shortcuts, and cleanup retries with read-only backup files or receipts. A separate test uses Cargo and NSIS stand-ins to verify that relative output paths and checksums refer to the same newly built installer.

The Windows tests compile the transaction helper and exercise SHA-256 ownership, rollback collisions, registry and shortcut restoration, and cleanup retries. The default tests use a temporary file-backed registry fixture. With --native-registry, Windows CI uses disposable, uniquely named HKCU keys. Production builds contain neither the fixture nor failure hooks.

Windows CI also compiles an isolated test installer. It forces failure after writing the new payload and after deleting the first managed file, compares file contents and modification times with the original installation, then retries. These hooks are absent from the release installer.

## Manual checks still required

- Install and uninstall the Windows package in a clean account. Test the extracted ZIP separately.
- On Apple Silicon and Intel, check Finder file opens, tabs, Chinese IME, screenshot paste, gestures, quit prompts and recovery.
- Open a copy of the same sample on each OS and in XMind 8. Save, reopen and inspect topic order, notes and embedded images.
- Check the CI results before publishing. Local results do not establish macOS compatibility or package signing.
