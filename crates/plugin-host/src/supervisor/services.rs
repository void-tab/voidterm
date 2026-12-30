//! Single method → capability/family table for plugin → host service requests.

use plugin::{Capability, protocol::method};

/// Service family used to route a request to a [`crate::HostServices`] method.
#[derive(Clone, Copy)]
pub(super) enum Family {
    Terminal,
    SessionCreate,
    Listener,
    Connection,
    Transfer,
    Tool,
    Http,
    Process,
    Notes,
    Clipboard,
    Storage,
    Variables,
    Events,
}

/// The complete service method table: every protocol service constant appears exactly once.
///
/// The names come from [`method::SERVICE_METHODS`], the canonical list of the calls a
/// plugin may make. A method missing from this table would be dispatched without a
/// capability check, so the table is checked against that list.
const SERVICES: &[(&str, Capability, Family)] = &[
    (
        method::TERMINAL_LIST,
        Capability::TerminalRead,
        Family::Terminal,
    ),
    (
        method::TERMINAL_GET,
        Capability::TerminalRead,
        Family::Terminal,
    ),
    (
        method::TERMINAL_SNAPSHOT,
        Capability::TerminalRead,
        Family::Terminal,
    ),
    (
        method::TERMINAL_FOCUS,
        Capability::TerminalRead,
        Family::Terminal,
    ),
    (
        method::TERMINAL_SELECTION,
        Capability::TerminalRead,
        Family::Terminal,
    ),
    (
        method::TERMINAL_COPY,
        Capability::TerminalRead,
        Family::Terminal,
    ),
    (
        method::TERMINAL_WRITE,
        Capability::TerminalWrite,
        Family::Terminal,
    ),
    (
        method::TERMINAL_SEND_LINE,
        Capability::TerminalWrite,
        Family::Terminal,
    ),
    (
        method::TERMINAL_PASTE,
        Capability::TerminalWrite,
        Family::Terminal,
    ),
    (
        method::TERMINAL_SUBSCRIBE,
        Capability::TerminalSubscribe,
        Family::Terminal,
    ),
    (
        method::SESSION_CREATE,
        Capability::TerminalWrite,
        Family::SessionCreate,
    ),
    (
        method::LISTENER_START,
        Capability::Listeners,
        Family::Listener,
    ),
    (
        method::LISTENER_STOP,
        Capability::Listeners,
        Family::Listener,
    ),
    (
        method::LISTENER_LIST,
        Capability::Listeners,
        Family::Listener,
    ),
    (
        method::LISTENER_UPDATE,
        Capability::Listeners,
        Family::Listener,
    ),
    (
        method::CONNECTION_LIST,
        Capability::Listeners,
        Family::Connection,
    ),
    (
        method::CONNECTION_GET,
        Capability::Listeners,
        Family::Connection,
    ),
    (
        method::CONNECTION_SET_WIRE,
        Capability::Listeners,
        Family::Connection,
    ),
    (
        method::CONNECTION_CLOSE,
        Capability::Listeners,
        Family::Connection,
    ),
    (
        method::TRANSFER_UPLOAD,
        Capability::Transfers,
        Family::Transfer,
    ),
    (
        method::TRANSFER_DOWNLOAD,
        Capability::Transfers,
        Family::Transfer,
    ),
    (
        method::TRANSFER_CANCEL,
        Capability::Transfers,
        Family::Transfer,
    ),
    (
        method::TRANSFER_LIST,
        Capability::Transfers,
        Family::Transfer,
    ),
    (method::TOOL_LIST, Capability::Tools, Family::Tool),
    (method::TOOL_INSTALL, Capability::Tools, Family::Tool),
    (method::TOOL_REMOVE, Capability::Tools, Family::Tool),
    (method::TOOL_PATH, Capability::Tools, Family::Tool),
    (method::HTTP_SERVE, Capability::Http, Family::Http),
    (method::HTTP_STOP, Capability::Http, Family::Http),
    (method::PROCESS_SPAWN, Capability::Process, Family::Process),
    (method::PROCESS_WRITE, Capability::Process, Family::Process),
    (method::PROCESS_KILL, Capability::Process, Family::Process),
    (method::PROCESS_LIST, Capability::Process, Family::Process),
    (method::NOTES_APPEND, Capability::Notes, Family::Notes),
    (method::NOTES_FINDING, Capability::Notes, Family::Notes),
    (
        method::CLIPBOARD_READ,
        Capability::Clipboard,
        Family::Clipboard,
    ),
    (
        method::CLIPBOARD_WRITE,
        Capability::Clipboard,
        Family::Clipboard,
    ),
    (method::STORAGE_GET, Capability::Storage, Family::Storage),
    (method::STORAGE_SET, Capability::Storage, Family::Storage),
    (method::STORAGE_DELETE, Capability::Storage, Family::Storage),
    (method::STORAGE_LIST, Capability::Storage, Family::Storage),
    (
        method::VARS_DEFINE,
        Capability::Variables,
        Family::Variables,
    ),
    (method::VARS_GET, Capability::Variables, Family::Variables),
    (method::VARS_SET, Capability::Variables, Family::Variables),
    (method::VARS_LIST, Capability::Variables, Family::Variables),
    (
        method::VARS_DELETE,
        Capability::Variables,
        Family::Variables,
    ),
    (method::EVENTS_SUBSCRIBE, Capability::Events, Family::Events),
    (
        method::EVENTS_UNSUBSCRIBE,
        Capability::Events,
        Family::Events,
    ),
];

pub(super) fn service_for(method: &str) -> Option<(Capability, Family)> {
    SERVICES
        .iter()
        .find(|(name, _, _)| *name == method)
        .map(|&(_, capability, family)| (capability, family))
}

/// Map a plugin → host method to the capability it requires.
///
/// UI and host methods need no capability and return `None`. Unknown methods also return
/// `None`; the dispatcher then answers `method not found`.
pub fn capability_for_method(method: &str) -> Option<Capability> {
    service_for(method).map(|(capability, _)| capability)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_service_constant_maps_exactly_once() {
        for name in method::SERVICE_METHODS {
            let matches = SERVICES.iter().filter(|entry| entry.0 == *name);
            assert_eq!(matches.count(), 1, "`{name}` must map exactly once");
        }
        assert_eq!(SERVICES.len(), method::SERVICE_METHODS.len());
    }

    #[test]
    fn maps_methods_to_capabilities() {
        assert_eq!(
            capability_for_method(method::TERMINAL_LIST),
            Some(Capability::TerminalRead)
        );
        assert_eq!(
            capability_for_method(method::TERMINAL_WRITE),
            Some(Capability::TerminalWrite)
        );
        assert_eq!(
            capability_for_method(method::PROCESS_SPAWN),
            Some(Capability::Process)
        );
        assert_eq!(
            capability_for_method(method::LISTENER_START),
            Some(Capability::Listeners)
        );
        assert_eq!(
            capability_for_method(method::SESSION_CREATE),
            Some(Capability::TerminalWrite)
        );
        assert_eq!(capability_for_method(method::UI_NOTIFY), None);
        assert_eq!(capability_for_method(method::HOST_INFO), None);
        assert_eq!(capability_for_method("made/up"), None);
    }
}
