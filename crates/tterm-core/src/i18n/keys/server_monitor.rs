//! Catalogue keys for the server monitor bar and its expanded panel.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The bar's own states.
    LOADING => "serverMonitor.loading",
    DISCONNECTED => "serverMonitor.disconnected",
    UNSUPPORTED => "serverMonitor.unsupported",
    UNSUPPORTED_OS => "serverMonitor.unsupportedOs",
    STALE => "serverMonitor.stale",
    // Copying the host's address.
    COPY_IP => "serverMonitor.copyIp",
    COPY_IP_SUCCESS => "serverMonitor.copyIpSuccess",
    COPY_IP_FAILED => "serverMonitor.copyIpFailed",
    COPY_IP_FAILED_DESCRIPTION => "serverMonitor.copyIpFailedDescription",
    NETWORK_LATENCY => "serverMonitor.networkLatency",
    // The panel's controls.
    EXPAND => "serverMonitor.expand",
    COLLAPSE => "serverMonitor.collapse",
    RESIZE => "serverMonitor.resize",
    // The panel's tabs.
    TAB_OVERVIEW => "serverMonitor.tabs.overview",
    TAB_CPU => "serverMonitor.tabs.cpu",
    TAB_MEMORY => "serverMonitor.tabs.memory",
    TAB_NETWORK => "serverMonitor.tabs.network",
    TAB_DISK => "serverMonitor.tabs.disk",
    // Network figures.
    DOWNLOAD => "serverMonitor.download",
    UPLOAD => "serverMonitor.upload",
    INTERFACE => "serverMonitor.interface",
    RECEIVED => "serverMonitor.received",
    TRANSMITTED => "serverMonitor.transmitted",
    ERRORS => "serverMonitor.errors",
    DROPPED => "serverMonitor.dropped",
    // Host figures.
    LOAD_AVERAGE => "serverMonitor.loadAverage",
    UPTIME => "serverMonitor.uptime",
    AVAILABLE => "serverMonitor.available",
    USED => "serverMonitor.used",
    TOTAL => "serverMonitor.total",
    PHYSICAL_MEMORY => "serverMonitor.physicalMemory",
    SWAP => "serverMonitor.swap",
    NOT_CONFIGURED => "serverMonitor.notConfigured",
    // History charts.
    HISTORY => "serverMonitor.history",
    NO_TREND => "serverMonitor.noTrend",
    // Disks.
    ROOT_FILESYSTEM => "serverMonitor.rootFilesystem",
    PRIMARY_DISK => "serverMonitor.primaryDisk",
    FILESYSTEM => "serverMonitor.filesystem",
    NO_DISKS => "serverMonitor.noDisks",
}
