//! Main-window startup: build the persistence entity, open the window with
//! the saved options, and attach the gated close handler.

use std::sync::{Arc, Mutex};

use gpui_kit::{
    AnyWindowHandle, App, AppContext, Entity, Render, Task, Window, WindowBackgroundAppearance,
};

use super::Platform;
use super::config;
use super::state::{InitialWindowState, SaveQueue, SavedWindowState, WindowGeometry};

/// The result of opening the main window.
pub struct Opened<V> {
    pub handle: AnyWindowHandle,
    pub root: Entity<V>,
    pub geometry: Entity<WindowGeometry>,
}

/// Opens the main window with an opaque background and leaves title,
/// activation and app-specific view wiring to the caller.
pub fn open<V: Render + 'static>(
    cx: &mut App,
    initial: InitialWindowState,
    shared_geometry: Arc<Mutex<Option<SavedWindowState>>>,
    queue: SaveQueue,
    app_id: &str,
    build: impl FnOnce(&mut App, Entity<WindowGeometry>, &Window) -> Entity<V> + 'static,
) -> Task<Result<Opened<V>, String>> {
    open_with_background(
        cx,
        initial,
        shared_geometry,
        queue,
        app_id,
        WindowBackgroundAppearance::Opaque,
        build,
    )
}

/// Opens the main window with the background the saved blur settings ask the
/// platform for, and leaves title, activation and app-specific view wiring to
/// the caller.
pub fn open_with_background<V: Render + 'static>(
    cx: &mut App,
    initial: InitialWindowState,
    shared_geometry: Arc<Mutex<Option<SavedWindowState>>>,
    queue: SaveQueue,
    app_id: &str,
    window_background: WindowBackgroundAppearance,
    build: impl FnOnce(&mut App, Entity<WindowGeometry>, &Window) -> Entity<V> + 'static,
) -> Task<Result<Opened<V>, String>> {
    let plan = config::plan_for(cx, &initial, app_id, Platform::current())
        .with_window_background(window_background);
    let geometry = cx.new(|_| WindowGeometry::new(plan.saved, shared_geometry, queue));
    let geometry_for_build = geometry.clone();
    let open_task = gpui_kit::open_window(plan.options, cx, move |window, cx| {
        build(cx, geometry_for_build, window)
    });
    cx.spawn(async move |cx| {
        let (handle, root) = open_task.await.map_err(|error| error.to_string())?;
        cx.update(|cx| {
            handle.update(cx, |_, window, cx| {
                super::root_surface::sync(
                    window,
                    cx,
                    window_background != WindowBackgroundAppearance::Opaque,
                );
                geometry.update(cx, |geometry, cx| geometry.observe(window, cx));
            })
        })
        .map_err(|error| error.to_string())?;
        Ok(Opened {
            handle,
            root,
            geometry,
        })
    })
}
