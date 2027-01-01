use rust_xmind::document::Document;

#[test]
fn public_examples_reopen_after_save() {
    for bytes in [
        include_bytes!("../examples/quick-start.xmind").as_slice(),
        include_bytes!("../examples/project-planning.xmind").as_slice(),
        include_bytes!("../examples/knowledge-map.xmind").as_slice(),
    ] {
        let doc = Document::from_bytes(bytes).unwrap();
        let reopened = Document::from_bytes(&doc.bytes().unwrap()).unwrap();
        assert_eq!(doc.root_id(), reopened.root_id());
        assert!(reopened.root().child("children").is_some());
    }
}
