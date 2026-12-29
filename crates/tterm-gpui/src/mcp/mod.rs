//! The GPUI application's MCP backend, UI snapshot pump and endpoint startup.

pub(crate) mod activity;
pub(crate) mod approval;
pub(crate) mod audit;
pub(crate) mod auth;
pub(crate) mod backend;
pub(crate) mod catalog;
pub(crate) mod context;
pub(crate) mod endpoint_host;
pub(crate) mod indicator;
pub(crate) mod mapping;
pub(crate) mod pump;
pub(crate) mod read_mark;
pub(crate) mod sessions;
pub(crate) mod startup;

#[cfg(test)]
mod activity_tests;
#[cfg(test)]
mod indicator_tests;
#[cfg(test)]
mod tests;
