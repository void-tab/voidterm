//! Host policies and events.

use super::*;

#[gpui::test]
fn host_submit_policy_does_not_submit_composition_or_shift_enter(cx: &mut TestAppContext) {
    use crate::{BlockEditorEvent, SubmitPolicy};
    use std::{cell::Cell, rc::Rc};
    let (editor, cx) = open(cx, "draft");
    let submits = Rc::new(Cell::new(0));
    let count = submits.clone();
    let subscription = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &BlockEditorEvent, _| {
            if matches!(event, BlockEditorEvent::SubmitRequested) {
                count.set(count.get() + 1);
            }
        })
    });
    editor.update(cx, |state, cx| {
        state.set_submit_policy(SubmitPolicy::Enter);
        cx.notify();
    });
    caret_at(&editor, cx, 0, 5);
    keys(cx, "enter");
    assert_eq!(submits.get(), 1);
    assert_eq!(source(&editor, cx), "draft");
    keys(cx, "M-enter");
    let after_secondary = 1 + usize::from(cfg!(target_os = "macos"));
    assert_eq!(submits.get(), after_secondary);
    assert_eq!(
        source(&editor, cx),
        if cfg!(target_os = "macos") {
            "draft"
        } else {
            "draft\n\n"
        }
    );
    keys(cx, "shift-enter");
    assert_eq!(submits.get(), after_secondary);
    cx.update(|window, cx| {
        editor.update(cx, |state, cx| {
            state.replace_and_mark_text_in_range(None, "雪", Some(0..1), window, cx);
        })
    });
    assert!(editor.read_with(cx, |state, _| state.is_composing()));
    keys(cx, "enter");
    assert_eq!(submits.get(), after_secondary);
    cx.update(|window, cx| editor.update(cx, |state, cx| state.unmark_text(window, cx)));
    keys(cx, "enter");
    assert_eq!(submits.get(), after_secondary + 1);
    editor.update(cx, |state, cx| {
        state.set_submit_policy(SubmitPolicy::ModifiedEnter);
        cx.notify();
    });
    keys(cx, "enter");
    assert_eq!(submits.get(), after_secondary + 1);
    keys(cx, "M-enter");
    assert_eq!(submits.get(), after_secondary + 2);
    drop(subscription);
}

#[gpui::test]
fn host_semantic_paste_intercepts_keyboard_and_native_action_once(cx: &mut TestAppContext) {
    use crate::ClipboardPolicy;
    use std::{cell::RefCell, rc::Rc};
    let (editor, cx) = open(cx, "draft");
    let pending = Rc::new(RefCell::new(Vec::new()));
    let captured = pending.clone();
    let subscription = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &crate::BlockEditorEvent, _| {
            if let crate::BlockEditorEvent::PasteRequested { request, item } = event {
                captured.borrow_mut().push((request.clone(), item.clone()));
            }
        })
    });
    editor.update(cx, |state, _| {
        state.set_clipboard_policy(ClipboardPolicy::Host)
    });
    caret_at(&editor, cx, 0, 5);
    // TestAppContext uses its fake platform clipboard, never the OS clipboard.
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(" text".to_string())));
    keys(cx, "M-v");
    assert_eq!(source(&editor, cx), "draft");
    let (request, item) = pending.borrow_mut().pop().unwrap();
    assert_eq!(item.text().as_deref(), Some(" text"));
    editor.update(cx, |state, cx| {
        assert!(state.apply_paste(&request, Some(" text"), cx));
        assert!(!state.apply_paste(&request, Some(" text"), cx));
    });
    assert_eq!(source(&editor, cx), "draft text");
    cx.update(|window, cx| window.dispatch_action(Box::new(gpui_kit::base::input::Paste), cx));
    draw(cx);
    let (request, _) = pending.borrow_mut().pop().unwrap();
    editor.update(cx, |state, cx| {
        assert!(state.apply_paste(&request, None, cx));
        assert!(!state.apply_paste(&request, None, cx));
    });
    assert_eq!(source(&editor, cx), "draft text");
    // OsAction/native menu uses EntityInputHandler::paste, not input::Paste.
    cx.update(|window, cx| {
        editor.update(cx, |state, cx| {
            EntityInputHandler::paste(
                state,
                gpui::ClipboardItem::new_string(" native".into()),
                window,
                cx,
            );
        })
    });
    draw(cx);
    assert_eq!(source(&editor, cx), "draft text");
    assert_eq!(pending.borrow().len(), 1);
    let (request, item) = pending.borrow_mut().pop().unwrap();
    assert_eq!(item.text().as_deref(), Some(" native"));
    editor.update(cx, |state, cx| {
        assert!(state.apply_paste(&request, item.text().as_deref(), cx))
    });
    assert_eq!(source(&editor, cx), "draft text native");
    assert!(pending.borrow().is_empty());
    drop(subscription);
}

#[gpui::test]
fn host_image_source_resolves_paragraphs_and_tables_but_not_placeholders(cx: &mut TestAppContext) {
    use crate::{ImagePolicy, element::ImageResolver};
    use std::sync::{Arc, Mutex};

    struct ImageRoot(Entity<BlockEditorState>, ImageResolver, bool);
    impl Render for ImageRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let resolver = self.1.clone();
            let editor = if self.2 {
                crate::component::BlockEditor::new(&self.0)
                    .image_source(move |uri| resolver(uri))
                    .into_any_element()
            } else {
                BlockEditor::new(&self.0)
                    .image_source(move |uri| resolver(uri))
                    .into_any_element()
            };
            div().w(px(600.)).child(editor)
        }
    }

    const SOURCE: &str = "ab![pic](book://chapter/pic.avif)cd\n\n| image |\n| --- |\n| ![cell](book://chapter/cell.avif) |";
    cx.update(crate::init_for_tests);
    for themed in [false, true] {
        let uris = Arc::new(Mutex::new(Vec::new()));
        let seen = uris.clone();
        let image = gpui_kit::base::test_support::sized_image_source(96, 40);
        let (root, visual) = cx.add_window_view(move |window, cx| {
            ImageRoot(
                cx.new(|cx| BlockEditorState::new(window, cx).with_source(SOURCE)),
                Arc::new(move |uri| {
                    seen.lock().unwrap().push(uri.to_string());
                    image(uri)
                }),
                themed,
            )
        });
        let editor = root.read_with(visual, |root, _| root.0.clone());
        draw(visual);
        let seen = std::mem::take(&mut *uris.lock().unwrap());
        assert!(seen.iter().any(|uri| uri == "book://chapter/pic.avif"));
        assert!(seen.iter().any(|uri| uri == "book://chapter/cell.avif"));
        let width = editor.read_with(visual, |state, _| {
            let id = state.model().document().leaves().next().unwrap().id();
            let frame = state.frame.borrow();
            let leaf = frame.leaf(id).unwrap();
            leaf.caret_point(5).x - leaf.caret_point(2).x
        });
        assert!(
            width >= px(90.),
            "expected resolved intrinsic width, got {width:?}"
        );

        editor.update(visual, |state, cx| {
            state.set_image_policy(ImagePolicy::Placeholder, cx)
        });
        draw(visual);
        assert!(uris.lock().unwrap().is_empty());
        assert_eq!(source(&editor, visual), SOURCE);
    }
}

#[gpui::test]
fn host_image_placeholder_load_and_paste_never_issue_http(cx: &mut TestAppContext) {
    use crate::ImagePolicy;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    cx.update(|cx| {
        cx.set_http_client(gpui::http_client::FakeHttpClient::create(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async {
                Err(anyhow::anyhow!(
                    "fake client: outbound image loading forbidden"
                ))
            }
        }));
        crate::init_for_tests(cx);
    });
    let initial = "![alt](https://attacker.example/load)\n\n| image |\n| --- |\n| ![cell](https://attacker.example/table) |";
    let (root, cx) = cx.add_window_view(|window, cx| {
        Root(cx.new(|cx| {
            BlockEditorState::new(window, cx)
                .with_image_policy(ImagePolicy::Placeholder)
                .with_source(initial)
        }))
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    draw(cx);
    assert_eq!(source(&editor, cx), initial);
    caret_at(&editor, cx, 0, '\u{fffc}'.len_utf8());
    editor.update(cx, |state, cx| {
        state.paste(
            gpui::ClipboardItem::new_string("![pasted](https://attacker.example/paste)".into()),
            false,
            cx,
        )
    });
    draw(cx);
    assert!(source(&editor, cx).contains("https://attacker.example/paste"));
    editor.read_with(cx, |state, _| {
        let count = state
            .model()
            .document()
            .leaves()
            .map(|leaf| {
                state
                    .model()
                    .doc()
                    .inline(leaf.id())
                    .map_or(0, |text| text.atoms().len())
            })
            .sum::<usize>();
        assert_eq!(count, 3);
    });
    editor.update(cx, |state, cx| {
        let mut range = state.capture_caret().unwrap();
        state.replace_captured(&mut range, " after", cx).unwrap();
    });
    draw(cx);
    assert!(source(&editor, cx).contains(" after"));
    assert_eq!(requests.load(Ordering::SeqCst), 0);
}

/// Exercise policy-scoped bindings through the real dispatch tree, including
/// switching back to standalone policies on the same retained editor.
#[gpui::test]
fn host_composer_key_dispatch_keeps_structural_and_cell_breaks_distinct(cx: &mut TestAppContext) {
    use crate::{BlockEditorEvent, SubmitPolicy};
    use std::{cell::Cell, rc::Rc};

    let (editor, cx) = open(cx, "draft");
    let submits = Rc::new(Cell::new(0));
    let count = submits.clone();
    let _subscription = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &BlockEditorEvent, _| {
            if matches!(event, BlockEditorEvent::SubmitRequested) {
                count.set(count.get() + 1);
            }
        })
    });
    editor.update(cx, |state, cx| {
        state.set_submit_policy(SubmitPolicy::Enter);
        cx.notify();
    });
    caret_at(&editor, cx, 0, 5);
    keys(cx, "enter");
    assert_eq!(submits.get(), 1);
    assert_eq!(source(&editor, cx), "draft");
    keys(cx, "shift-enter");
    type_text(cx, "next");
    assert_eq!(source(&editor, cx), "draft\n\nnext");
    editor.update(cx, |state, cx| state.set_source("- item", cx).unwrap());
    caret_at(&editor, cx, 0, 4);
    keys(cx, "shift-enter");
    type_text(cx, "next");
    assert_eq!(source(&editor, cx), "- item\n- next");
    keys(cx, "shift-enter shift-enter");
    type_text(cx, "after");
    assert_eq!(source(&editor, cx), "- item\n- next\n\nafter");

    let table = "| h1 | h2 |\n| --- | --- |\n| ab | cd |";
    editor.update(cx, |state, cx| state.set_source(table, cx).unwrap());
    caret_at(&editor, cx, 1, 1);
    keys(cx, "shift-enter");
    assert_eq!(caret_cell(&editor, cx), Some((1, 1)));
    assert_eq!(source(&editor, cx), table);
    keys(cx, "shift-tab");
    assert_eq!(caret_cell(&editor, cx), Some((1, 0)));
    keys(cx, "tab");
    assert_eq!(caret_cell(&editor, cx), Some((1, 1)));
    keys(cx, "tab");
    assert_eq!(caret_cell(&editor, cx), Some((2, 0)));
    assert_eq!(source(&editor, cx), format!("{table}\n|  |  |"));
    keys(cx, "shift-enter");
    assert_eq!(caret_cell(&editor, cx), None);
    type_text(cx, "after");
    assert_eq!(source(&editor, cx), format!("{table}\n\nafter"));

    editor.update(cx, |state, cx| state.set_source(table, cx).unwrap());
    caret_at(&editor, cx, 2, 1);
    keys(cx, "ctrl-enter");
    assert_eq!(
        source(&editor, cx),
        "| h1 | h2 |\n| --- | --- |\n| a<br>b | cd |"
    );
    assert_eq!(caret_cell(&editor, cx), Some((1, 0)));
    assert_eq!(submits.get(), 1);
    let before_submit = source(&editor, cx);
    keys(cx, "enter");
    assert_eq!(submits.get(), 2);
    assert_eq!(source(&editor, cx), before_submit);
    keys(cx, "shift-enter");
    assert_eq!(caret_cell(&editor, cx), Some((2, 0)));
    keys(cx, "shift-enter");
    assert_eq!(caret_cell(&editor, cx), None);
    #[cfg(target_os = "macos")]
    {
        let before = source(&editor, cx);
        keys(cx, "cmd-enter");
        assert_eq!(submits.get(), 3);
        assert_eq!(source(&editor, cx), before);
    }

    // Readonly and marked input cannot submit, split or insert a cell break.
    editor.update(cx, |state, cx| state.set_readonly(true, cx));
    let before = submits.get();
    let readonly_source = source(&editor, cx);
    keys(cx, "enter shift-enter ctrl-enter");
    #[cfg(target_os = "macos")]
    keys(cx, "cmd-enter");
    assert_eq!(submits.get(), before);
    assert_eq!(source(&editor, cx), readonly_source);
    editor.update(cx, |state, cx| state.set_readonly(false, cx));

    editor.update(cx, |state, cx| state.set_source(table, cx).unwrap());
    caret_at(&editor, cx, 2, 1);
    cx.update(|window, cx| {
        editor.update(cx, |state, cx| {
            state.replace_and_mark_text_in_range(None, "雪", Some(0..1), window, cx);
        })
    });
    let marked_source = source(&editor, cx);
    let before = submits.get();
    keys(cx, "enter shift-enter ctrl-enter");
    #[cfg(target_os = "macos")]
    keys(cx, "cmd-enter");
    assert_eq!(submits.get(), before);
    assert_eq!(source(&editor, cx), marked_source);
    cx.update(|window, cx| editor.update(cx, |state, cx| state.unmark_text(window, cx)));
    keys(cx, "enter");
    assert_eq!(submits.get(), before + 1);

    // Standalone and modified-submit policies retain their old Enter/Shift
    // behavior; composer bindings must leave the dispatch context with them.
    for policy in [SubmitPolicy::Newline, SubmitPolicy::ModifiedEnter] {
        editor.update(cx, |state, cx| {
            state.set_source(table, cx).unwrap();
            state.set_submit_policy(policy);
            cx.notify();
        });
        caret_at(&editor, cx, 2, 1);
        keys(cx, "shift-enter");
        assert_eq!(
            source(&editor, cx),
            "| h1 | h2 |\n| --- | --- |\n| a<br>b | cd |"
        );
        #[cfg(target_os = "macos")]
        {
            let before = source(&editor, cx);
            keys(cx, "ctrl-enter");
            assert_eq!(source(&editor, cx), before);
        }
        keys(cx, "enter");
        assert_eq!(caret_cell(&editor, cx), Some((2, 0)));
        let before = submits.get();
        keys(cx, "M-enter");
        assert_eq!(
            submits.get(),
            before + usize::from(policy == SubmitPolicy::ModifiedEnter)
        );
    }
}

#[gpui::test]
fn d17_host_policy_keeps_the_own_copy_flag_across_apply_paste(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "`c` d\n\nT");
    let pending = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = pending.clone();
    let _sub = cx.update(|_, cx| {
        cx.subscribe(&editor, move |_, event: &crate::BlockEditorEvent, _| {
            if let crate::BlockEditorEvent::PasteRequested { request, item } = event {
                sink.borrow_mut().push((request.clone(), item.clone()));
            }
        })
    });
    editor.update(cx, |s, _| {
        s.set_clipboard_policy(crate::ClipboardPolicy::Host)
    });
    select_in(&editor, cx, (0, 0), (0, 1));
    keys(cx, "M-c");
    caret_at(&editor, cx, 1, 1);
    keys(cx, "M-v");
    let (request, item) = pending.borrow_mut().pop().unwrap();
    editor.update(cx, |s, cx| {
        assert!(s.apply_paste(&request, item.text().as_deref(), cx))
    });
    assert_eq!(source(&editor, cx), "`c` d\n\nT`c`");
}
