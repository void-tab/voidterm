//! Moving a tab within the strip and where the active tab lands.

use super::*;
#[test]
fn moving_a_tab_keeps_the_same_tab_active() {
    // The active tab is the one that moves.
    assert_eq!(active_after_move(0, 0, 2), 2);
    // The active tab sits between `from` and `to`: it shifts one slot towards `from`.
    assert_eq!(active_after_move(1, 0, 2), 0);
    assert_eq!(active_after_move(2, 0, 2), 1);
    // The moved tab lands on or before the active one: it shifts one slot away.
    assert_eq!(active_after_move(0, 3, 0), 1);
    assert_eq!(active_after_move(1, 3, 0), 2);
    assert_eq!(active_after_move(2, 3, 0), 3);
    // A tab outside the moved range keeps its index.
    assert_eq!(active_after_move(3, 0, 1), 3);
}
