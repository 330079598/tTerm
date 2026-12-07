//! Tauri commands for manual ZMODEM control: `zmodem_cancel` covers both
//! directions; `zmodem_start_send` starts an upload once the frontend has
//! resolved which local files to send in response to a
//! `zmodem-send-requested-{tabId}` event; `zmodem_arm_manual_detect` backs
//! the "Send/Receive Files via ZMODEM" keymap actions, the fallback for
//! when auto-detection is off or missed a trigger.
//!
//! Each one only converts its IPC arguments; the work lives in
//! `tterm_core::zmodem::service`, which the GPUI client calls too.

use tterm_core::zmodem::service::{
    ZmodemArmManualDetectInput, ZmodemCancelInput, ZmodemStartSendInput,
};

/// Cancels an in-progress or armed-but-not-yet-started ZMODEM transfer for
/// `tab_id`: flags it so a running send/receive loop stops treating further
/// bytes as protocol on its next iteration, best-effort writes the standard
/// abort sequence straight to the peer so a real `rz`/`sz` notices
/// immediately instead of waiting out its own timeout, and — if a send was
/// armed but the user never finished picking files — tears down that
/// registration directly, since nothing is polling `cancel_requested` yet.
#[tauri::command]
pub fn zmodem_cancel(
    tab_id: String,
    session_nonce: u32,
    services: tauri::State<'_, std::sync::Arc<tterm_core::services::AppServices>>,
) -> Result<(), String> {
    tterm_core::zmodem::service::zmodem_cancel_service(
        services.session.ptys.clone(),
        services.session.zmodem.clone(),
        services.session.zmodem_armed_send.clone(),
        ZmodemCancelInput {
            tab_id,
            session_nonce,
        },
    )
}

/// Starts sending `local_paths` in response to a `zmodem-send-requested`
/// event (an `rz`-style trigger already armed the tab — see `arm_send`).
/// Spawns a dedicated thread and returns immediately; progress flows back
/// through the same `zmodem-transfer-*-{tabId}` events the receive
/// direction uses.
#[tauri::command]
pub fn zmodem_start_send(
    tab_id: String,
    session_nonce: u32,
    local_paths: Vec<String>,
    services: tauri::State<'_, std::sync::Arc<tterm_core::services::AppServices>>,
) -> Result<(), String> {
    tterm_core::zmodem::service::zmodem_start_send_service(
        services.shared.events.clone(),
        services.session.zmodem.clone(),
        services.session.zmodem_armed_send.clone(),
        ZmodemStartSendInput {
            tab_id,
            session_nonce,
            local_paths,
        },
    )
}

/// Forces ZMODEM detection on for `tab_id`'s very next `rz`/`sz` invite,
/// even if `zmodem_auto_detect_enabled` is off — the fallback for a user
/// who keeps auto-detect off but wants it for one transfer, or whose
/// trigger genuinely got missed.
#[tauri::command]
pub fn zmodem_arm_manual_detect(
    tab_id: String,
    session_nonce: u32,
    services: tauri::State<'_, std::sync::Arc<tterm_core::services::AppServices>>,
) -> Result<(), String> {
    tterm_core::zmodem::service::zmodem_arm_manual_detect_service(
        services.session.ptys.clone(),
        services.session.zmodem_manual_detect.clone(),
        ZmodemArmManualDetectInput {
            tab_id,
            session_nonce,
        },
    )
}
