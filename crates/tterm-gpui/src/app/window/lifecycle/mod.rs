//! Window startup, teardown and platform lifecycle.

#[cfg(all(feature = "automation", debug_assertions))]
pub(in crate::app::window) mod automation;
pub(in crate::app::window) mod background;
pub(in crate::app::window) mod events;
pub(in crate::app::window) mod failed_tab;
pub(in crate::app::window) mod generation;
pub(in crate::app::window) mod history;
pub(in crate::app) mod native_bridge;
pub(in crate::app::window) mod p5_platform;
#[cfg(test)]
pub(in crate::app::window) mod p5_platform_tests;
pub(in crate::app) mod production;
pub(in crate::app) mod startup_error;
pub(in crate::app::window) mod startup_unlock;
