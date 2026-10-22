use rust_xmind::{
    document::{topics, Document},
    export,
    layout::{self, Typography},
    xml::{Element, Item},
};
use std::{collections::HashSet, sync::Arc};
fn fixture() -> (Document, String, Vec<String>) {
    let mut d = Document::blank();
    let r = d.root_id();
    let mut ids = vec![];
    for t in ["  空格\n第二行 & < > \" 😀  ", "乙", "丙", "丁"] {
        ids.push(d.add(&r, false, t).unwrap());
    }
    let root = rust_xmind::document::find_mut(&mut d.xml, &r).unwrap();
    let mut b = Element::new("boundary");
    b.set("id", "boundary-one");
    b.set("range", "(1,2)");
    root.ensure("boundaries").items.push(Item::Element(b));
    (d, r, ids)
}
#[test]
fn exact_text_and_unknown_fields_survive() {
    let (mut d, r, _) = fixture();
    let n = rust_xmind::document::find_mut(&mut d.xml, &r).unwrap();
    n.set("xmlns:custom", "urn:test");
    n.set("custom:flag", "yes");
    n.ensure("custom:data").set_text("secret & detail".into());
    let restored = Document::from_bytes(&d.bytes().unwrap()).unwrap();
    assert_eq!(d.snapshot(), restored.snapshot());
    assert_eq!(restored.root().attr("custom:flag"), Some("yes"));
    assert_eq!(
        restored.root().child("data").unwrap().text(),
        "secret & detail"
    );
    assert_eq!(
        Document::from_bytes(&restored.bytes().unwrap())
            .unwrap()
            .snapshot(),
        d.snapshot()
    );
}
#[test]
fn range_tracks_ids_when_inserting_before() {
    let (mut d, _, ids) = fixture();
    let before = d.snapshot().groups;
    d.add(&ids[0], true, "插入").unwrap();
    assert_eq!(before, d.snapshot().groups);
    assert_eq!(
        d.root()
            .child("boundaries")
            .unwrap()
            .child("boundary")
            .unwrap()
            .attr("range"),
        Some("(2,3)")
    );
}
#[test]
fn discontiguous_range_is_rejected_atomically() {
    let (mut d, _, ids) = fixture();
    let before = d.xml.clone();
    assert!(d.add(&ids[1], true, "插入范围内部").is_err());
    assert_eq!(before, d.xml);
}
#[test]
fn moving_cycle_and_root_is_rejected() {
    let (mut d, r, ids) = fixture();
    let child = d.add(&ids[0], false, "child").unwrap();
    let before = d.xml.clone();
    assert!(d.move_node(&ids[0], &child, 0).is_err());
    assert!(d.move_node(&r, &ids[0], 0).is_err());
    assert_eq!(before, d.xml);
}
#[test]
fn reorder_delete_and_roundtrip() {
    let mut d = Document::blank();
    let r = d.root_id();
    let a = d.add(&r, false, "A").unwrap();
    let b = d.add(&r, false, "B").unwrap();
    let c = d.add(&a, false, "C").unwrap();
    d.move_node(&c, &b, 0).unwrap();
    d.move_node(&b, &r, 0).unwrap();
    assert_eq!(topics(d.root(), "attached")[0].attr("id"), Some(b.as_str()));
    d.delete(&b).unwrap();
    let restored = Document::from_bytes(&d.bytes().unwrap()).unwrap();
    assert_eq!(restored.snapshot().topics.len(), 2);
    assert_eq!(restored.snapshot(), d.snapshot());
}
#[test]
fn bad_archives_fail_clearly() {
    assert!(Document::from_bytes(b"not a zip").is_err());
    assert!(Element::parse(b"<x><y></x>").is_err());
}
#[test]
fn save_error_does_not_destroy_other_file() {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original.xmind");
    std::fs::write(&original, b"do not modify").unwrap();
    let d = Document::blank();
    assert!(d.save(&temp.path().join("missing/a.xmind")).is_err());
    assert_eq!(std::fs::read(original).unwrap(), b"do not modify");
}
#[test]
fn xml_export_preserves_multiline() {
    let (d, _, _) = fixture();
    let mm = Element::parse(export::freemind(&d).as_bytes()).unwrap();
    let first = mm.child("node").unwrap().child("node").unwrap();
    assert_eq!(first.attr("TEXT"), Some("  空格\n第二行 & < > \" 😀  "));
}
#[test]
fn full_export_layout_ignores_ui_folding() {
    let d = Document::demo();
    let font = Typography::load().unwrap();
    let all = layout::compute(&d, &font, &HashSet::new());
    assert_eq!(all.nodes.len(), d.snapshot().topics.len());
    let mut folded = HashSet::new();
    folded.insert(d.root_id());
    assert_eq!(layout::compute(&d, &font, &folded).nodes.len(), 1);
    for n in &all.nodes {
        assert!(n.rect.w > 0. && n.rect.h > 0.);
        for line in &n.lines {
            assert!(font.width(line, n.font_size) <= n.rect.w - 31.)
        }
    }
}

#[test]
fn physical_crlf_and_character_reference_are_distinct() {
    let e = Element::parse(b"<title>A&#13;\r\nB\rC</title>").unwrap();
    assert_eq!(e.text(), "A\r\nB\nC");
    assert_eq!(Element::parse(&e.bytes()).unwrap().text(), e.text());
}

#[test]
fn pasted_branch_remaps_ids_groups_and_colliding_image_assets() {
    let mut source = Document::blank();
    let source_root = source.root_id();
    let branch_id = source.add(&source_root, false, "分支").unwrap();
    let first = source.add(&branch_id, false, "第一项").unwrap();
    let second = source.add(&branch_id, false, "第二项").unwrap();
    {
        let branch = rust_xmind::document::find_mut(&mut source.xml, &branch_id).unwrap();
        let mut summary = Element::new("summary");
        summary.set("id", "summary-group");
        summary.set("range", "(0,1)");
        summary.set("topic-id", "summary-topic");
        branch
            .ensure("summaries")
            .items
            .push(Item::Element(summary));

        let mut summary_topic = Element::new("topic");
        summary_topic.set("id", "summary-topic");
        summary_topic.ensure("title").set_text("概要".into());
        let mut summary_topics = Element::new("topics");
        summary_topics.set("type", "summary");
        summary_topics.items.push(Item::Element(summary_topic));
        let mut children = Element::new("children");
        children.items.push(Item::Element(summary_topics));
        branch
            .ensure("children")
            .items
            .push(Item::Element(children));

        let mut image = Element::new("img");
        image.set("xhtml:src", "xap:attachments/pic.png");
        branch.ensure("title").items.push(Item::Element(image));
    }
    Arc::make_mut(&mut source.entries)
        .insert("attachments/pic.png".into(), b"source image bytes".to_vec());
    let original_group = rust_xmind::document::groups(source.node(&branch_id).unwrap())
        .into_iter()
        .next()
        .unwrap();

    let mut target = Document::blank();
    Arc::make_mut(&mut target.entries)
        .insert("attachments/pic.png".into(), b"target image bytes".to_vec());
    let target_root = target.root_id();
    let pasted_id = target
        .paste_branch(
            &target_root,
            source.node(&branch_id).unwrap().clone(),
            &source.entries,
        )
        .unwrap();
    assert_ne!(pasted_id, branch_id);

    let pasted = target.node(&pasted_id).unwrap();
    let copied_children: Vec<_> = topics(pasted, "attached")
        .iter()
        .filter_map(|topic| topic.attr("id").map(str::to_owned))
        .collect();
    assert_eq!(copied_children.len(), 2);
    assert_ne!(copied_children[0], first);
    assert_ne!(copied_children[1], second);

    let copied_group = rust_xmind::document::groups(pasted).remove(0);
    assert_ne!(copied_group.id, original_group.id);
    assert_ne!(
        copied_group.summary.as_deref(),
        original_group.summary.as_deref()
    );
    assert_eq!(copied_group.members, copied_children);
    assert!(rust_xmind::document::find(pasted, copied_group.summary.as_deref().unwrap()).is_some());

    let image = pasted.child("title").unwrap().child("img").unwrap();
    let asset_path = image
        .attr("xhtml:src")
        .unwrap()
        .strip_prefix("xap:")
        .unwrap();
    assert_ne!(asset_path, "attachments/pic.png");
    assert_eq!(
        target.entries.get(asset_path).unwrap(),
        b"source image bytes"
    );

    let restored = Document::from_bytes(&target.bytes().unwrap()).unwrap();
    assert_eq!(restored.snapshot(), target.snapshot());
}
