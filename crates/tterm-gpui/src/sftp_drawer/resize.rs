//! The drawer has no width of its own to drag.
//!
//! The WebView's drawer was a docked sidebar with a 5 px handle on its left
//! edge. The GPUI drawer is a sheet over the active pane's terminal: it spans
//! the pane's full width and starts just below the strip of terminal at the
//! top, so there is no width to resize and no edge to drag. The controller
//! keeps the width of a tab's drawer for now, because the workspace still
//! records it; nothing on screen reads it.
