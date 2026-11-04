# Local egui 0.27.2 compatibility patches

- `egui-winit`: forward preedit text without a cursor position; initialize the composition anchor when an IME sends only a commit.
- `egui`: in `src/widgets/text_edit/builder.rs`, anchor IME replacement at the sorted selection start. A reverse selection otherwise deletes the original text but rejects the final candidate because the old anchor points to the selection end.

Regression coverage is in `tests/ime_editing.rs`. Both crates retain their upstream version and the shared MIT/Apache licenses in this directory.
