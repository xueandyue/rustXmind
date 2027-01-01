# From file to canvas

1. [Document](../src/document.rs) reads the archive and owns its XML and binary entries. [XML](../src/xml.rs) keeps the structure used for saving. A branch transfer must update IDs and dependent assets together.
2. [Import](../src/import.rs) turns Markdown and OPML into editable documents. [Layout](../src/layout.rs) measures text and places topics. [Export](../src/export.rs) produces PNG and outline formats.
3. [App](../src/app.rs) handles the egui interface, selection, undo and clipboard. [Workspace](../src/workspace.rs) supports multiple documents. [Platform](../src/platform.rs) and [macOS](../src/macos.rs) isolate desktop integration.

Run the [regressions](testing.md) after changing a boundary. In particular, test archive references after save and reopen, including transfers between documents with conflicting filenames.
