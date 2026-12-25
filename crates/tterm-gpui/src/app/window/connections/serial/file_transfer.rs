//! The XMODEM and YMODEM controls at the end of the send bar.
//!
//! It mirrors `SerialFileTransfer.tsx`: pick the protocol, then send files to
//! the device or receive what it sends. A YMODEM receive names its files, so
//! it asks for a folder; an XMODEM receive is one file, so it asks where to
//! save it. The transfer itself shows in the window's transfer panel.

use std::path::PathBuf;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Div, FontWeight, PathPromptOptions, Role, SharedString, Stateful, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::serial::xmodem::XmodemProtocol;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{FILE_DOWN, FILE_UP};
use tterm_ui::tokens::gpui::hsla;

use super::actions::SerialRequest;
use super::{SEND_FILE_ID, SEND_PROTOCOL_ID, SEND_RECEIVE_ID, SerialTabBar};

/// The protocols the selector offers, in the WebView's order.
const PROTOCOLS: [XmodemProtocol; 3] = [
    XmodemProtocol::Xmodem,
    XmodemProtocol::Xmodem1k,
    XmodemProtocol::Ymodem,
];
/// The file name an XMODEM receive suggests.
const RECEIVED_FILE: &str = "received.bin";

impl SerialTabBar {
    /// The protocol choice and the two transfer actions.
    pub(super) fn render_file_transfer(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label: SharedString = self.text(cx, keys::serial::SEND_PROTOCOL).into();
        let mut controls = div()
            .id(SEND_PROTOCOL_ID)
            .debug_selector(|| SEND_PROTOCOL_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .pl(px(4.0))
            .border_l(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .role(Role::Group)
            .aria_label(label);
        for protocol in PROTOCOLS {
            controls = controls.child(self.protocol_chip(protocol).on_click(cx.listener(
                move |bar, _, _, cx| {
                    bar.select_protocol(protocol, cx);
                },
            )));
        }
        controls
            .child(
                self.transfer_action(
                    SEND_FILE_ID,
                    self.text(cx, keys::serial::SEND_FILE),
                    self.text(cx, keys::serial::SEND_FILE_HINT),
                    FILE_UP,
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.send_files(cx))),
            )
            .child(
                self.transfer_action(
                    SEND_RECEIVE_ID,
                    self.text(cx, keys::serial::SEND_RECEIVE),
                    self.text(cx, keys::serial::SEND_RECEIVE_HINT),
                    FILE_DOWN,
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.receive_files(cx))),
            )
    }

    /// One protocol the selector offers.
    fn protocol_chip(&self, protocol: XmodemProtocol) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label: SharedString = protocol_label(protocol).into();
        let active = self.state.protocol == protocol;
        let selector = format!("{SEND_PROTOCOL_ID}-{}", protocol_slug(protocol));
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(px(22.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .text_size(px(10.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(
                if active {
                    colors.primary
                } else {
                    colors.muted_foreground
                },
                1.0,
            ))
            .when(active, move |chip| {
                chip.bg(hsla(colors.primary, 0.12))
                    .border(px(1.0))
                    .border_color(hsla(colors.primary, 0.32))
            })
            .when(!active, move |chip| {
                chip.hover(move |chip| chip.bg(hsla(colors.muted, 1.0)))
            })
            .child(label)
    }

    /// One transfer action with its icon and hint.
    fn transfer_action(
        &self,
        id: &'static str,
        label: String,
        hint: String,
        icon: &'static [u8],
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let aria: SharedString = label.clone().into();
        button(
            id,
            "",
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(aria)
        .cursor_pointer()
        .gap(px(4.0))
        .px(px(6.0))
        .h(px(22.0))
        .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
        .child(
            gpui_kit::svg()
                .data(icon)
                .size(px(12.0))
                .text_color(hsla(colors.muted_foreground, 1.0)),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(label),
        )
    }

    /// Switches the protocol every later transfer uses.
    pub(super) fn select_protocol(&mut self, protocol: XmodemProtocol, cx: &mut Context<Self>) {
        if self.state.protocol == protocol {
            return;
        }
        self.state.protocol = protocol;
        cx.notify();
    }

    /// Asks which local files to send, then starts the upload.
    pub(super) fn send_files(&mut self, cx: &mut Context<Self>) {
        let protocol = self.state.protocol;
        let title = self.text_with(
            cx,
            keys::serial::SEND_FILE_DIALOG_TITLE,
            &[("protocol", ArgumentValue::Text(protocol_label(protocol)))],
        );
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: protocol == XmodemProtocol::Ymodem,
            prompt: Some(title.into()),
        });
        cx.spawn(async move |bar, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let paths = picked_paths(paths);
            if paths.is_empty() {
                return;
            }
            let _ = bar.update(cx, |bar, cx| {
                bar.start_transfer(
                    SerialRequest::SendFiles { protocol, paths },
                    keys::serial::SEND_FILE_FAILED,
                    cx,
                );
            });
        })
        .detach();
    }

    /// Asks where the device's files should go, then starts the download.
    pub(super) fn receive_files(&mut self, cx: &mut Context<Self>) {
        let protocol = self.state.protocol;
        let title = self.text_with(
            cx,
            keys::serial::SEND_RECEIVE_DIALOG_TITLE,
            &[("protocol", ArgumentValue::Text(protocol_label(protocol)))],
        );
        if protocol == XmodemProtocol::Ymodem {
            // YMODEM names each file it sends, so it needs a folder rather
            // than one file name.
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(title.into()),
            });
            cx.spawn(async move |bar, cx| {
                let Ok(Ok(Some(paths))) = receiver.await else {
                    return;
                };
                let Some(destination) = picked_paths(paths).into_iter().next() else {
                    return;
                };
                let _ = bar.update(cx, |bar, cx| {
                    bar.start_transfer(
                        SerialRequest::ReceiveFiles {
                            protocol,
                            destination,
                        },
                        keys::serial::SEND_RECEIVE_FAILED,
                        cx,
                    );
                });
            })
            .detach();
            return;
        }
        let receiver = cx.prompt_for_new_path(&save_directory(), Some(RECEIVED_FILE));
        cx.spawn(async move |bar, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let _ = bar.update(cx, |bar, cx| {
                bar.start_transfer(
                    SerialRequest::ReceiveFiles {
                        protocol,
                        destination: path.to_string_lossy().into_owned(),
                    },
                    keys::serial::SEND_RECEIVE_FAILED,
                    cx,
                );
            });
        })
        .detach();
    }

    /// Starts one transfer, reporting a failure against the action that asked.
    fn start_transfer(
        &mut self,
        request: SerialRequest,
        failure: TranslationKey,
        cx: &mut Context<Self>,
    ) {
        self.run_action(request, failure, cx, |_, cx| cx.notify());
    }
}

/// The name a protocol shows.
fn protocol_label(protocol: XmodemProtocol) -> &'static str {
    match protocol {
        XmodemProtocol::Xmodem => "XMODEM",
        XmodemProtocol::Xmodem1k => "XMODEM-1K",
        XmodemProtocol::Ymodem => "YMODEM",
    }
}

/// The selector suffix a protocol uses.
fn protocol_slug(protocol: XmodemProtocol) -> &'static str {
    match protocol {
        XmodemProtocol::Xmodem => "xmodem",
        XmodemProtocol::Xmodem1k => "xmodem1k",
        XmodemProtocol::Ymodem => "ymodem",
    }
}

/// The picked paths as strings, in the order the user picked them.
fn picked_paths(paths: Vec<PathBuf>) -> Vec<String> {
    paths
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

/// The folder the save dialog opens in.
fn save_directory() -> PathBuf {
    tterm_core::profiles::parser::paths::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}
