use rust_xmind::{
    document::{children_mut, find_mut, groups, title, topics, Document},
    export, import,
    layout::{self, Typography},
    xml::{Element, Item},
};
use std::collections::HashSet;

fn reopen(doc: &Document) -> Document {
    Document::from_bytes(&doc.validated_bytes().unwrap()).unwrap()
}

#[test]
fn detached_subtrees_appear_on_canvas_and_in_png() {
    let temp = tempfile::tempdir().unwrap();
    let before = temp.path().join("before.png");
    let after = temp.path().join("after.png");
    let font = Typography::load().unwrap();
    let mut doc = Document::blank();
    let root = doc.root_id();
    export::png(&doc, &font, &before).unwrap();
    let id = doc.add(&root, false, "浮动").unwrap();
    doc.add(&id, false, "子主题").unwrap();
    find_mut(doc.xml_mut(), &root)
        .unwrap()
        .child_mut("children")
        .unwrap()
        .child_mut("topics")
        .unwrap()
        .set("type", "detached");
    let doc = reopen(&doc);
    let view = layout::compute(&doc, &font, &HashSet::new());
    assert_eq!(view.nodes.len(), 3);
    assert_eq!(view.edges.len(), 1);
    let folded = layout::compute(&doc, &font, &HashSet::from([root]));
    assert_eq!(folded.nodes.len(), 1);
    assert_eq!(folded.nodes[0].child_count, 1);
    export::png(&doc, &font, &after).unwrap();
    assert!(std::fs::read(before).unwrap() != std::fs::read(after).unwrap());
}

#[test]
fn copied_topic_id_does_not_change_structural_attributes() {
    let mut doc = Document::blank();
    let id = doc.add(&doc.root_id(), false, "父").unwrap();
    doc.add(&id, false, "子").unwrap();
    find_mut(doc.xml_mut(), &id).unwrap().set("id", "attached");
    let doc = reopen(&doc);
    let mut target = Document::blank();
    let branch = doc.node("attached").unwrap().clone();
    let new = target
        .paste_branch(&target.root_id(), branch, doc.entries())
        .unwrap();
    let target = reopen(&target);
    assert_ne!(new, "attached");
    let children = topics(target.node(&new).unwrap(), "attached");
    assert_eq!(children.len(), 1);
    assert_eq!(title(children[0]), "子");
}

#[test]
fn anonymous_boundaries_keep_their_members() {
    let mut doc = Document::blank();
    let root = doc.root_id();
    let ids = doc
        .add_children(&root, &["A".into(), "B".into(), "C".into(), "D".into()])
        .unwrap();
    let node = find_mut(doc.xml_mut(), &root).unwrap();
    for range in ["(1,2)", "(3,3)"] {
        let mut group = Element::new("boundary");
        group.set("range", range);
        node.ensure("boundaries").items.push(Item::Element(group));
    }
    let mut doc = reopen(&doc);
    doc.delete(&ids[0]).unwrap();
    let updated = groups(reopen(&doc).root());
    assert_eq!(updated[0].members, ids[1..3]);
    assert_eq!(updated[1].members, ids[3..4]);
}

#[test]
fn adjacent_multiline_summaries_do_not_overlap() {
    let mut doc = Document::blank();
    let root = doc.root_id();
    doc.add_children(&root, &["A".into(), "B".into(), "C".into(), "D".into()])
        .unwrap();
    let node = find_mut(doc.xml_mut(), &root).unwrap();
    for (key, range) in [("second", "(2,3)"), ("first", "(0,1)")] {
        let mut group = Element::new("summary");
        group.set("topic-id", key);
        group.set("range", range);
        node.ensure("summaries").items.push(Item::Element(group));
        let mut summary = Element::new("topic");
        summary.set("id", key);
        summary.ensure("title").set_text("概要\n".repeat(9));
        children_mut(node, "summary")
            .items
            .push(Item::Element(summary));
    }
    let font = Typography::load().unwrap();
    let view = layout::compute(&reopen(&doc), &font, &HashSet::new());
    let first = view.nodes.iter().find(|n| n.id == "first").unwrap();
    let second = view.nodes.iter().find(|n| n.id == "second").unwrap();
    assert!(first.rect.bottom() < second.rect.y);
    assert!(view.bounds.bottom() >= second.rect.bottom());
}

#[test]
fn nested_heading_ends_at_next_list_sibling() {
    for prefix in ["", "# 外层\n"] {
        let input = format!("{prefix}- A\n  # 子标题\n  - X\n  - Y\n- B\n");
        let doc = reopen(&import::markdown(&input, "文件").unwrap());
        let rows = topics(doc.root(), "attached");
        assert_eq!(rows.len(), 2);
        assert_eq!(title(rows[0]), "A");
        assert_eq!(title(rows[1]), "B");
        let heading = topics(rows[0], "attached")[0];
        assert_eq!(title(heading), "子标题");
        assert_eq!(topics(heading, "attached").len(), 2);
    }
}

#[test]
fn greek_final_sigma_search_preserves_replacement_offsets() {
    let mut doc = Document::blank();
    doc.rename(&doc.root_id(), "甲ΟΣ ος οσ乙".into()).unwrap();
    assert_eq!(doc.replace_titles("ΟΣ", "X").unwrap(), 3);
    assert_eq!(title(reopen(&doc).root()), "甲X X X乙");
}

#[test]
fn consecutive_headings_and_underlined_headings_stay_in_the_list() {
    for input in ["- A\n  # H\n  - X\n  # J\n- B\n", "- A\n  H\n  ===\n- B\n"] {
        let doc = import::markdown(input, "file").unwrap();
        let rows = topics(doc.root(), "attached");
        assert_eq!(rows.len(), 2);
        assert_eq!(title(rows[1]), "B");
        let headings = topics(rows[0], "attached");
        assert_eq!(title(headings[0]), "H");
        if input.contains("# J") {
            assert_eq!(title(headings[1]), "J");
        }
    }
}

#[test]
fn markdown_preserves_siblings_after_skipped_levels() {
    for input in [
        "- A\n    - B\n    - C\n- D",
        "- A\n  - B\n  - C\n- D",
        "# A\n### B\n### C",
        "# A\n- item\n### B\n### C",
        "- A\n  ## B\n  ## C\n- D",
        "# A\n    1. B\n    2. C",
    ] {
        let doc = reopen(&import::markdown(input, "file").unwrap());
        let rows = doc.snapshot().topics;
        let id = |name: &str| rows.iter().find(|(_, t, _)| t == name).unwrap().0.clone();
        for name in ["B", "C"] {
            assert_eq!(doc.parent(&id(name)), Some(id("A")), "{input}");
        }
    }
}

#[test]
fn deleting_subtree_removes_only_incident_relationships() {
    let mut d = Document::blank();
    let root = d.root_id();
    let a = d.add(&root, false, "A").unwrap();
    let b = d.add(&root, false, "B").unwrap();
    let child = d.add(&a, false, "child").unwrap();
    let links = d
        .xml_mut()
        .child_mut("sheet")
        .unwrap()
        .ensure("relationships");
    for (id, from, to) in [
        ("direct", &a, &b),
        ("nested", &b, &child),
        ("keep", &root, &b),
    ] {
        let mut rel = Element::new("relationship");
        rel.set("id", id);
        rel.set("end1", from);
        rel.set("end2", to);
        links.items.push(Item::Element(rel));
    }
    let mut d = reopen(&d);
    d.delete(&a).unwrap();
    let d = reopen(&d);
    let links = d
        .xml()
        .child("sheet")
        .unwrap()
        .child("relationships")
        .unwrap();
    assert_eq!(
        links.elements().map(|r| r.attr("id")).collect::<Vec<_>>(),
        vec![Some("keep")]
    );
}

const MANIFEST: &str = "META-INF/manifest.xml";
fn manifest_types(doc: &Document, path: &str) -> Vec<String> {
    Element::parse(&doc.entries()[MANIFEST])
        .unwrap()
        .elements()
        .filter(|e| e.attr("full-path") == Some(path))
        .map(|e| e.attr("media-type").unwrap().to_owned())
        .collect()
}

#[test]
fn image_manifest_follows_insert_copy_reuse_and_delete() {
    let mut source = Document::blank();
    let root = source.root_id();
    source.add_image(&root, b"png bytes".to_vec()).unwrap();
    let source = reopen(&source);
    assert_eq!(
        manifest_types(&source, &source.snapshot().images[0]),
        ["image/png"]
    );
    let mut d = Document::blank();
    d.entries_mut().remove(MANIFEST);
    let root = d.root_id();
    let a = d
        .paste_branch(&root, source.root().clone(), source.entries())
        .unwrap();
    let mut d = reopen(&d);
    let path = d.snapshot().images[0].clone();
    let b = d
        .paste_branch(&root, d.node(&a).unwrap().clone(), &d.entries_shared())
        .unwrap();
    d.delete(&a).unwrap();
    let mut d = reopen(&d);
    assert_eq!(manifest_types(&d, &path), ["image/png"]);
    assert_eq!(manifest_types(&d, "content.xml"), ["text/xml"]);
    d.delete(&b).unwrap();
    let d = reopen(&d);
    assert!(manifest_types(&d, &path).is_empty());
    assert!(!d.entries().contains_key(&path));
}

#[test]
fn invalid_manifest_rolls_back_image_edits() {
    let mut d = Document::blank();
    let id = d.add(&d.root_id(), false, "image").unwrap();
    d.add_image(&id, vec![1]).unwrap();
    d.entries_mut().insert(MANIFEST.into(), b"broken".to_vec());
    let before = d.clone();
    assert!(d.delete(&id).is_err());
    assert!(d.add_image(&id, vec![2]).is_err());
    assert_eq!(d.xml(), before.xml());
    assert_eq!(d.entries(), before.entries());
}

#[test]
fn pasted_siblings_share_ids_for_relationships_and_topic_links() {
    let mut source = Document::blank();
    let root = source.root_id();
    let first = source.add(&root, false, "A").unwrap();
    let second = source.add(&root, false, "B").unwrap();
    let child = source.add(&second, false, "child").unwrap();
    source
        .xml_mut()
        .set("xmlns:xlink", "http://www.w3.org/1999/xlink");
    let url = "https://example.org/#external";
    for (key, href) in [
        (&first, format!("xmind:#{second}")),
        (&second, url.to_owned()),
        (&child, format!("xmind:#{root}")),
    ] {
        find_mut(source.xml_mut(), key)
            .unwrap()
            .set("xlink:href", href);
    }
    let links = source
        .xml_mut()
        .child_mut("sheet")
        .unwrap()
        .ensure("relationships");
    for (id, end) in [("inside", &second), ("outside", &root)] {
        let mut link = Element::new("relationship");
        link.set("id", id);
        link.set("end1", &first);
        link.set("end2", end);
        links.items.push(Item::Element(link));
    }
    let source = reopen(&source);
    let mut d = Document::blank();
    let selected = [first, second];
    for _ in 0..2 {
        d.paste_branches(&d.root_id(), &source, &selected).unwrap();
    }
    let d = reopen(&d);
    let nodes = topics(d.root(), "attached");
    let links = d
        .xml()
        .child("sheet")
        .unwrap()
        .child("relationships")
        .unwrap()
        .elements()
        .collect::<Vec<_>>();
    assert_eq!(nodes.len(), 4);
    assert_eq!(links.len(), 2);
    assert_ne!(links[0].attr("id"), links[1].attr("id"));
    for (pair, link) in nodes.chunks_exact(2).zip(links) {
        assert_eq!(link.attr("end1"), pair[0].attr("id"));
        assert_eq!(link.attr("end2"), pair[1].attr("id"));
        assert_eq!(
            pair[0].attr("xlink:href").unwrap(),
            format!("xmind:#{}", pair[1].attr("id").unwrap())
        );
        assert_eq!(pair[1].attr("xlink:href"), Some(url));
        assert!(topics(pair[1], "attached")[0].attr("xlink:href").is_none());
    }
}

#[test]
fn regression_editing_markdown_plain_parent_keeps_indented_items() {
    for indent in ["  ", "    ", "\t"] {
        let text = format!("A\n{indent}- B\n{indent}- C");
        let d = reopen(&import::markdown(&text, "file").unwrap());
        assert_eq!(title(d.root()), "A");
        assert_eq!(
            topics(d.root(), "attached")
                .into_iter()
                .map(title)
                .collect::<Vec<_>>(),
            ["B", "C"]
        );
    }
    let d = import::markdown("A\n- B\n- C", "file").unwrap();
    assert_eq!(topics(d.root(), "attached").len(), 3);
}

#[test]
fn regression_editing_markdown_multiline_unicode_heading_round_trip() {
    let mut doc = Document::blank();
    for text in ["A\n#　B", "A\n#　B\n##\u{a0}C\n###\u{2003}D"] {
        doc.rename(&doc.root_id(), text.into()).unwrap();
        let d = reopen(&import::markdown(&export::markdown(&doc), "file").unwrap());
        assert_eq!(title(d.root()), text);
        assert_eq!(d.snapshot().topics.len(), 1);
    }
}

#[test]
fn regression_editing_cross_document_link_targets_pasted_child() {
    let mut source = Document::blank();
    let root = source.root_id();
    let old_child = source.add(&root, false, "child").unwrap();
    source
        .xml_mut()
        .set("xmlns:xlink", "http://www.w3.org/1999/xlink");
    find_mut(source.xml_mut(), &root)
        .unwrap()
        .set("xlink:href", format!("xmind:#{old_child}"));
    let source = reopen(&source);
    let mut target = Document::blank();
    let pasted = target
        .paste_branch(&target.root_id(), source.root().clone(), source.entries())
        .unwrap();
    let target = reopen(&target);
    let branch = target.node(&pasted).unwrap();
    let children = topics(branch, "attached");
    assert_eq!(children.len(), 1);
    let child = children[0].attr("id").unwrap();
    assert_ne!(child, old_child);
    assert_eq!(
        branch.attr("xlink:href").unwrap(),
        format!("xmind:#{child}")
    );
    assert_eq!(
        source.root().attr("xlink:href").unwrap(),
        format!("xmind:#{old_child}")
    );
}

#[test]
fn regression_editing_cross_document_attachment_media_type() {
    for (path, mime) in [
        ("attachments/report.pdf", Some("application/pdf")),
        ("attachments/report.bin", Some("application/pdf")),
        ("attachments/report.pdf", None),
    ] {
        let mut source = Document::blank();
        let root = source.root_id();
        source
            .xml_mut()
            .set("xmlns:xlink", "http://www.w3.org/1999/xlink");
        find_mut(source.xml_mut(), &root)
            .unwrap()
            .set("xlink:href", format!("xap:{path}"));
        if let Some(mime) = mime {
            let mut manifest = Element::parse(&source.entries()[MANIFEST]).unwrap();
            let mut entry = Element::new("file-entry");
            entry.set("full-path", path);
            entry.set("media-type", mime);
            manifest.items.push(Item::Element(entry));
            source
                .entries_mut()
                .insert(MANIFEST.into(), manifest.bytes());
        }
        source
            .entries_mut()
            .insert(path.into(), b"%PDF-1.5".to_vec());
        let source = reopen(&source);
        let mut target = Document::blank();
        let pasted = target
            .paste_branches(&target.root_id(), &source, &[root])
            .unwrap();
        let target = reopen(&target);
        let dest = target
            .node(&pasted)
            .unwrap()
            .attr("xlink:href")
            .unwrap()
            .strip_prefix("xap:")
            .unwrap();
        assert_eq!(target.entries()[dest], source.entries()[path]);
        assert_eq!(manifest_types(&target, dest), ["application/pdf"]);
    }
}

fn shared_note_attachment(attr: &str) -> (Document, String, String, String) {
    let mut d = Document::blank();
    let root = d.root_id();
    let image = d.add(&root, false, "image").unwrap();
    let note = d.add(&root, false, "note").unwrap();
    d.add_image(&image, b"image bytes".to_vec()).unwrap();
    let path = d.snapshot().images[0].clone();
    let link = find_mut(d.xml_mut(), &note)
        .unwrap()
        .ensure("notes")
        .ensure("html")
        .ensure("xhtml:p")
        .ensure("xhtml:a");
    link.set(attr, format!("xap:{path}"));
    link.set_text("attachment".into());
    (reopen(&d), image, note, path)
}

#[test]
fn regression_editing_preserve_attachment_until_last_note_reference_is_deleted() {
    for attr in ["href", "xhtml:href"] {
        let (mut d, image, note, path) = shared_note_attachment(attr);
        d.delete(&image).unwrap();
        let mut d = reopen(&d);
        assert!(d.has_rich_note(&note));
        assert_eq!(d.entries()[&path], b"image bytes");
        assert_eq!(manifest_types(&d, &path), ["image/png"]);
        d.delete(&note).unwrap();
        assert!(!d.entries().contains_key(&path));
        assert!(manifest_types(&d, &path).is_empty());
    }
}

#[test]
fn regression_editing_copy_rich_note_attachment_and_remap_href() {
    for attr in ["href", "xhtml:href"] {
        let (mut source, _, note, path) = shared_note_attachment(attr);
        let mut target = Document::blank();
        target
            .entries_mut()
            .insert(path.clone(), b"different".to_vec());
        let pasted = target
            .paste_branches(&target.root_id(), &source, std::slice::from_ref(&note))
            .unwrap();
        let target = reopen(&target);
        let link = target
            .node(&pasted)
            .unwrap()
            .child("notes")
            .unwrap()
            .child("html")
            .unwrap()
            .child("p")
            .unwrap()
            .child("a")
            .unwrap();
        let dest = link.attr(attr).unwrap().strip_prefix("xap:").unwrap();
        assert_eq!(target.entries()[dest], source.entries()[&path]);
        assert_eq!(target.entries()[&path], b"different");
        assert_eq!(manifest_types(&target, dest), ["image/png"]);
        source.entries_mut().remove(&path);
        assert!(source.validate_cut_assets(&[note]).is_err());
    }
}

fn note_with_link(doc: &mut Document, topic: &str, attr: &str, href: &str, anchor: &str) {
    let html = find_mut(doc.xml_mut(), topic)
        .unwrap()
        .ensure("notes")
        .ensure("html");
    let link = html.ensure("xhtml:a");
    link.set(attr, href);
    link.set_text("jump".into());
    let target = html.ensure("xhtml:p");
    target.set("id", anchor);
    target.set_text("body".into());
}

fn rich_html<'a>(doc: &'a Document, topic: &str) -> &'a Element {
    doc.node(topic)
        .unwrap()
        .child("notes")
        .unwrap()
        .child("html")
        .unwrap()
}

#[test]
fn regression_editing_attachment_fragment_survives_cleanup_and_copy() {
    let (mut d, image, note, path) = shared_note_attachment("href");
    let fragment = "#xywh=0,0,2,2";
    let root = d.root_id();
    let unrelated = d.add(&root, false, "unrelated").unwrap();
    find_mut(d.xml_mut(), &note)
        .unwrap()
        .child_mut("notes")
        .unwrap()
        .child_mut("html")
        .unwrap()
        .child_mut("p")
        .unwrap()
        .child_mut("a")
        .unwrap()
        .set("href", format!("xap:{path}{fragment}"));
    d.delete(&image).unwrap();
    d.delete(&unrelated).unwrap();
    let mut d = reopen(&d);
    assert_eq!(d.entries()[&path], b"image bytes");
    d.validate_cut_assets(std::slice::from_ref(&note)).unwrap();
    let mut t = Document::blank();
    let copy = t
        .paste_branches(&t.root_id(), &d, std::slice::from_ref(&note))
        .unwrap();
    let t = reopen(&t);
    let href = rich_html(&t, &copy)
        .child("p")
        .unwrap()
        .child("a")
        .unwrap()
        .attr("href")
        .unwrap();
    let dest = href
        .strip_prefix("xap:")
        .unwrap()
        .strip_suffix(fragment)
        .unwrap();
    assert_eq!(t.entries()[dest], b"image bytes");
    assert_eq!(manifest_types(&t, dest), ["image/png"]);
    d.delete(&note).unwrap();
    assert!(!d.entries().contains_key(&path));
}

#[test]
fn regression_editing_delete_and_restore_rich_topic_reference() {
    for attr in ["href", "xhtml:href", "xlink:href"] {
        let mut d = Document::blank();
        d.xml_mut()
            .set("xmlns:xlink", "http://www.w3.org/1999/xlink");
        let root = d.root_id();
        let target = d.add(&root, false, "target").unwrap();
        let href = format!("xmind:#{target}");
        note_with_link(&mut d, &root, attr, &href, "section");
        let source = reopen(&d);
        let mut d = source.clone();
        d.delete(&target).unwrap();
        let mut d = reopen(&d);
        let link = rich_html(&d, &root).child("a").unwrap();
        assert!(link.attr(attr).is_none());
        assert_eq!(link.text(), "jump");
        d.restore_cut_branches(&root, &source, &[target]).unwrap();
        let d = reopen(&d);
        assert_eq!(
            rich_html(&d, &root).child("a").unwrap().attr(attr),
            Some(href.as_str())
        );
    }
}

#[test]
fn regression_editing_note_anchors_are_scoped_to_each_note() {
    let mut d = Document::blank();
    let root = d.root_id();
    let child = d.add(&root, false, "child").unwrap();
    for key in [&root, &child] {
        note_with_link(&mut d, key, "href", "#section", "section");
    }
    let mut t = Document::blank();
    let copied = t
        .paste_branches(&t.root_id(), &reopen(&d), &[root])
        .unwrap();
    let t = reopen(&t);
    let child = topics(t.node(&copied).unwrap(), "attached")[0]
        .attr("id")
        .unwrap();
    let mut ids = HashSet::new();
    for key in [copied.as_str(), child] {
        let html = rich_html(&t, key);
        let id = html.child("p").unwrap().attr("id").unwrap();
        assert!(ids.insert(id));
        assert_eq!(
            html.child("a").unwrap().attr("href").unwrap(),
            format!("#{id}")
        );
    }
}

#[test]
fn regression_editing_html_id_cannot_resolve_topic_link() {
    let mut d = Document::blank();
    let root = d.root_id();
    let target = d.add(&root, false, "target").unwrap();
    let note = d.add(&root, false, "note").unwrap();
    note_with_link(&mut d, &note, "href", &format!("xmind:#{target}"), &target);
    let d = reopen(&d);
    let mut t = Document::blank();
    let pasted = t
        .paste_branches(&t.root_id(), &d, std::slice::from_ref(&note))
        .unwrap();
    assert!(rich_html(&reopen(&t), &pasted)
        .child("a")
        .unwrap()
        .attr("href")
        .is_none());
    let pasted = t.paste_branches(&t.root_id(), &d, &[note, target]).unwrap();
    let t = reopen(&t);
    let html = rich_html(&t, &pasted);
    let new_target = topics(t.root(), "attached")[2].attr("id").unwrap();
    assert_ne!(html.child("p").unwrap().attr("id"), Some(new_target));
    assert_eq!(
        html.child("a").unwrap().attr("href").unwrap(),
        format!("xmind:#{new_target}")
    );
}

#[test]
fn regression_editing_literal_hash_image_opens_and_copies() {
    let mut d = Document::blank();
    let root = d.root_id();
    let path = "attachments/report#1.png";
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(4, 4)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    d.entries_mut().insert(path.into(), png.into_inner());
    find_mut(d.xml_mut(), &root)
        .unwrap()
        .ensure("xhtml:img")
        .set("xhtml:src", format!("xap:{path}"));
    let mut d = reopen(&d);
    assert_eq!(d.snapshot().images, [path]);
    d.entries_mut()
        .insert("attachments/report".into(), b"other".to_vec());
    let view = layout::compute(&d, &Typography::load().unwrap(), &HashSet::new());
    assert_eq!(view.nodes[0].images[0].0, path);
    let mut t = Document::blank();
    let pasted = t.paste_branches(&t.root_id(), &d, &[root]).unwrap();
    let t = reopen(&t);
    let name = t
        .node(&pasted)
        .unwrap()
        .child("img")
        .unwrap()
        .attr("xhtml:src")
        .unwrap()
        .strip_prefix("xap:")
        .unwrap();
    assert!(name.ends_with("report#1.png"));
    assert_eq!(t.entries()[name], d.entries()[path]);
}

#[test]
fn regression_editing_literal_hash_attachment_survives_unrelated_delete() {
    for suffix in ["", "#page=2"] {
        let mut d = Document::blank();
        let root = d.root_id();
        let note = d.add(&root, false, "note").unwrap();
        let unrelated = d.add(&root, false, "unrelated").unwrap();
        let path = "attachments/rustxmind-report#1.pdf";
        d.entries_mut().insert(path.into(), b"pdf".to_vec());
        note_with_link(
            &mut d,
            &note,
            "href",
            &format!("xap:{path}{suffix}"),
            "section",
        );
        let mut d = reopen(&d);
        d.delete(&unrelated).unwrap();
        let mut d = reopen(&d);
        assert_eq!(d.entries()[path], b"pdf");
        d.validate_cut_assets(std::slice::from_ref(&note)).unwrap();
        let mut t = Document::blank();
        let copied = t
            .paste_branches(&t.root_id(), &d, std::slice::from_ref(&note))
            .unwrap();
        let t = reopen(&t);
        let href = rich_html(&t, &copied)
            .child("a")
            .unwrap()
            .attr("href")
            .unwrap();
        assert!(href.ends_with(&format!("report#1.pdf{suffix}")));
        let dest = href
            .strip_prefix("xap:")
            .unwrap()
            .strip_suffix(suffix)
            .unwrap();
        assert_eq!(t.entries()[dest], b"pdf");
        d.delete(&note).unwrap();
        assert!(!d.entries().contains_key(path));
    }
}

#[test]
fn regression_editing_restore_only_moved_link_after_another_delete() {
    let mut d = Document::blank();
    let root = d.root_id();
    let moved = d.add(&root, false, "moved").unwrap();
    let deleted = d.add(&root, false, "deleted").unwrap();
    let dest = d.add(&root, false, "dest").unwrap();
    let html = find_mut(d.xml_mut(), &root)
        .unwrap()
        .ensure("notes")
        .ensure("html");
    for target in [&moved, &deleted, &moved] {
        let mut link = Element::new("xhtml:a");
        link.set("href", format!("xmind:#{target}"));
        link.set_text("link".into());
        html.items.push(Item::Element(link));
    }
    let source = reopen(&d);
    let mut d = source.clone();
    d.delete(&moved).unwrap();
    d.delete(&deleted).unwrap();
    find_mut(d.xml_mut(), &root)
        .unwrap()
        .child_mut("notes")
        .unwrap()
        .child_mut("html")
        .unwrap()
        .elements_mut()
        .nth(2)
        .unwrap()
        .set("href", "https://example.org/");
    d.restore_cut_branches(&dest, &source, std::slice::from_ref(&moved))
        .unwrap();
    let d = reopen(&d);
    let links = rich_html(&d, &root)
        .elements()
        .map(|e| e.attr("href"))
        .collect::<Vec<_>>();
    assert_eq!(links[0].unwrap(), format!("xmind:#{moved}"));
    assert_eq!(links[1], None);
    assert_eq!(links[2], Some("https://example.org/"));
}

#[test]
fn regression_editing_rich_style_selectors_follow_copied_ids() {
    let mut d = Document::blank();
    let root = d.root_id();
    note_with_link(&mut d, &root, "href", "#abc", "abc");
    let html = find_mut(d.xml_mut(), &root)
        .unwrap()
        .child_mut("notes")
        .unwrap()
        .child_mut("html")
        .unwrap();
    html.ensure("xhtml:style").set_text(
        "/* #abc */ #abc, p#abc:hover {color:#abc;content:'#abc'} #abcdef {color:red}".into(),
    );
    let mut t = Document::blank();
    let pasted = t
        .paste_branches(&t.root_id(), &reopen(&d), &[root])
        .unwrap();
    let t = reopen(&t);
    let html = rich_html(&t, &pasted);
    let id = html.child("p").unwrap().attr("id").unwrap();
    assert_ne!(id, "abc");
    assert_eq!(
        html.child("style").unwrap().text(),
        format!(
            "/* #abc */ #{id}, p#{id}:hover {{color:#abc;content:'#abc'}} #abcdef {{color:red}}"
        )
    );
}

fn css_attachment(inline: bool) -> (Document, String, String, String) {
    let mut d = Document::blank();
    let root = d.root_id();
    let image = d.add(&root, false, "image").unwrap();
    let note = d.add(&root, false, "note").unwrap();
    d.add_image(&image, b"shared image".to_vec()).unwrap();
    let path = d.snapshot().images[0].clone();
    let html = find_mut(d.xml_mut(), &note)
        .unwrap()
        .ensure("notes")
        .ensure("html");
    let para = html.ensure("xhtml:p");
    para.set("id", "abc");
    para.set_text("body".into());
    if inline {
        para.set("style", format!("background: URL( xap:{path}#crop )"));
    } else {
        html.ensure("xhtml:style").set_text(format!("/* url(xap:attachments/ignored) */ #abc {{background-image:url('xap:{path}#crop');content:\"url(xap:attachments/text)\"}}"));
    }
    (reopen(&d), image, note, path)
}

#[test]
fn regression_editing_css_attachment_retained_until_last_reference() {
    for inline in [false, true] {
        let (mut d, image, note, path) = css_attachment(inline);
        d.delete(&image).unwrap();
        let mut d = reopen(&d);
        assert_eq!(d.entries()[&path], b"shared image");
        assert_eq!(manifest_types(&d, &path), ["image/png"]);
        d.validate_cut_assets(std::slice::from_ref(&note)).unwrap();
        d.delete(&note).unwrap();
        assert!(!d.entries().contains_key(&path));
        assert!(manifest_types(&d, &path).is_empty());
    }
}

#[test]
fn regression_editing_copy_css_attachment_remaps_url() {
    for inline in [false, true] {
        let (mut source, _, note, path) = css_attachment(inline);
        let mut target = Document::blank();
        target
            .entries_mut()
            .insert(path.clone(), b"other image".to_vec());
        let pasted = target
            .paste_branches(&target.root_id(), &source, std::slice::from_ref(&note))
            .unwrap();
        let target = reopen(&target);
        let html = rich_html(&target, &pasted);
        let para = html.child("p").unwrap();
        let dest = target
            .entries()
            .iter()
            .find(|(_, data)| data.as_slice() == b"shared image")
            .unwrap()
            .0;
        assert_eq!(target.entries()[&path], b"other image");
        assert_eq!(manifest_types(&target, dest), ["image/png"]);
        if inline {
            assert_eq!(
                para.attr("style").unwrap(),
                format!("background: URL( xap:{dest}#crop )")
            );
        } else {
            let id = para.attr("id").unwrap();
            assert_eq!(html.child("style").unwrap().text(),format!("/* url(xap:attachments/ignored) */ #{id} {{background-image:url('xap:{dest}#crop');content:\"url(xap:attachments/text)\"}}"));
        }
        source.entries_mut().remove(&path);
        assert!(source.validate_cut_assets(&[note]).is_err());
    }
}

#[test]
fn regression_editing_fragment_cannot_be_shadowed_by_destination_filename() {
    let path = "attachments/report.pdf";
    let full = "attachments/report.pdf#page=2";
    let mut d = Document::blank();
    let root = d.root_id();
    d.entries_mut().insert(path.into(), b"source".to_vec());
    d.xml_mut()
        .set("xmlns:xlink", "http://www.w3.org/1999/xlink");
    find_mut(d.xml_mut(), &root)
        .unwrap()
        .set("xlink:href", format!("xap:{path}"));
    note_with_link(&mut d, &root, "href", &format!("xap:{full}"), "section");
    let source = reopen(&d);
    for collision in [false, true] {
        let mut target = Document::blank();
        target.entries_mut().insert(path.into(), b"source".to_vec());
        if collision {
            target
                .entries_mut()
                .insert(full.into(), b"different".to_vec());
        }
        let pasted = target
            .paste_branches(&target.root_id(), &source, std::slice::from_ref(&root))
            .unwrap();
        let t = reopen(&target);
        let base = t
            .node(&pasted)
            .unwrap()
            .attr("xlink:href")
            .unwrap()
            .strip_prefix("xap:")
            .unwrap();
        let href = rich_html(&t, &pasted)
            .child("a")
            .unwrap()
            .attr("href")
            .unwrap();
        assert_eq!(href, format!("xap:{base}#page=2"));
        assert_eq!(t.entries()[base], b"source");
        assert!(!t.entries().contains_key(href.strip_prefix("xap:").unwrap()));
        assert_eq!(base != path, collision);
        if collision {
            assert_eq!(t.entries()[full], b"different");
        }
    }
}

#[test]
fn regression_editing_css_supports_color_is_not_an_id_selector() {
    let mut d = Document::blank();
    let root = d.root_id();
    note_with_link(&mut d, &root, "href", "#abc", "abc");
    find_mut(d.xml_mut(), &root)
        .unwrap()
        .child_mut("notes")
        .unwrap()
        .child_mut("html")
        .unwrap()
        .ensure("xhtml:style")
        .set_text("@supports (color: #abc) { #abc { color: #abc } }".into());
    let mut t = Document::blank();
    let pasted = t
        .paste_branches(&t.root_id(), &reopen(&d), &[root])
        .unwrap();
    let t = reopen(&t);
    let html = rich_html(&t, &pasted);
    let id = html.child("p").unwrap().attr("id").unwrap();
    assert_ne!(id, "abc");
    assert_eq!(
        html.child("style").unwrap().text(),
        format!("@supports (color: #abc) {{ #{id} {{ color: #abc }} }}")
    );
}
fn escaped_css_attachment() -> (Document, String, String, String) {
    let mut d = Document::blank();
    let root = d.root_id();
    let other = d.add(&root, false, "other").unwrap();
    let path = "attachments/rustxmind-my image.png";
    d.entries_mut().insert(path.into(), b"image".to_vec());
    let html = find_mut(d.xml_mut(), &root)
        .unwrap()
        .ensure("notes")
        .ensure("html");
    let p = html.ensure("xhtml:p");
    p.set("id", "abc");
    p.set_text("body".into());
    html.ensure("xhtml:style")
        .set_text(r"#abc {background:url(xap:attachments/rustxmind-my\ image.png#crop)}".into());
    (reopen(&d), root, other, path.into())
}

#[test]
fn regression_editing_escaped_css_survives_unrelated_delete() {
    let (mut d, root, other, path) = escaped_css_attachment();
    d.delete(&other).unwrap();
    let d = reopen(&d);
    assert_eq!(d.entries()[&path], b"image");
    d.validate_cut_assets(&[root]).unwrap();
}

#[test]
fn regression_editing_escaped_css_paste() {
    let (mut source, root, _, _) = escaped_css_attachment();
    let html = find_mut(source.xml_mut(), &root)
        .unwrap()
        .child_mut("notes")
        .unwrap()
        .child_mut("html")
        .unwrap();
    html.child_mut("p").unwrap().set(
        "style",
        r"background:url('xap:attachments/rustxmind-my\20 image.png')",
    );
    let mut target = Document::blank();
    let key = target
        .paste_branches(&target.root_id(), &source, &[root])
        .unwrap();
    let target = reopen(&target);
    let dest = target
        .entries()
        .iter()
        .find(|(_, v)| v.as_slice() == b"image")
        .unwrap()
        .0;
    let html = rich_html(&target, &key);
    assert!(html
        .child("style")
        .unwrap()
        .text()
        .contains(&format!("url(xap:{}#crop)", dest.replace(' ', r"\ "))));
    assert_eq!(
        html.child("p").unwrap().attr("style").unwrap(),
        format!("background:url('xap:{dest}')")
    );
    target.validate_cut_assets(&[key]).unwrap();
}

#[test]
fn regression_editing_css_local_fragment_tracks_svg_id() {
    let (mut source, root, _, _) = escaped_css_attachment();
    let html = find_mut(source.xml_mut(), &root)
        .unwrap()
        .child_mut("notes")
        .unwrap()
        .child_mut("html")
        .unwrap();
    let svg = html.ensure("svg");
    svg.set("xmlns", "http://www.w3.org/2000/svg");
    svg.ensure("filter").set("id", "shadow");
    html.child_mut("style")
        .unwrap()
        .set_text("#abc {filter:url(#shadow);color:#abc;content:'url(#shadow)'}".into());
    html.child_mut("p")
        .unwrap()
        .set("style", "filter:url('#shadow');mask:url(other.svg#shadow)");
    let mut target = Document::blank();
    let key = target
        .paste_branches(&target.root_id(), &reopen(&source), &[root])
        .unwrap();
    let target = reopen(&target);
    let html = rich_html(&target, &key);
    let id = html
        .child("svg")
        .unwrap()
        .child("filter")
        .unwrap()
        .attr("id")
        .unwrap();
    assert_ne!(id, "shadow");
    let p = html.child("p").unwrap();
    let selector = p.attr("id").unwrap();
    assert_eq!(
        html.child("style").unwrap().text(),
        format!("#{selector} {{filter:url(#{id});color:#abc;content:'url(#shadow)'}}")
    );
    assert_eq!(
        p.attr("style").unwrap(),
        format!("filter:url('#{id}');mask:url(other.svg#shadow)")
    );
}

fn root_note_html_mut(d: &mut Document) -> &mut Element {
    let id = d.root_id();
    find_mut(d.xml_mut(), &id)
        .unwrap()
        .child_mut("notes")
        .unwrap()
        .child_mut("html")
        .unwrap()
}
#[test]
fn regression_editing_css_url_comments_preserve_attachment() {
    let (mut d, root, other, path) = escaped_css_attachment();
    root_note_html_mut(&mut d)
        .child_mut("style")
        .unwrap()
        .set_text(format!(
            "#abc {{background:url('xap:{path}' /* texture */)}}"
        ));
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let d = reopen(&d);
    assert_eq!(d.entries()[&path], b"image");
    let mut target = Document::blank();
    let key = target
        .paste_branches(&target.root_id(), &d, &[root])
        .unwrap();
    let target = reopen(&target);
    let dest = target
        .entries()
        .iter()
        .find(|(_, bytes)| bytes.as_slice() == b"image")
        .unwrap()
        .0;
    let css = rich_html(&target, &key).child("style").unwrap().text();
    assert!(css.contains(&format!("url('xap:{dest}' /* texture */)")));
}
#[test]
fn regression_editing_svg_paint_tracks_copied_gradient() {
    let (mut d, root, _, _) = escaped_css_attachment();
    let svg = root_note_html_mut(&mut d).ensure("svg");
    svg.set("xmlns", "http://www.w3.org/2000/svg");
    svg.ensure("defs")
        .ensure("linearGradient")
        .set("id", "paint");
    svg.ensure("rect").set("fill", "url(#paint)");
    let mut t = Document::blank();
    let k = t
        .paste_branches(&t.root_id(), &reopen(&d), &[root])
        .unwrap();
    let t = reopen(&t);
    let svg = rich_html(&t, &k).child("svg").unwrap();
    let id = svg
        .child("defs")
        .unwrap()
        .child("linearGradient")
        .unwrap()
        .attr("id")
        .unwrap();
    assert_ne!(id, "paint");
    assert_eq!(
        svg.child("rect").unwrap().attr("fill").unwrap(),
        format!("url(#{id})")
    );
}
#[test]
fn regression_editing_external_image_is_not_an_attachment() {
    let (mut d, root, _, _) = escaped_css_attachment();
    root_note_html_mut(&mut d)
        .ensure("xhtml:img")
        .set("src", "https://example.org/img.png");
    let d = reopen(&d);
    let mut t = Document::blank();
    d.validate_cut_assets(std::slice::from_ref(&root)).unwrap();
    let k = t.paste_branches(&t.root_id(), &d, &[root]).unwrap();
    let t = reopen(&t);
    assert_eq!(
        rich_html(&t, &k).child("img").unwrap().attr("src"),
        Some("https://example.org/img.png")
    );
}
#[test]
fn regression_editing_escaped_selector_tracks_copied_anchor() {
    let (mut d, root, _, _) = escaped_css_attachment();
    root_note_html_mut(&mut d)
        .child_mut("p")
        .unwrap()
        .set("id", "note:1");
    root_note_html_mut(&mut d)
        .child_mut("style")
        .unwrap()
        .set_text(r"#note\:1, #note\3a 1:hover {color:red}".into());
    let mut t = Document::blank();
    let k = t
        .paste_branches(&t.root_id(), &reopen(&d), &[root])
        .unwrap();
    let t = reopen(&t);
    let h = rich_html(&t, &k);
    let id = h.child("p").unwrap().attr("id").unwrap();
    assert_eq!(
        h.child("style").unwrap().text(),
        format!("#{id}, #{id}:hover {{color:red}}")
    );
}

#[test]
fn regression_editing_image_set_keeps_and_remaps_attachments() {
    for function in ["image-set", "-webkit-image-set"] {
        let (mut d, root, other, path) = escaped_css_attachment();
        root_note_html_mut(&mut d).child_mut("style").unwrap().set_text(format!("#abc {{background-image:{function}('xap:{path}' type(\"image/png\") 1x, url(https://example.org/b.png) 2x)}}"));
        let mut d = reopen(&d);
        d.delete(&other).unwrap();
        let d = reopen(&d);
        assert_eq!(d.entries()[&path], b"image");
        let mut t = Document::blank();
        let key = t.paste_branches(&t.root_id(), &d, &[root]).unwrap();
        let t = reopen(&t);
        let dest = t
            .entries()
            .iter()
            .find(|(_, v)| v.as_slice() == b"image")
            .unwrap()
            .0;
        assert!(rich_html(&t, &key)
            .child("style")
            .unwrap()
            .text()
            .contains(&format!(
            "{function}('xap:{dest}' type(\"image/png\") 1x, url(https://example.org/b.png) 2x)"
        )));
    }
}

#[test]
fn regression_editing_srcset_keeps_and_remaps_attachments() {
    let (mut d, root, other, path) = escaped_css_attachment();
    let high = "attachments/rustxmind-high.png";
    d.entries_mut().insert(high.into(), b"high".to_vec());
    let img = root_note_html_mut(&mut d).ensure("xhtml:img");
    img.set("src", format!("xap:{path}"));
    img.set(
        "srcset",
        format!("data:image/png;base64,AAAA 1x, xap:{high} 2x, https://example.org/a 3x"),
    );
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let mut d = reopen(&d);
    assert_eq!(d.entries()[high], b"high");
    let mut t = Document::blank();
    let key = t
        .paste_branches(&t.root_id(), &d, std::slice::from_ref(&root))
        .unwrap();
    let t = reopen(&t);
    let dest = t
        .entries()
        .iter()
        .find(|(_, v)| v.as_slice() == b"high")
        .unwrap()
        .0;
    assert_eq!(
        rich_html(&t, &key)
            .child("img")
            .unwrap()
            .attr("srcset")
            .unwrap(),
        format!("data:image/png;base64,AAAA 1x, xap:{dest} 2x, https://example.org/a 3x")
    );
    d.entries_mut().remove(high);
    assert!(d.validate_cut_assets(&[root]).is_err());
}

fn styled_map(weight: &str) -> Document {
    let mut d = Document::blank();
    let root = d.root_id();
    let child = d.add(&root, false, "child").unwrap();
    for key in [root, child] {
        find_mut(d.xml_mut(), &key)
            .unwrap()
            .set("style-id", "shared");
    }
    d.entries_mut().insert("styles.xml".into(),format!(r#"<xmap-styles xmlns="urn:xmind:xmap:xmlns:style:2.0" xmlns:fo="http://www.w3.org/1999/XSL/Format" version="2.0"><styles type="user"><style id="shared" type="topic"><topic-properties fo:font-weight="{weight}"/></style><style id="unused" type="topic"/></styles></xmap-styles>"#).into_bytes());
    reopen(&d)
}

fn style_weight<'a>(styles: &'a Element, key: &str) -> Option<&'a str> {
    styles
        .child("styles")?
        .elements()
        .find(|e| e.attr("id") == Some(key))?
        .child("topic-properties")?
        .attr("fo:font-weight")
}

#[test]
fn regression_editing_paste_imports_referenced_styles() {
    let source = styled_map("bold");
    let mut target = Document::blank();
    target.entries_mut().remove("styles.xml");
    let key = target
        .paste_branches(&target.root_id(), &source, &[source.root_id()])
        .unwrap();
    let target = reopen(&target);
    let styles = Element::parse(&target.entries()["styles.xml"]).unwrap();
    let id = target.node(&key).unwrap().attr("style-id").unwrap();
    assert_eq!(style_weight(&styles, id), Some("bold"));
    assert_eq!(styles.child("styles").unwrap().elements().count(), 1);
    assert_eq!(manifest_types(&target, "styles.xml"), ["text/xml"]);
}

#[test]
fn regression_editing_paste_style_collision_keeps_both_definitions() {
    let source = styled_map("bold");
    let mut target = styled_map("normal");
    let key = target
        .paste_branches(&target.root_id(), &source, &[source.root_id()])
        .unwrap();
    let target = reopen(&target);
    let styles = Element::parse(&target.entries()["styles.xml"]).unwrap();
    assert_eq!(target.root().attr("style-id"), Some("shared"));
    assert_eq!(style_weight(&styles, "shared"), Some("normal"));
    let pasted = target.node(&key).unwrap();
    let id = pasted.attr("style-id").unwrap();
    assert_ne!(id, "shared");
    assert_eq!(style_weight(&styles, id), Some("bold"));
    assert_eq!(topics(pasted, "attached")[0].attr("style-id"), Some(id));
}

#[test]
fn regression_editing_cut_checks_inherited_style_attachments() {
    let mut doc = styled_map("bold");
    let key = topics(doc.root(), "attached")[0]
        .attr("id")
        .unwrap()
        .to_owned();
    let mut styles = Element::parse(&doc.entries()["styles.xml"]).unwrap();
    let group = styles.child_mut("styles").unwrap();
    let mut base = Element::new("style");
    base.set("id", "base");
    base.ensure("topic-properties")
        .set("style", "background:url(xap:attachments/missing.png)");
    group.items.push(Item::Element(base));
    doc.entries_mut()
        .insert("styles.xml".into(), styles.bytes());
    doc.validate_cut_assets(std::slice::from_ref(&key)).unwrap();
    styles
        .child_mut("styles")
        .unwrap()
        .child_mut("style")
        .unwrap()
        .set("parent-style-id", "base");
    doc.entries_mut()
        .insert("styles.xml".into(), styles.bytes());
    let mut doc = reopen(&doc);
    let error = doc
        .validate_cut_assets(std::slice::from_ref(&key))
        .unwrap_err();
    assert!(error.to_string().contains("attachments/missing.png"));
    doc.entries_mut()
        .insert("attachments/missing.png".into(), b"image".to_vec());
    doc.validate_cut_assets(&[key]).unwrap();
}

#[test]
fn regression_editing_escaped_css_functions_keep_and_move_images() {
    for function in [r"u\72l", r"\75 rl", r"image-\73 et", r"-webkit-\69mage-set"] {
        let (mut doc, root, other, path) = escaped_css_attachment();
        root_note_html_mut(&mut doc)
            .child_mut("style")
            .unwrap()
            .set_text(format!(
                "#abc {{background-image:{function}('xap:{path}')}}"
            ));
        let mut doc = reopen(&doc);
        doc.delete(&other).unwrap();
        let doc = reopen(&doc);
        assert_eq!(doc.entries()[&path], b"image");
        let mut target = Document::blank();
        let key = target
            .paste_branches(&target.root_id(), &doc, &[root])
            .unwrap();
        let target = reopen(&target);
        let dest = target
            .entries()
            .iter()
            .find(|(_, v)| v.as_slice() == b"image")
            .unwrap()
            .0;
        let css = rich_html(&target, &key).child("style").unwrap().text();
        assert!(css.contains(&format!("{function}('xap:{dest}')")));
    }
}

#[test]
fn regression_editing_same_tab_paste_restores_styles_after_undo() {
    let source = styled_map("bold");
    let mut doc = Document::blank();
    let before = doc.clone();
    let pasted = doc
        .paste_branches(&doc.root_id(), &source, &[source.root_id()])
        .unwrap();
    let clipboard = doc.clone();
    // Undo replaces the entire document, leaving the clipboard snapshot intact.
    doc = before;
    let key = doc
        .copy_within_document(&doc.root_id(), &clipboard, &[pasted])
        .unwrap();
    let doc = reopen(&doc);
    let id = doc.node(&key).unwrap().attr("style-id").unwrap();
    let styles = Element::parse(&doc.entries()["styles.xml"]).unwrap();
    assert_eq!(style_weight(&styles, id), Some("bold"));
}

#[test]
fn regression_editing_unresolved_styles_do_not_bind_to_target() {
    for missing_file in [true, false] {
        let mut source = styled_map("bold");
        if missing_file {
            source.entries_mut().remove("styles.xml");
        } else {
            source.entries_mut().insert(
                "styles.xml".into(),
                Document::blank().entries()["styles.xml"].clone(),
            );
        }
        let source = reopen(&source);
        let mut target = styled_map("normal");
        let old_styles = target.entries()["styles.xml"].clone();
        let key = target
            .paste_branches(&target.root_id(), &source, &[source.root_id()])
            .unwrap();
        let target = reopen(&target);
        assert_eq!(target.root().attr("style-id"), Some("shared"));
        assert_eq!(target.entries()["styles.xml"], old_styles);
        let pasted = target.node(&key).unwrap();
        assert_eq!(pasted.attr("style-id"), None);
        assert_eq!(topics(pasted, "attached")[0].attr("style-id"), None);
    }
}

#[test]
fn regression_editing_import_keeps_and_remaps_nested_css() {
    let (mut d, root, other, path) = escaped_css_attachment();
    let sheet = "attachments/rustxmind-custom.css";
    d.entries_mut().insert(
        sheet.into(),
        format!("p {{background:url('xap:{path}')}}").into_bytes(),
    );
    root_note_html_mut(&mut d)
        .child_mut("style")
        .unwrap()
        .set_text(format!("@import /* local */ \"xap:{sheet}\" screen;"));
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let mut d = reopen(&d);
    assert!(d.entries().contains_key(sheet));
    assert_eq!(d.entries()[&path], b"image");
    let mut target = Document::blank();
    target
        .entries_mut()
        .insert(sheet.into(), b"existing".to_vec());
    let key = target
        .paste_branches(&target.root_id(), &d, std::slice::from_ref(&root))
        .unwrap();
    let target = reopen(&target);
    let css = rich_html(&target, &key).child("style").unwrap().text();
    let dest = css
        .strip_prefix("@import /* local */ \"xap:")
        .unwrap()
        .strip_suffix("\" screen;")
        .unwrap();
    assert_eq!(target.entries()[sheet], b"existing");
    let image = target
        .entries()
        .iter()
        .find(|(_, v)| v.as_slice() == b"image")
        .unwrap()
        .0;
    assert_eq!(
        target.entries()[dest],
        format!("p {{background:url('xap:{image}')}}").as_bytes()
    );
    d.entries_mut().remove(&path);
    assert!(d.validate_cut_assets(&[root]).is_err());
}

#[test]
fn regression_editing_object_data_keeps_and_remaps_attachment() {
    let (mut d, root, other, _) = escaped_css_attachment();
    let path = "attachments/rustxmind-file.pdf";
    d.entries_mut().insert(path.into(), b"content".to_vec());
    root_note_html_mut(&mut d)
        .ensure("xhtml:object")
        .set("data", format!("xap:{path}#page=2"));
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let mut d = reopen(&d);
    assert_eq!(d.entries()[path], b"content");
    let mut target = Document::blank();
    let key = target
        .paste_branches(&target.root_id(), &d, std::slice::from_ref(&root))
        .unwrap();
    let target = reopen(&target);
    let dest = target
        .entries()
        .iter()
        .find(|(_, v)| v.as_slice() == b"content")
        .unwrap()
        .0;
    assert_eq!(
        rich_html(&target, &key)
            .child("object")
            .unwrap()
            .attr("data")
            .unwrap(),
        format!("xap:{dest}#page=2")
    );
    d.entries_mut().remove(path);
    assert!(d.validate_cut_assets(&[root]).is_err());
}

#[test]
fn regression_editing_import_preserves_unresolved_target_styles() {
    let source = styled_map("bold");
    let mut target = styled_map("normal");
    target.entries_mut().remove("styles.xml");
    let mut target = reopen(&target);
    let key = target
        .paste_branches(&target.root_id(), &source, &[source.root_id()])
        .unwrap();
    let target = reopen(&target);
    let styles = Element::parse(&target.entries()["styles.xml"]).unwrap();
    let added = target.node(&key).unwrap().attr("style-id").unwrap();
    assert_eq!(target.root().attr("style-id"), Some("shared"));
    assert_ne!(added, "shared");
    assert_eq!(style_weight(&styles, added), Some("bold"));
    assert_eq!(style_weight(&styles, "shared"), None);
}

#[test]
fn regression_editing_repeated_paste_reuses_then_releases_imported_styles() {
    let source = styled_map("bold");
    let mut target = styled_map("normal");
    for _ in 0..5 {
        let first = target
            .paste_branches(&target.root_id(), &source, &[source.root_id()])
            .unwrap();
        let second = target
            .paste_branches(&target.root_id(), &source, &[source.root_id()])
            .unwrap();
        let id = target
            .node(&first)
            .unwrap()
            .attr("style-id")
            .unwrap()
            .to_owned();
        assert_eq!(
            target.node(&second).unwrap().attr("style-id"),
            Some(id.as_str())
        );
        target.delete(&first).unwrap();
        let styles = Element::parse(&target.entries()["styles.xml"]).unwrap();
        assert_eq!(style_weight(&styles, &id), Some("bold"));
        target.delete(&second).unwrap();
    }
    let target = reopen(&target);
    let styles = Element::parse(&target.entries()["styles.xml"]).unwrap();
    assert_eq!(style_weight(&styles, "shared"), Some("normal"));
    assert_eq!(styles.child("styles").unwrap().elements().count(), 2);
}

fn imported_note_sheet(sheet: &str, body: &str) -> (Document, String, String) {
    let (mut d, root, other, _) = escaped_css_attachment();
    d.entries_mut()
        .insert(sheet.into(), body.as_bytes().to_vec());
    d.entries_mut().insert(
        "attachments/rustxmind-bg.png".into(),
        b"background".to_vec(),
    );
    root_note_html_mut(&mut d)
        .child_mut("style")
        .unwrap()
        .set_text(format!("@import \"xap:{sheet}\";"));
    (reopen(&d), root, other)
}
fn check_sheet_background(sheet: &str, url: &str) {
    let (mut d, root, other) = imported_note_sheet(sheet, &format!("p {{background:url({url})}}"));
    d.delete(&other).unwrap();
    let d = reopen(&d);
    assert!(d.entries().contains_key(sheet));
    assert!(d.entries().contains_key("attachments/rustxmind-bg.png"));
    let mut target = Document::blank();
    let key = target
        .paste_branches(&target.root_id(), &d, &[root])
        .unwrap();
    let target = reopen(&target);
    let text = rich_html(&target, &key).child("style").unwrap().text();
    let dest = text
        .strip_prefix("@import \"xap:")
        .unwrap()
        .strip_suffix("\";")
        .unwrap();
    assert_eq!(manifest_types(&target, dest), ["text/css"]);
    let image = target
        .entries()
        .iter()
        .find(|(_, bytes)| bytes.as_slice() == b"background")
        .unwrap()
        .0;
    assert!(String::from_utf8_lossy(&target.entries()[dest]).contains(&format!("url(xap:{image})")));
}

#[test]
fn regression_editing_relative_sheet_image() {
    check_sheet_background("attachments/rustxmind-main.css", "./rustxmind-bg.png");
    check_sheet_background("attachments/css/main.css", "../rustxmind-bg.png");
}

#[test]
fn regression_editing_extensionless_import() {
    check_sheet_background(
        "attachments/rustxmind-main",
        "xap:attachments/rustxmind-bg.png",
    );
}

#[test]
fn regression_editing_imported_selector_tracks_note() {
    let (s, root, _) = imported_note_sheet("attachments/rustxmind-main.css", "#abc {color:red}");
    let mut t = s.clone();
    let k = t.paste_branches(&t.root_id(), &s, &[root]).unwrap();
    let t = reopen(&t);
    let h = rich_html(&t, &k);
    let id = h.child("p").unwrap().attr("id").unwrap();
    let text = h.child("style").unwrap().text();
    let dest = text
        .strip_prefix("@import \"xap:")
        .unwrap()
        .strip_suffix("\";")
        .unwrap();
    let css = String::from_utf8_lossy(&t.entries()[dest]);
    assert_ne!(id, "abc");
    assert!(css.contains(&format!("#{id}")), "{css} id={id}");
    assert_eq!(
        t.entries()["attachments/rustxmind-main.css"],
        b"#abc {color:red}"
    );
}

#[test]
fn regression_editing_reuse_style_and_resource() {
    let mut s = styled_map("bold");
    let mut styles = Element::parse(&s.entries()["styles.xml"]).unwrap();
    styles
        .child_mut("styles")
        .unwrap()
        .child_mut("style")
        .unwrap()
        .child_mut("topic-properties")
        .unwrap()
        .set("style", "background:url(xap:attachments/rustxmind-bg.png)");
    s.entries_mut().insert("styles.xml".into(), styles.bytes());
    s.entries_mut().insert(
        "attachments/rustxmind-bg.png".into(),
        b"background".to_vec(),
    );
    let s = reopen(&s);
    let mut t = Document::blank();
    for _ in 0..3 {
        t.paste_branches(&t.root_id(), &s, &[s.root_id()]).unwrap();
    }
    let t = reopen(&t);
    let styles = Element::parse(&t.entries()["styles.xml"]).unwrap();
    let count = styles.child("styles").unwrap().elements().count();
    let images = t
        .entries()
        .values()
        .filter(|e| e.as_slice() == b"background")
        .count();
    assert_eq!((count, images), (1, 1));
}

#[test]
fn regression_editing_non_utf8_downloadable_css() {
    let mut d = Document::blank();
    let root = d.root_id();
    let key = d.add(&root, false, "file").unwrap();
    d.entries_mut()
        .insert("attachments/legacy.css".into(), b"/* \xe9 */".to_vec());
    find_mut(d.xml_mut(), &key)
        .unwrap()
        .set("href", "xap:attachments/legacy.css");
    let d = reopen(&d);
    let mut t = Document::blank();
    d.validate_cut_assets(std::slice::from_ref(&key)).unwrap();
    let pasted = t.paste_branches(&t.root_id(), &d, &[key]).unwrap();
    let t = reopen(&t);
    let file = t
        .node(&pasted)
        .unwrap()
        .attr("href")
        .unwrap()
        .strip_prefix("xap:")
        .unwrap();
    assert_eq!(t.entries()[file], b"/* \xe9 */");
}

#[test]
fn regression_editing_link_stylesheet_preserves_dependencies() {
    let sheet = "attachments/rustxmind-main.css";
    let (mut d, root, other) = imported_note_sheet(
        sheet,
        "p {background:url(xap:attachments/rustxmind-bg.png)}",
    );
    let h = root_note_html_mut(&mut d);
    h.child_mut("style").unwrap().set_text("".into());
    let link = h.ensure("xhtml:link");
    link.set("rel", "alternate StyleSheet");
    link.set("href", format!("xap:{sheet}"));
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let d = reopen(&d);
    assert!(d.entries().contains_key(sheet));
    assert!(d.entries().contains_key("attachments/rustxmind-bg.png"));
    let mut t = Document::blank();
    let k = t
        .paste_branches(&t.root_id(), &d, std::slice::from_ref(&root))
        .unwrap();
    let t = reopen(&t);
    let path = rich_html(&t, &k)
        .child("link")
        .unwrap()
        .attr("href")
        .unwrap()
        .strip_prefix("xap:")
        .unwrap();
    let image = t
        .entries()
        .iter()
        .find(|(_, b)| b.as_slice() == b"background")
        .unwrap()
        .0;
    assert!(String::from_utf8_lossy(&t.entries()[path]).contains(image));
    let mut broken = d.clone();
    broken.entries_mut().remove("attachments/rustxmind-bg.png");
    assert!(broken.validate_cut_assets(&[root]).is_err());
}

#[test]
fn regression_editing_css_download_isolated_from_rendering() {
    let sheet = "attachments/rustxmind-main.css";
    for body in ["#abc {color:red}", "p {background:url(./rustxmind-bg.png)}"] {
        let (mut d, root, _) = imported_note_sheet(sheet, body);
        root_note_html_mut(&mut d)
            .ensure("xhtml:a")
            .set("href", format!("xap:{sheet}"));
        let d = reopen(&d);
        let mut t = Document::blank();
        let k = t.paste_branches(&t.root_id(), &d, &[root]).unwrap();
        let t = reopen(&t);
        let h = rich_html(&t, &k);
        let path = h
            .child("a")
            .unwrap()
            .attr("href")
            .unwrap()
            .strip_prefix("xap:")
            .unwrap();
        assert_eq!(t.entries()[path], body.as_bytes());
        let text = h.child("style").unwrap().text();
        let rendered = text
            .strip_prefix("@import \"xap:")
            .unwrap()
            .strip_suffix("\";")
            .unwrap();
        assert_ne!(path, rendered);
        assert_ne!(t.entries()[rendered], body.as_bytes());
    }
}

#[test]
fn regression_editing_srcset_reuse_with_space() {
    let mut s = Document::blank();
    let root = s.root_id();
    s.entries_mut()
        .insert("attachments/rustxmind-a.png".into(), b"image".to_vec());
    find_mut(s.xml_mut(), &root)
        .unwrap()
        .ensure("notes")
        .ensure("html")
        .ensure("xhtml:img")
        .set("srcset", "xap:attachments/rustxmind-a.png 2x");
    let s = reopen(&s);
    s.validate_cut_assets(std::slice::from_ref(&root)).unwrap();
    let (mut t, _, other, path) = escaped_css_attachment();
    let key = t.paste_branches(&t.root_id(), &s, &[root]).unwrap();
    let mut t = reopen(&t);
    let val = rich_html(&t, &key)
        .child("img")
        .unwrap()
        .attr("srcset")
        .unwrap()
        .to_string();
    let cut = t.validate_cut_assets(std::slice::from_ref(&key));
    root_note_html_mut(&mut t)
        .child_mut("style")
        .unwrap()
        .set_text("".into());
    t.delete(&other).unwrap();
    let t = reopen(&t);
    cut.unwrap();
    assert_eq!(val, "xap:attachments/rustxmind-my%20image.png 2x");
    assert_eq!(t.entries()[&path], b"image");
    t.validate_cut_assets(&[key]).unwrap();
}

#[test]
fn regression_editing_percent_encoded_css_path() {
    for literal in [false, true] {
        let (mut d, root, other, path) = escaped_css_attachment();
        let encoded = "attachments/rustxmind-my%20image.png";
        if literal {
            d.entries_mut().insert(encoded.into(), b"literal".to_vec());
        }
        let sheet = "attachments/rustxmind-main.css";
        d.entries_mut().insert(
            sheet.into(),
            b"p {background:url(./rustxmind-my%20image.png)}".to_vec(),
        );
        root_note_html_mut(&mut d)
            .child_mut("style")
            .unwrap()
            .set_text(format!("@import \"xap:{sheet}\";"));
        let mut d = reopen(&d);
        d.delete(&other).unwrap();
        let d = reopen(&d);
        assert!(d.entries().contains_key(sheet));
        assert_eq!(d.entries().contains_key(&path), !literal);
        assert_eq!(d.entries().contains_key(encoded), literal);
        d.validate_cut_assets(&[root]).unwrap();
    }
}

#[test]
fn regression_editing_local_copy_preserves_css_url_spelling() {
    let (mut d, root, other, _) = escaped_css_attachment();
    d.entries_mut().insert(
        "attachments/rustxmind-main.css".into(),
        b"p {background:url(./rustxmind-my%20image.png)}".to_vec(),
    );
    root_note_html_mut(&mut d)
        .child_mut("style")
        .unwrap()
        .set_text("@import 'xap:attachments/rustxmind-main.css';".into());
    let mut d = reopen(&d);
    let s = d.clone();
    let key = d.copy_within_document(&other, &s, &[root]).unwrap();
    let d = reopen(&d);
    assert_eq!(
        d.entries()["attachments/rustxmind-main.css"],
        s.entries()["attachments/rustxmind-main.css"]
    );
    assert_eq!(
        rich_html(&d, &key).child("style").unwrap().text(),
        "@import 'xap:attachments/rustxmind-main.css';"
    );
}

#[test]
fn regression_editing_stylesheet_query_preserves_image() {
    let sheet = "attachments/rustxmind-main.css";
    let (mut doc, root, other) =
        imported_note_sheet(sheet, "p {background:url(./rustxmind-bg.png?v=1#crop)}");
    doc.delete(&other).unwrap();
    let doc = reopen(&doc);
    assert!(doc.entries().contains_key("attachments/rustxmind-bg.png"));
    doc.validate_cut_assets(std::slice::from_ref(&root))
        .unwrap();
    let mut target = Document::blank();
    target
        .paste_branches(&target.root_id(), &doc, &[root])
        .unwrap();
    let target = reopen(&target);
    let image = target
        .entries()
        .iter()
        .find(|(_, v)| v.as_slice() == b"background")
        .unwrap()
        .0;
    let expected = format!("p {{background:url(xap:{image}?v=1#crop)}}");
    assert!(target
        .entries()
        .values()
        .any(|bytes| bytes == expected.as_bytes()));
    let (mut literal, _, other) =
        imported_note_sheet(sheet, "p {background:url(./rustxmind-bg.png?v=1)}");
    let path = "attachments/rustxmind-bg.png?v=1";
    literal
        .entries_mut()
        .insert(path.into(), b"literal".to_vec());
    let mut literal = reopen(&literal);
    literal.delete(&other).unwrap();
    assert_eq!(literal.entries()[path], b"literal");
    assert!(!literal
        .entries()
        .contains_key("attachments/rustxmind-bg.png"));
}

#[test]
fn regression_editing_srcset_trailing_comma_survives_paste() {
    let mut s = Document::blank();
    let root = s.root_id();
    s.entries_mut()
        .insert("attachments/rustxmind-a.png,".into(), b"image".to_vec());
    find_mut(s.xml_mut(), &root)
        .unwrap()
        .ensure("notes")
        .ensure("html")
        .ensure("xhtml:img")
        .set("srcset", "xap:attachments/rustxmind-a.png%2C 2x");
    let s = reopen(&s);
    s.validate_cut_assets(std::slice::from_ref(&root)).unwrap();
    let mut t = Document::blank();
    let tr = t.root_id();
    let other = t.add(&tr, false, "other").unwrap();
    let key = t.paste_branches(&tr, &s, &[root]).unwrap();
    let mut t = reopen(&t);
    let val = rich_html(&t, &key)
        .child("img")
        .unwrap()
        .attr("srcset")
        .unwrap()
        .to_string();
    t.validate_cut_assets(std::slice::from_ref(&key)).unwrap();
    t.delete(&other).unwrap();
    let t = reopen(&t);
    assert!(val.ends_with(".png%2C 2x"));
    assert!(t.entries().values().any(|v| v.as_slice() == b"image"));
    t.validate_cut_assets(&[key]).unwrap();
}

#[test]
fn regression_editing_reuses_identical_imported_css() {
    for nested in [false, true] {
        let body = "p {color:red}";
        let (mut source, root, _) = imported_note_sheet(
            "attachments/rustxmind-main.css",
            if nested {
                "@import './child.css';"
            } else {
                body
            },
        );
        if nested {
            source
                .entries_mut()
                .insert("attachments/child.css".into(), body.as_bytes().to_vec());
        }
        let source = reopen(&source);
        let mut target = Document::blank();
        let mut pasted = Vec::new();
        for _ in 0..3 {
            let key = target
                .paste_branches(&target.root_id(), &source, std::slice::from_ref(&root))
                .unwrap();
            target = reopen(&target);
            pasted.push(key);
            target.validate_cut_assets(&pasted).unwrap();
        }
        assert_eq!(
            target
                .entries()
                .values()
                .filter(|v| v.as_slice() == body.as_bytes())
                .count(),
            1
        );
        assert_eq!(
            target
                .entries()
                .keys()
                .filter(|name| name.ends_with(".css"))
                .count(),
            if nested { 2 } else { 1 }
        );
        let first = pasted.pop().unwrap();
        target.delete(&first).unwrap();
        reopen(&target).validate_cut_assets(&pasted).unwrap();
    }
}

#[test]
fn regression_editing_encoded_hash_with_query_survives_paste_and_delete() {
    let (mut source, root, _, _) = escaped_css_attachment();
    let path = "attachments/rustxmind-icon#dark.png";
    source.entries_mut().insert(path.into(), b"dark".to_vec());
    root_note_html_mut(&mut source)
        .child_mut("style")
        .unwrap()
        .set_text("p {background:url(xap:attachments/rustxmind-icon%23dark.png?v=1#crop)}".into());
    let source = reopen(&source);
    source
        .validate_cut_assets(std::slice::from_ref(&root))
        .unwrap();
    let mut target = Document::blank();
    let parent = target.root_id();
    let other = target.add(&parent, false, "other").unwrap();
    let key = target.paste_branches(&parent, &source, &[root]).unwrap();
    let mut target = reopen(&target);
    let css = rich_html(&target, &key).child("style").unwrap().text();
    assert!(css.contains("icon%23dark.png?v=1#crop"));
    target
        .validate_cut_assets(std::slice::from_ref(&key))
        .unwrap();
    target.delete(&other).unwrap();
    let target = reopen(&target);
    target.validate_cut_assets(&[key]).unwrap();
    assert!(target.entries().values().any(|v| v.as_slice() == b"dark"));
}

#[test]
fn regression_editing_inline_relative_css_keeps_and_remaps_image() {
    for inline in [true, false] {
        let (mut doc, root, other, path) = escaped_css_attachment();
        let html = root_note_html_mut(&mut doc);
        let css = format!("background:url('./{path}')");
        if inline {
            html.child_mut("style").unwrap().set_text(String::new());
            html.child_mut("p").unwrap().set("style", css);
        } else {
            html.child_mut("style")
                .unwrap()
                .set_text(format!("p {{{css}}}"));
        }
        let mut doc = reopen(&doc);
        doc.delete(&other).unwrap();
        let mut doc = reopen(&doc);
        assert_eq!(doc.entries()[&path], b"image");
        let mut target = Document::blank();
        let key = target
            .paste_branches(&target.root_id(), &doc, std::slice::from_ref(&root))
            .unwrap();
        let target = reopen(&target);
        let dest = target
            .entries()
            .iter()
            .find(|(_, bytes)| bytes.as_slice() == b"image")
            .unwrap()
            .0;
        let html = rich_html(&target, &key);
        let css = if inline {
            html.child("p").unwrap().attr("style").unwrap().to_owned()
        } else {
            html.child("style").unwrap().text()
        };
        assert!(css.contains(&format!("url('xap:{dest}')")));
        doc.entries_mut().remove(&path);
        assert!(doc.validate_cut_assets(&[root]).is_err());
    }
}

#[test]
fn regression_editing_shared_srcset_and_css_query_copy_locally() {
    let (mut doc, root, other, path) = escaped_css_attachment();
    let sheet = "attachments/rustxmind-main.css";
    let css = b"p {background:url(./rustxmind-my%20image.png?v=1)}";
    doc.entries_mut().insert(sheet.into(), css.to_vec());
    let html = root_note_html_mut(&mut doc);
    html.child_mut("style")
        .unwrap()
        .set_text(format!("@import 'xap:{sheet}';"));
    let srcset = "xap:attachments/rustxmind-my%20image.png 2x";
    html.ensure("xhtml:img").set("srcset", srcset);
    let mut doc = reopen(&doc);
    let snapshot = doc.clone();
    let key = doc
        .copy_within_document(&other, &snapshot, &[root])
        .unwrap();
    let doc = reopen(&doc);
    assert_eq!(doc.entries()[sheet], css);
    assert_eq!(doc.entries()[&path], b"image");
    assert_eq!(
        rich_html(&doc, &key).child("img").unwrap().attr("srcset"),
        Some(srcset)
    );
    doc.validate_cut_assets(&[key]).unwrap();
}

#[test]
fn regression_editing_css_reuse_preserves_query_and_avoids_shadowing() {
    let (mut source, root, _) =
        imported_note_sheet("attachments/rustxmind-main.css", "p {color:red}");
    root_note_html_mut(&mut source)
        .child_mut("style")
        .unwrap()
        .set_text("@import 'xap:attachments/rustxmind-main.css?v=1';".into());
    let source = reopen(&source);
    let mut target = Document::blank();
    let mut shared = String::new();
    for i in 0..4 {
        if i == 3 {
            target
                .entries_mut()
                .insert(format!("{shared}?v=1"), b"other".to_vec());
        }
        let key = target
            .paste_branches(&target.root_id(), &source, std::slice::from_ref(&root))
            .unwrap();
        target = reopen(&target);
        let text = rich_html(&target, &key).child("style").unwrap().text();
        let dest = text
            .strip_prefix("@import 'xap:")
            .unwrap()
            .strip_suffix("?v=1';")
            .unwrap();
        if i == 0 {
            shared = dest.to_owned();
        }
        assert_eq!(dest == shared, i < 3);
        assert_eq!(target.entries()[dest], b"p {color:red}");
        assert_eq!(
            target
                .entries()
                .values()
                .filter(|v| v.as_slice() == b"p {color:red}")
                .count(),
            if i < 3 { 1 } else { 2 }
        );
    }
}

#[test]
fn regression_editing_relative_link_keeps_stylesheet_and_image() {
    let sheet = "attachments/rustxmind-main.css";
    let (mut d, root, other) = imported_note_sheet(sheet, "p {background:url(./rustxmind-bg.png)}");
    let h = root_note_html_mut(&mut d);
    h.child_mut("style").unwrap().set_text("".into());
    let link = h.ensure("xhtml:link");
    link.set("rel", "stylesheet");
    link.set("href", format!("./{sheet}"));
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let d = reopen(&d);
    assert_eq!(
        (
            d.entries().contains_key(sheet),
            d.entries().contains_key("attachments/rustxmind-bg.png")
        ),
        (true, true)
    );
    let mut target = Document::blank();
    let key = target
        .paste_branches(&target.root_id(), &d, std::slice::from_ref(&root))
        .unwrap();
    let target = reopen(&target);
    target.validate_cut_assets(&[key]).unwrap();
    assert!(target
        .entries()
        .values()
        .any(|bytes| bytes.as_slice() == b"background"));
    let mut broken = d.clone();
    broken.entries_mut().remove("attachments/rustxmind-bg.png");
    assert!(broken.validate_cut_assets(&[root]).is_err());
}

#[test]
fn regression_editing_relative_object_preserves_pdf_fragment() {
    let (mut d, root, other, _) = escaped_css_attachment();
    let path = "attachments/rustxmind-file.pdf";
    d.entries_mut().insert(path.into(), b"pdf".to_vec());
    root_note_html_mut(&mut d)
        .ensure("xhtml:object")
        .set("data", format!("./{path}#page=2"));
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let d = reopen(&d);
    assert_eq!(d.entries()[path], b"pdf");
    let mut target = Document::blank();
    let key = target
        .paste_branches(&target.root_id(), &d, &[root])
        .unwrap();
    let target = reopen(&target);
    let data = rich_html(&target, &key)
        .child("object")
        .unwrap()
        .attr("data")
        .unwrap();
    let file = data
        .strip_suffix("#page=2")
        .unwrap()
        .trim_start_matches("xap:");
    assert_eq!(target.entries()[file], b"pdf");
}

#[test]
fn regression_editing_relative_img_opens_and_copies() {
    let (mut d, root, _, _) = escaped_css_attachment();
    let path = "attachments/rustxmind-file.png";
    d.entries_mut().insert(path.into(), b"image".to_vec());
    let img = root_note_html_mut(&mut d).ensure("xhtml:img");
    img.set("src", path);
    let mut d = reopen(&d);
    root_note_html_mut(&mut d)
        .child_mut("img")
        .unwrap()
        .set("src", format!("./{path}"));
    let d = Document::from_bytes(&d.bytes().unwrap()).unwrap();
    assert_eq!(d.snapshot().images, [path]);
    let mut target = Document::blank();
    target
        .paste_branches(&target.root_id(), &d, &[root])
        .unwrap();
    let target = reopen(&target);
    assert_eq!(target.entries()[&target.snapshot().images[0]], b"image");
}

#[test]
fn regression_editing_srcset_preserves_encoded_suffix() {
    let mut s = Document::blank();
    let root = s.root_id();
    s.entries_mut().insert(
        "attachments/rustxmind-my image.png".into(),
        b"image".to_vec(),
    );
    find_mut(s.xml_mut(), &root)
        .unwrap()
        .ensure("notes")
        .ensure("html")
        .ensure("xhtml:img")
        .set(
            "srcset",
            "xap:attachments/rustxmind-my%20image.png?label=a%20b#crop%201 2x",
        );
    let s = reopen(&s);
    s.validate_cut_assets(std::slice::from_ref(&root)).unwrap();
    let mut t = Document::blank();
    let key = t.paste_branches(&t.root_id(), &s, &[root]).unwrap();
    let t = reopen(&t);
    let val = rich_html(&t, &key)
        .child("img")
        .unwrap()
        .attr("srcset")
        .unwrap();
    assert!(
        val.ends_with("my%20image.png?label=a%20b#crop%201 2x"),
        "{val}"
    );
    t.validate_cut_assets(&[key]).unwrap();
}

#[test]
fn query_dot_segments_cannot_redirect_attachment_cleanup() {
    let (mut d, _, other, _) = escaped_css_attachment();
    let a = "attachments/rustxmind-a.pdf";
    let b = "attachments/rustxmind-b.pdf";
    d.entries_mut().insert(a.into(), b"first".to_vec());
    d.entries_mut().insert(b.into(), b"other".to_vec());
    root_note_html_mut(&mut d)
        .ensure("xhtml:object")
        .set("data", format!("./{a}?next=/../rustxmind-b.pdf"));
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let d = reopen(&d);
    assert_eq!(
        (d.entries().contains_key(a), d.entries().contains_key(b)),
        (true, false)
    );
}

#[test]
fn padded_stylesheet_href_retains_sheet_and_dependencies() {
    let sheet = "attachments/rustxmind-main.css";
    let (mut d, _, other) = imported_note_sheet(sheet, "p {background:url(./rustxmind-bg.png)}");
    let h = root_note_html_mut(&mut d);
    h.child_mut("style").unwrap().set_text("".into());
    let link = h.ensure("xhtml:link");
    link.set("rel", "stylesheet");
    link.set("href", format!("  xap:{sheet} "));
    let mut d = reopen(&d);
    d.delete(&other).unwrap();
    let d = reopen(&d);
    assert_eq!(
        (
            d.entries().contains_key(sheet),
            d.entries().contains_key("attachments/rustxmind-bg.png")
        ),
        (true, true)
    );
}

#[test]
fn padded_image_src_survives_reopening() {
    let (mut d, _, _, _) = escaped_css_attachment();
    let path = "attachments/rustxmind-file.png";
    d.entries_mut().insert(path.into(), b"image".to_vec());
    let img = root_note_html_mut(&mut d).ensure("xhtml:img");
    img.set("src", path);
    let mut d = reopen(&d);
    root_note_html_mut(&mut d)
        .child_mut("img")
        .unwrap()
        .set("src", format!("  xap:{path} "));
    let source = reopen(&d);
    let mut dest = Document::blank();
    dest.entries_mut().insert(path.into(), b"existing".to_vec());
    let key = dest
        .paste_branches(&dest.root_id(), &source, &[source.root_id()])
        .unwrap();
    let dest = reopen(&dest);
    let src = rich_html(&dest, &key)
        .child("img")
        .unwrap()
        .attr("src")
        .unwrap();
    let copied = src.trim().strip_prefix("xap:").unwrap();
    assert_ne!(copied, path);
    assert_eq!(dest.entries()[copied], b"image");
    dest.validate_cut_assets(&[key]).unwrap();
}
