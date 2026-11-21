use eframe::egui::{
    text::{CCursor, CCursorRange},
    CentralPanel, Context, Event, Id, RawInput, TextEdit,
};

fn edit_with_ime(initial: &str, primary: usize, secondary: usize, events: Vec<Event>) -> String {
    let ctx = Context::default();
    let id = Id::new("ime_regression");
    let mut text = initial.to_owned();
    let _ = ctx.run(RawInput::default(), |ctx| {
        CentralPanel::default().show(ctx, |ui| {
            let mut output = TextEdit::multiline(&mut text).id(id).show(ui);
            output.response.request_focus();
            output.state.cursor.set_char_range(Some(CCursorRange {
                primary: CCursor::new(primary),
                secondary: CCursor::new(secondary),
            }));
            output.state.store(ctx, id);
        });
    });
    let _ = ctx.run(
        RawInput {
            events,
            ..Default::default()
        },
        |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                TextEdit::multiline(&mut text).id(id).show(ui);
            });
        },
    );
    text
}

#[test]
fn ime_direct_commit_replaces_selection_in_both_directions() {
    for (primary, secondary) in [(13, 7), (7, 13)] {
        assert_eq!(
            edit_with_ime(
                "before target after",
                primary,
                secondary,
                vec![
                    Event::CompositionStart,
                    Event::CompositionUpdate(String::new()),
                    Event::CompositionEnd("中文".into()),
                ]
            ),
            "before 中文 after"
        );
    }
}

#[test]
fn ime_preedit_replaces_reverse_selection_and_commits_final_candidate() {
    assert_eq!(
        edit_with_ime(
            "before target after",
            7,
            13,
            vec![
                Event::CompositionStart,
                Event::CompositionUpdate("zhongwen".into()),
                Event::CompositionUpdate(String::new()),
                Event::CompositionEnd("中文".into()),
            ]
        ),
        "before 中文 after"
    );
}

#[test]
fn ime_consecutive_direct_commits_append_at_nonzero_cursor() {
    assert_eq!(
        edit_with_ime(
            "已有",
            2,
            2,
            vec![
                Event::CompositionStart,
                Event::CompositionUpdate(String::new()),
                Event::CompositionEnd("中文".into()),
                Event::CompositionStart,
                Event::CompositionUpdate(String::new()),
                Event::CompositionEnd("输入".into()),
            ]
        ),
        "已有中文输入"
    );
}
