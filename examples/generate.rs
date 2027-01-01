//! Generate public sample maps from synthetic data in the repository root.
use rust_xmind::{document::Document, import::markdown};

fn main() -> anyhow::Result<()> {
    for (name, doc) in [
        ("quick-start", Document::demo()),
        ("project-planning", markdown("# Launch a newsletter\n- Research\n  - Interview readers\n  - Pick a theme\n- Production\n  - Draft an issue\n  - Review links\n- Launch\n  - Send a test\n  - Collect feedback", "Launch")?),
        ("knowledge-map", markdown(include_str!("markdown-import.md"), "观星")?),
    ] {
        let bytes = doc.bytes()?;
        Document::from_bytes(&bytes)?;
        std::fs::write(format!("examples/{name}.xmind"), bytes)?;
    }
    Ok(())
}
