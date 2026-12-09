use rust_xmind::{
    document::{title, topics, Document, ImageAsset},
    export,
    layout::{self, Typography},
    xml::{Element, Item},
};
use std::collections::HashSet;
fn fixture() -> (Document, String, Vec<String>) {
    let mut d = Document::blank();
    let r = d.root_id();
    let mut ids = vec![];
    for t in ["  空格\n第二行 & < > \" 😀  ", "乙", "丙", "丁"] {
        ids.push(d.add(&r, false, t).unwrap());
    }
    let root = rust_xmind::document::find_mut(d.xml_mut(), &r).unwrap();
    let mut b = Element::new("boundary");
    b.set("id", "boundary-one");
    b.set("range", "(1,2)");
    root.ensure("boundaries").items.push(Item::Element(b));
    (d, r, ids)
}
#[test]
fn exact_text_and_unknown_fields_survive() {
    let (mut d, r, _) = fixture();
    let n = rust_xmind::document::find_mut(d.xml_mut(), &r).unwrap();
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
    let before = d.xml().clone();
    assert!(d.add(&ids[1], true, "插入范围内部").is_err());
    assert_eq!(&before, d.xml());
}
#[test]
fn moving_cycle_and_root_is_rejected() {
    let (mut d, r, ids) = fixture();
    let child = d.add(&ids[0], false, "child").unwrap();
    let before = d.xml().clone();
    assert!(d.move_node(&ids[0], &child, 0).is_err());
    assert!(d.move_node(&r, &ids[0], 0).is_err());
    assert_eq!(&before, d.xml());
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
        let branch = rust_xmind::document::find_mut(source.xml_mut(), &branch_id).unwrap();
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

        // XMind writes images as a `xhtml:img` child of the topic, not of the title.
        let mut image = Element::new("xhtml:img");
        image.set("xhtml:src", "xap:attachments/pic.png");
        branch.items.push(Item::Element(image));
    }
    source
        .entries_mut()
        .insert("attachments/pic.png".into(), b"source image bytes".to_vec());
    let original_group = rust_xmind::document::groups(source.node(&branch_id).unwrap())
        .into_iter()
        .next()
        .unwrap();

    let mut target = Document::blank();
    target
        .entries_mut()
        .insert("attachments/pic.png".into(), b"target image bytes".to_vec());
    let target_root = target.root_id();
    let pasted_id = target
        .paste_branch(
            &target_root,
            source.node(&branch_id).unwrap().clone(),
            source.entries(),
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

    let image = pasted.child("img").unwrap();
    let asset_path = image
        .attr("xhtml:src")
        .unwrap()
        .strip_prefix("xap:")
        .unwrap();
    assert_ne!(asset_path, "attachments/pic.png");
    assert_eq!(
        target.entries().get(asset_path).unwrap(),
        b"source image bytes"
    );

    let restored = Document::from_bytes(&target.bytes().unwrap()).unwrap();
    assert_eq!(restored.snapshot(), target.snapshot());
}

#[test]
fn images_keep_their_original_encoding() {
    let mut d = Document::blank();
    let r = d.root_id();
    let a = d.add(&r, false, "带图").unwrap();
    d.add_images(
        &a,
        vec![
            ImageAsset::new("jpg", b"jpeg bytes".to_vec()),
            ImageAsset::new("png", b"png bytes".to_vec()),
        ],
    )
    .unwrap();

    let mut names = d
        .entries()
        .keys()
        .filter(|name| name.starts_with("attachments/"))
        .cloned()
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(names.len(), 2);
    assert!(names.iter().any(|name| name.ends_with(".jpg")), "{names:?}");
    assert!(names.iter().any(|name| name.ends_with(".png")), "{names:?}");
    assert_eq!(d.snapshot().images.len(), 2);

    // Images land right after the title so XMind 8 reads the topic in schema order.
    let topic = d.node(&a).unwrap();
    let kinds = topic
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Element(e) => Some(e.local().to_owned()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(kinds, vec!["title", "img", "img"]);

    // XMind only reads the namespaced element; a bare `<img>` lands in the default
    // namespace and is skipped, so check the written name rather than `local()`.
    let xml = String::from_utf8(d.xml().bytes()).unwrap();
    assert_eq!(xml.matches("<xhtml:img ").count(), 2, "{xml}");
    assert!(!xml.contains("<img "), "{xml}");
}

#[test]
fn attachments_use_the_cheapest_compression_that_still_shrinks_them() {
    // JPEG 再 deflate 只省 1%，直接 stored；PNG（fdeflate 编码）二次压缩还能省 20%~40%，
    // 保留压缩；BMP 是裸位图，照旧 deflate。
    let mut d = Document::blank();
    let r = d.root_id();
    d.add_images(
        &r,
        vec![
            ImageAsset::new("png", b"png bytes".to_vec()),
            ImageAsset::new("jpg", b"jpeg bytes".to_vec()),
            ImageAsset::new("bmp", b"bmp bytes".to_vec()),
        ],
    )
    .unwrap();

    let bytes = d.bytes().unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut methods = std::collections::HashMap::new();
    for index in 0..zip.len() {
        let file = zip.by_index(index).unwrap();
        methods.insert(file.name().to_owned(), file.compression());
    }
    let method_of = |ext: &str| {
        methods
            .iter()
            .find(|(name, _)| name.ends_with(ext))
            .map(|(_, method)| *method)
    };
    assert_eq!(
        method_of(".jpg"),
        Some(zip::CompressionMethod::Stored),
        "{methods:?}"
    );
    assert_eq!(
        method_of(".png"),
        Some(zip::CompressionMethod::Deflated),
        "{methods:?}"
    );
    assert_eq!(
        method_of(".bmp"),
        Some(zip::CompressionMethod::Deflated),
        "{methods:?}"
    );
    assert_eq!(
        methods.get("content.xml"),
        Some(&zip::CompressionMethod::Deflated),
        "{methods:?}"
    );

    // 自动暂存跳过重解析，但写出来的文件仍必须是合法归档。
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("autosave.xmind");
    d.save_unchecked_for_autosave(&path).unwrap();
    let reopened = Document::from_bytes(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(reopened.snapshot().images.len(), 3);
}

#[test]
fn screenshot_topic_round_trips_with_an_empty_title() {
    // 粘贴截图会新建一个标题留空的子主题，它必须能原样存取并保留图片。
    let mut d = Document::blank();
    let r = d.root_id();
    let child = d.add_children(&r, &[String::new()]).unwrap()[0].clone();
    let mut png = std::io::Cursor::new(Vec::new());
    let pixels = image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255]));
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    d.add_images(&child, vec![ImageAsset::png(png.into_inner())])
        .unwrap();

    let reopened = Document::from_bytes(&d.bytes().unwrap()).unwrap();
    assert_eq!(title(reopened.node(&child).unwrap()), "");
    assert_eq!(reopened.snapshot().images.len(), 1);
    assert!(topics(reopened.node(&child).unwrap(), "attached").is_empty());
}

#[test]
fn image_insertion_declares_missing_xhtml_namespace() {
    let mut d = Document::blank();
    let r = d.root_id();
    let a = d.add(&r, false, "带图").unwrap();
    // Hand-edited files can be valid XMind documents that never declared the namespace.
    d.xml_mut().unset("xmlns:xhtml");
    d.add_image(&a, b"png bytes".to_vec()).unwrap();

    let xml = String::from_utf8(d.xml().bytes()).unwrap();
    assert!(
        xml.contains(r#"xmlns:xhtml="http://www.w3.org/1999/xhtml""#),
        "{xml}"
    );
    assert!(xml.contains("<xhtml:img "), "{xml}");
    let reopened = Document::from_bytes(&d.bytes().unwrap()).unwrap();
    assert_eq!(reopened.snapshot().images.len(), 1);
}

#[test]
fn unsupported_image_extension_is_rejected() {
    let mut d = Document::blank();
    let r = d.root_id();
    let a = d.add(&r, false, "带图").unwrap();
    let error = d
        .add_images(&a, vec![ImageAsset::new("webp", b"x".to_vec())])
        .unwrap_err()
        .to_string();
    assert!(error.contains("webp"), "{error}");
    assert!(d.snapshot().images.is_empty());
    assert!(!d.entries().keys().any(|k| k.starts_with("attachments/")));
}

#[test]
fn deleting_a_branch_drops_only_unreferenced_images() {
    let mut d = Document::blank();
    let r = d.root_id();
    let a = d.add(&r, false, "甲").unwrap();
    let b = d.add(&r, false, "乙").unwrap();
    d.add_image(&a, b"first".to_vec()).unwrap();
    d.add_image(&b, b"second".to_vec()).unwrap();

    let mut paths = d.snapshot().images.clone();
    paths.sort();
    assert_eq!(paths.len(), 2);

    // Share 甲's image with 乙 through a branch paste so it must survive the delete.
    let branch = d.node(&a).unwrap().clone();
    let assets = d.entries().clone();
    d.paste_branch(&b, branch, &assets).unwrap();
    assert_eq!(d.snapshot().images.len(), 3);

    d.delete(&a).unwrap();
    let remaining = d.snapshot().images;
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().all(|path| d.entries().contains_key(path)));
    let kept = d
        .entries()
        .keys()
        .filter(|name| name.starts_with("attachments/"))
        .count();
    assert_eq!(kept, 2);
}

#[test]
fn replace_titles_counts_matches_and_ignores_case() {
    let mut d = Document::blank();
    let r = d.root_id();
    d.rename(&r, "Alpha".into()).unwrap();
    d.add(&r, false, "alpha beta").unwrap();
    d.add(&r, false, "ALPHA").unwrap();

    assert_eq!(d.replace_titles("aLpHa", "X").unwrap(), 3);
    let titles = d
        .snapshot()
        .topics
        .into_iter()
        .map(|(_, t, _)| t)
        .collect::<Vec<_>>();
    assert_eq!(titles, vec!["X", "X beta", "X"]);
    assert_eq!(d.replace_titles("找不到", "X").unwrap(), 0);
    assert!(d.replace_titles("", "X").is_err());
}

#[test]
fn replace_titles_handles_expanding_and_overlapping_matches() {
    let mut d = Document::blank();
    let r = d.root_id();
    d.rename(&r, "aaa".into()).unwrap();
    let child = d.add(&r, false, "ĲĲ").unwrap();
    assert_eq!(d.replace_titles("aa", "-").unwrap(), 1);
    assert_eq!(title(d.node(&r).unwrap()), "-a");
    assert_eq!(title(d.node(&child).unwrap()), "ĲĲ");
}
