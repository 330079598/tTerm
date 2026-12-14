//! Serial services on the shared services: a tab's control lines, its port
//! writes, its file transfers and the send history it keeps.

use crate::serial::PulseSerialLineInput;
use crate::serial::SendSerialBreakInput;
use crate::serial::SerialPortEntry;
use crate::serial::SetSerialSignalsInput;
use crate::serial::SetSerialViewInput;
use crate::serial::WriteSerialBytesInput;
use crate::serial::history::DeleteSerialSendInput;
use crate::serial::history::RecordSerialSendInput;
use crate::serial::history::SerialSend;
use crate::serial::history::clear_serial_sends_service;
use crate::serial::history::delete_serial_send_service;
use crate::serial::history::list_serial_sends_service;
use crate::serial::history::record_serial_send_service;
use crate::serial::list_serial_ports_service;
use crate::serial::pulse_serial_line_service;
use crate::serial::send_serial_break_service;
use crate::serial::set_serial_signals_service;
use crate::serial::set_serial_view_service;
use crate::serial::write_serial_bytes_service;
use crate::serial::xmodem::SerialReceiveFilesInput;
use crate::serial::xmodem::SerialSendFilesInput;
use crate::serial::xmodem::serial_receive_files_service;
use crate::serial::xmodem::serial_send_files_service;
use crate::services::AppServices;

impl AppServices {
    /// The serial ports this machine has, for the connection dialog's picker.
    pub async fn list_serial_ports(&self) -> Result<Vec<SerialPortEntry>, String> {
        list_serial_ports_service().await
    }

    /// Sets a serial tab's DTR and RTS lines; a line left out keeps its level.
    pub async fn set_serial_signals(&self, input: SetSerialSignalsInput) -> Result<(), String> {
        set_serial_signals_service(self.session.ptys.clone(), input).await
    }

    /// Inverts one line for a moment and restores it, the way boards such as
    /// the ESP32 or Arduino are reset from their USB serial adapter.
    pub async fn pulse_serial_line(&self, input: PulseSerialLineInput) -> Result<(), String> {
        pulse_serial_line_service(self.session.ptys.clone(), input).await
    }

    /// Sends bytes to a serial tab's port as they are, without the line
    /// ending or charset typed text gets: what its send bar's hex mode sends.
    pub async fn write_serial_bytes(&self, input: WriteSerialBytesInput) -> Result<(), String> {
        write_serial_bytes_service(
            crate::connection_context::log(self),
            self.session.ptys.clone(),
            self.session.zmodem.clone(),
            input,
        )
        .await
    }

    /// Shows what a serial tab receives in hex, or as text again, from now on
    /// or from when its device comes back.
    pub async fn set_serial_view(&self, input: SetSerialViewInput) -> Result<(), String> {
        set_serial_view_service(self.session.ptys.clone(), input).await
    }

    /// Sends a break to a serial tab's device for a moment.
    pub async fn send_serial_break(&self, input: SendSerialBreakInput) -> Result<(), String> {
        send_serial_break_service(self.session.ptys.clone(), input).await
    }

    /// Sends files to a serial tab's device. Returns once the transfer starts;
    /// its progress shows in the transfer list, like a ZMODEM transfer's.
    pub async fn serial_send_files(&self, input: SerialSendFilesInput) -> Result<(), String> {
        serial_send_files_service(
            self.shared.events.clone(),
            self.session.ptys.clone(),
            self.session.zmodem.clone(),
            input,
        )
        .await
    }

    /// Receives files a serial tab's device sends: over XMODEM into the file
    /// `destination`, over YMODEM into the folder `destination`, under the
    /// names the device gives. Returns once the transfer starts.
    pub async fn serial_receive_files(&self, input: SerialReceiveFilesInput) -> Result<(), String> {
        serial_receive_files_service(
            self.shared.events.clone(),
            self.session.ptys.clone(),
            self.session.zmodem.clone(),
            input,
        )
        .await
    }

    /// The connection's sends, newest first.
    pub async fn list_serial_sends(
        &self,
        connection_key: String,
    ) -> Result<Vec<SerialSend>, String> {
        list_serial_sends_service(connection_key).await
    }

    /// Records a send, moving it to the top when it was sent before; returns
    /// the connection's sends.
    pub async fn record_serial_send(
        &self,
        input: RecordSerialSendInput,
    ) -> Result<Vec<SerialSend>, String> {
        record_serial_send_service(input).await
    }

    /// Forgets one send; returns the connection's sends.
    pub async fn delete_serial_send(
        &self,
        input: DeleteSerialSendInput,
    ) -> Result<Vec<SerialSend>, String> {
        delete_serial_send_service(input).await
    }

    /// Forgets everything the connection's send bar sent.
    pub async fn clear_serial_sends(&self, connection_key: String) -> Result<(), String> {
        clear_serial_sends_service(connection_key).await
    }
}
