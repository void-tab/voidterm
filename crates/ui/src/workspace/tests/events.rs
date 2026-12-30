//! Core workspace events published to the automation bus.

use auto::{Event, EventFilter, EventKind};
use std::time::Duration;

use super::*;

#[test]
fn workspace_publishes_session_command_and_bell_events() {
    let dir = temp_dir("voidterm-window", "events");
    let mut cx = headless_context();
    let (handle, workspace) = terminal_window(&mut cx, &dir);
    cx.run_until_parked();

    let subscription = workspace.read_with(&cx, |workspace, _| {
        workspace.events.subscribe(EventFilter::all())
    });

    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.new_tab(window, cx));
    })
    .expect("new tab");
    cx.run_until_parked();

    let terminal = workspace.read_with(&cx, |workspace, cx| {
        let space = workspace.spaces.active.expect("a space");
        workspace
            .spaces
            .set
            .read(cx)
            .get(space)
            .expect("a space")
            .tabs
            .iter()
            .flat_map(|tab| tab.terminals())
            .last()
            .expect("a terminal")
    });
    terminal.update(&mut cx, |_, cx| {
        cx.emit(TerminalEvent::CommandStarted {
            text: "echo hi".to_owned(),
        });
        cx.emit(TerminalEvent::CommandCompleted { exit_code: Some(0) });
        cx.emit(TerminalEvent::Bell);
    });
    cx.run_until_parked();

    let mut events = Vec::new();
    while let Ok(event) = subscription.recv_timeout(Duration::from_millis(50)) {
        events.push(event);
    }

    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::SessionCreated { kind, .. } if kind == "local")),
        "no session.created: {events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::CommandSubmitted { text, .. } if text == "echo hi"
        )),
        "no command.submitted: {events:?}"
    );
    assert!(
        events.iter().any(|event| matches!(
            event,
            Event::CommandFinished { exit, .. } if *exit == 0
        )),
        "no command.finished: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::TerminalBell { .. })),
        "no terminal.bell: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event.kind() == EventKind::SessionCreated),
        "event kinds lost"
    );

    let _ = fs::remove_dir_all(&dir);
}
