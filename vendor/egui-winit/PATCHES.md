# Local patch

Vendored egui-winit 0.27.2 with a narrow Windows IME fix: treat `Ime::Preedit(_, None)` as composition start. Upstream added the corresponding Chinese IME fix in egui PR #4436; this backport maps it to egui 0.27 composition events.

Upstream: https://github.com/emilk/egui/pull/4436

All other source files are unchanged from egui-winit 0.27.2.
