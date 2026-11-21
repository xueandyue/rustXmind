use rust_xmind::{
    document::{title, Document},
    export, import,
};

fn outline(doc: &Document) -> Vec<(String, usize)> {
    doc.snapshot()
        .topics
        .into_iter()
        .map(|(_, t, d)| (t, d))
        .collect()
}

/// Nested list where every level is indented two spaces deeper than its parent.
fn nested_markdown(levels: usize) -> String {
    let mut text = String::from("# 根\n\n");
    for level in 0..levels {
        text.push_str(&format!("{}- L{level}\n", "  ".repeat(level)));
    }
    text
}

#[test]
fn markdown_export_and_import_round_trip() {
    let mut doc = Document::blank();
    let root = doc.root_id();
    doc.rename(&root, "根".into()).unwrap();
    let first = doc.add(&root, false, "甲").unwrap();
    doc.add(&first, false, "甲-1").unwrap();
    doc.add(&first, false, "甲-2").unwrap();
    doc.add(&root, false, "乙\n多行").unwrap();

    let markdown = export::markdown(&doc);
    let imported = import::markdown(&markdown, "文件").unwrap();
    assert_eq!(outline(&imported), outline(&doc));
}

#[test]
fn markdown_import_keeps_marker_like_titles() {
    let mut doc = Document::blank();
    let root = doc.root_id();
    for text in ["# 井号开头", "- 短横开头", "1. 序号开头", "---", "> 引用"] {
        doc.add(&root, false, text).unwrap();
    }
    let markdown = export::markdown(&doc);
    let imported = import::markdown(&markdown, "文件").unwrap();
    assert_eq!(outline(&imported), outline(&doc));
}

#[test]
fn markdown_setext_headings_still_import() {
    // A dash underline stays a heading even though `- ` now means an empty title.
    let doc = import::markdown("一级\n===\n\n二级\n---\n", "文件").unwrap();
    let topics = doc
        .snapshot()
        .topics
        .into_iter()
        .map(|(_, title, depth)| (title, depth))
        .collect::<Vec<_>>();
    assert_eq!(
        topics,
        vec![("一级".to_string(), 1), ("二级".to_string(), 2)]
    );
}

#[test]
fn markdown_headings_and_lists_nest() {
    let text = "\
# 项目

## 背景

- 一
  - 一.1
- 二

## 方案

1. 第一步
2. 第二步
";
    let doc = import::markdown(text, "文件").unwrap();
    assert_eq!(
        outline(&doc),
        vec![
            ("项目".to_string(), 1),
            ("背景".to_string(), 2),
            ("一".to_string(), 3),
            ("一.1".to_string(), 4),
            ("二".to_string(), 3),
            ("方案".to_string(), 2),
            ("第一步".to_string(), 3),
            ("第二步".to_string(), 3),
        ]
    );
}

#[test]
fn multiple_top_level_sections_use_file_name_as_root() {
    let doc = import::markdown("# A\n\n# B\n", "我的大纲").unwrap();
    assert_eq!(
        outline(&doc),
        vec![
            ("我的大纲".to_string(), 1),
            ("A".to_string(), 2),
            ("B".to_string(), 2),
        ]
    );
}

#[test]
fn markdown_round_trip_keeps_edge_whitespace() {
    let mut doc = Document::blank();
    let root = doc.root_id();
    for text in [
        "  三个前导空格",
        "\t制表符开头",
        "尾部空格  ",
        "尾制表符\t",
        "多行\n  缩进次行",
        "空行夹在中间\n \n继续",
        // Literal entity text must not be decoded twice by the whitespace encoding.
        "字面 &#32; 文本",
        // An empty title exports as a bare marker and must not collapse into a setext rule.
        "",
    ] {
        doc.add(&root, false, text).unwrap();
    }

    let markdown = export::markdown(&doc);
    let imported = import::markdown(&markdown, "文件").unwrap();
    assert_eq!(outline(&imported), outline(&doc));
}

#[test]
fn deep_markdown_import_stays_reopenable() {
    let text = nested_markdown(200);
    let doc = import::markdown(&text, "文件").unwrap();
    let topics = doc.snapshot().topics;
    // Deeper levels are flattened instead of being dropped or written too deep to reopen.
    assert_eq!(topics.len(), 201);
    let depth = topics.iter().map(|(_, _, d)| *d).max().unwrap();
    assert!(depth < 90, "导入层级 {depth} 会超过解析上限");

    let bytes = doc.bytes().unwrap();
    let reopened = Document::from_bytes(&bytes).expect("导入结果必须能重新打开");
    assert_eq!(reopened.snapshot(), doc.snapshot());
}

#[test]
fn opml_outline_becomes_a_map() {
    let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <head><title>周计划</title></head>
  <body>
    <outline text="本周">
      <outline text="周一"/>
      <outline text="周二"><outline text="复盘"/></outline>
    </outline>
    <outline title="下周"/>
  </body>
</opml>"#;
    let doc = import::opml(text, "文件").unwrap();
    assert_eq!(
        outline(&doc),
        vec![
            ("周计划".to_string(), 1),
            ("本周".to_string(), 2),
            ("周一".to_string(), 3),
            ("周二".to_string(), 3),
            ("复盘".to_string(), 4),
            ("下周".to_string(), 2),
        ]
    );
    let reopened = Document::from_bytes(&doc.bytes().unwrap()).unwrap();
    assert_eq!(reopened.snapshot(), doc.snapshot());
}

#[test]
fn deep_opml_import_is_flattened_and_reopenable() {
    let levels = 200;
    let mut text =
        String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?><opml version=\"2.0\"><body>");
    for level in 0..levels {
        text.push_str(&format!("<outline text=\"L{level}\">"));
    }
    text.push_str(&"</outline>".repeat(levels));
    text.push_str("</body></opml>");

    let doc = import::opml(&text, "文件").expect("过深的 OPML 应当压平而不是拒绝");
    let topics = doc.snapshot().topics;
    // Root plus every outline, none dropped.
    assert_eq!(topics.len(), levels + 1);
    let titles = topics
        .iter()
        .map(|(_, title, _)| title.clone())
        .collect::<Vec<_>>();
    let mut expected = vec!["文件".to_string()];
    expected.extend((0..levels).map(|level| format!("L{level}")));
    assert_eq!(titles, expected, "压平后顺序与内容都不能变");
    let depth = topics.iter().map(|(_, _, d)| *d).max().unwrap();
    assert!(depth < 90, "导入层级 {depth} 会超过解析上限");

    let reopened = Document::from_bytes(&doc.bytes().unwrap()).expect("导入结果必须能重新打开");
    assert_eq!(reopened.snapshot(), doc.snapshot());
}

#[test]
fn opml_rejects_other_xml() {
    let text = r#"<rss><channel><item text="x"/></channel></rss>"#;
    let error = import::opml(text, "文件")
        .err()
        .expect("应当拒绝非 OPML")
        .to_string();
    assert!(error.contains("root") || error.contains("opml"), "{error}");
}

#[test]
fn opml_without_outline_is_reported() {
    let error = import::opml("<opml version=\"2.0\"><body/></opml>", "文件")
        .err()
        .expect("空 OPML 应当报错")
        .to_string();
    assert!(error.contains("outline"), "{error}");
}

#[test]
fn imports_reject_empty_input() {
    assert!(import::markdown("   \n\n", "文件").is_err());
    assert!(import::opml("<opml version=\"2.0\"><body/></opml>", "文件").is_err());
}

#[test]
fn imported_titles_stay_editable() {
    let doc = import::markdown("# 标题\n\n- 子项\n", "文件").unwrap();
    let root = doc.root_id();
    assert_eq!(title(doc.node(&root).unwrap()), "标题");
}
