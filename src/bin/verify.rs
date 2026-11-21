use rust_xmind::{
    document::Document,
    export,
    layout::{self, Typography},
};
use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
    time::Instant,
};

struct Baseline {
    relative: PathBuf,
    nodes: usize,
    depth: usize,
}

fn read_manifest(path: &Path) -> anyhow::Result<Vec<Baseline>> {
    let text = std::fs::read_to_string(path)?;
    let mut lines = text.strip_prefix('\u{feff}').unwrap_or(&text).lines();
    anyhow::ensure!(
        lines.next() == Some("path\tnodes\tdepth"),
        "清单首行必须为 path\tnodes\tdepth"
    );

    let mut files = Vec::new();
    let mut seen = HashSet::new();
    for (line_index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split('\t').collect();
        anyhow::ensure!(fields.len() == 3, "清单第 {} 行格式无效", line_index + 2);
        let relative = PathBuf::from(fields[0]);
        anyhow::ensure!(
            !relative.as_os_str().is_empty()
                && !relative.is_absolute()
                && relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
                && relative
                    .extension()
                    .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("xmind")),
            "清单第 {} 行必须是相对 .xmind 文件路径",
            line_index + 2
        );
        let key = relative.to_string_lossy().replace('\\', "/").to_lowercase();
        anyhow::ensure!(seen.insert(key), "清单路径重复：{}", fields[0]);
        let nodes = fields[1].parse()?;
        let depth = fields[2].parse()?;
        files.push(Baseline {
            relative,
            nodes,
            depth,
        });
    }
    anyhow::ensure!(!files.is_empty(), "验收清单中没有文件");
    Ok(files)
}

fn relative_text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn ensure_disjoint_dirs(base: &Path, out: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        !out.starts_with(base) && !base.starts_with(out),
        "原始目录与输出目录不能相同或互相包含"
    );
    Ok(())
}

fn ensure_empty_output(out: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(
        std::fs::read_dir(out)?.next().is_none(),
        "验证输出目录必须为空，以免复用旧结果"
    );
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 4 {
        anyhow::bail!("用法：verify <原始目录> <全新验证输出目录> <本地验收清单.tsv>")
    }
    let base = PathBuf::from(&args[1]).canonicalize()?;
    anyhow::ensure!(base.is_dir(), "原始目录无效");
    let manifest = read_manifest(Path::new(&args[3]))?;

    let out_arg = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&out_arg)?;
    let out = out_arg.canonicalize()?;
    ensure_disjoint_dirs(&base, &out)?;
    ensure_empty_output(&out)?;

    let font = Typography::load()?;
    let mut report =
        String::from("文件\t节点\t深度\t图片\t概要/外框\t打开ms\t布局ms\t往返\t基线\n");
    for baseline in manifest {
        let rel = &baseline.relative;
        let path = base.join(rel).canonicalize()?;
        anyhow::ensure!(
            path.starts_with(&base),
            "源文件不在原始目录内：{}",
            rel.display()
        );
        let start = Instant::now();
        let d = Document::open(&path)?;
        let open_ms = start.elapsed().as_millis();
        let snap = d.snapshot();
        let depth_now = snap
            .topics
            .iter()
            .map(|(_, _, depth)| *depth)
            .max()
            .unwrap_or(0);
        anyhow::ensure!(
            snap.topics.len() == baseline.nodes && depth_now == baseline.depth,
            "基线不匹配：{}（实际节点 {}、深度 {}）",
            rel.display(),
            snap.topics.len(),
            depth_now
        );

        let dest = out.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        d.save(&dest)?;
        let again = Document::open(&dest)?;
        anyhow::ensure!(snap == again.snapshot(), "往返数据不同：{}", rel.display());
        for (key, value) in d.entries().iter() {
            if key != "content.xml" {
                anyhow::ensure!(
                    again.entries().get(key) == Some(value),
                    "附件发生变化：{}",
                    rel.display()
                )
            }
        }

        let start = Instant::now();
        let layout = layout::compute(&d, &font, &HashSet::new());
        let layout_ms = start.elapsed().as_millis();
        anyhow::ensure!(
            layout
                .nodes
                .iter()
                .map(|node| node.images.len())
                .sum::<usize>()
                == snap.images.len(),
            "图片未全部进入布局：{}",
            rel.display()
        );
        anyhow::ensure!(
            layout.decorations.len() == snap.groups.len(),
            "概要或外框未全部布局：{}",
            rel.display()
        );
        anyhow::ensure!(
            layout.nodes.len() == snap.topics.len(),
            "布局主题数量不同：{}",
            rel.display()
        );

        let mut changed = d.clone();
        let root = changed.root_id();
        let added = changed.add(&root, false, "验收：新增\n空格 & <>")?;
        changed.rename(&added, "修改后的主题\n  保留空格  ".into())?;
        if let Some(first) = rust_xmind::document::topics(changed.root(), "attached")
            .first()
            .and_then(|node| node.attr("id"))
            .map(str::to_owned)
        {
            if first != added {
                changed.move_node(&added, &first, usize::MAX)?
            }
        }
        let changed2 = Document::from_bytes(&changed.bytes()?)?;
        anyhow::ensure!(
            changed.snapshot() == changed2.snapshot(),
            "编辑后往返不一致：{}",
            rel.display()
        );

        report.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\tPASS\t一致\n",
            relative_text(rel),
            snap.topics.len(),
            depth_now,
            snap.images.len(),
            snap.groups.len(),
            open_ms,
            layout_ms
        ));
        std::fs::write(dest.with_extension("mm"), export::freemind(&d))?;
        std::fs::write(dest.with_extension("md"), export::markdown(&d))?;
        export::png(&d, &font, &dest.with_extension("png"))?;
    }

    std::fs::write(out.join("report.tsv"), &report)?;
    print!("{report}");
    export::png(&Document::demo(), &font, &out.join("demo.png"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifier_rejects_same_or_nested_directories() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join("source");
        let nested = base.join("output");
        std::fs::create_dir_all(&nested).unwrap();
        let base = base.canonicalize().unwrap();
        let nested = nested.canonicalize().unwrap();

        assert!(ensure_disjoint_dirs(&base, &base).is_err());
        assert!(ensure_disjoint_dirs(&base, &nested).is_err());
        assert!(ensure_disjoint_dirs(&nested, &base).is_err());
    }

    #[test]
    fn verifier_rejects_nonempty_output_directories() {
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("output");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("stale.png"), []).unwrap();

        assert!(ensure_empty_output(&out).is_err());
    }

    #[test]
    fn manifest_reader_accepts_utf8_bom() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("files.tsv");
        std::fs::write(&path, "\u{feff}path\tnodes\tdepth\nmap.xmind\t1\t1\n").unwrap();

        let files = read_manifest(&path).unwrap();

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].relative, PathBuf::from("map.xmind"));
        assert_eq!(files[0].nodes, 1);
        assert_eq!(files[0].depth, 1);
    }
}
