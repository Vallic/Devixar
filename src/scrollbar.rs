//! Scrollbars for Devixar's own lists (GPUI's lists draw none).

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;

/// `list` filling its place, with a vertical scrollbar over its right edge
/// when it is longer than its place.
pub fn list(list: impl IntoElement, handle: &UniformListScrollHandle) -> Div {
    div()
        .relative()
        .size_full()
        .child(list)
        .vertical_scrollbar(handle)
}
