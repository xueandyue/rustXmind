# RustXmind

[简体中文](README.zh-CN.md) · [Examples](examples/) · [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md)

Open and edit classic **XMind 8** maps locally. RustXmind is a native Rust desktop app with a Chinese interface. It works offline without an account.

![RustXmind editing the built-in demo on Windows](docs/screenshots/demo.png)

## Try it

Look under **Releases** for published builds. If no build is available, follow the build instructions below. On Windows x64, run the installer or extract the portable ZIP and launch `rust-xmind.exe`.

1. Open [Quick start](examples/quick-start.xmind) or the English [project plan](examples/project-planning.xmind).
2. Select a topic. Press Tab to add a child, Enter for a sibling, or F2 to rename it.
3. Drop an image on a topic. Copy branches between tabs or switch to the outline to reorganize them.
4. Save a copy as `.xmind` or export a PNG for sharing.

## Compatibility

| Platform | Status |
| --- | --- |
| Windows x64 | Local builds and automated tests verified |
| macOS 11+ on Apple Silicon and Intel | Experimental. Hardware acceptance pending. Local DMGs are ad hoc signed and unnotarized. |
| Linux | Untested |

The editor supports single-sheet ZIP/XML maps with a right-facing layout. Modern JSON-based XMind files are unsupported. Floating topics are displayed in the automatic layout. Keep an original copy when fidelity matters.

Import Markdown or OPML as a new map. Export PNG for visuals, or Markdown and FreeMind for the outline. Try importing the [stargazing checklist](examples/markdown-import.md) and compare it with [the native map](examples/knowledge-map.xmind).

## Local data

On Windows, the sidebar looks for maps on Desktop and OneDrive Desktop. Recent paths, session state and recovery files stay on this computer. Overwriting a map creates a nearby `RustXmind Backups` folder with up to ten backups per map. Autosave stores recovery data separately. Use Save to update the document.

## Build from source

Use stable Rust. Windows needs MSVC and the Windows SDK with `rc.exe`. For macOS install Xcode Command Line Tools.

```sh
cargo test --locked
cargo run --release --locked --bin rust-xmind
```

See the [Windows installer guide](installer/README.md), [macOS build instructions](README.zh-CN.md#macos-使用与构建) and [release checklist](docs/releasing.md).

## Project

[Support](SUPPORT.md) · [Security](SECURITY.md) · [Roadmap](ROADMAP.md) · [Architecture](docs/architecture.md)

RustXmind is an independent project with no affiliation with or endorsement by XMind. Trademarks belong to their respective owners.

[MIT](LICENSE) © 2026 RustXmind Contributors. See [third-party notices](THIRD_PARTY_NOTICES.md) for dependency and font licenses.
