// The receive direction is wired; several send-direction items
// (`begin_send`, `send_chunk`, `finish_send`, the `Send*` engine states, a
// few frame types/constants) stay unused until the send wiring gives them
// a real caller. Drop this once that wiring lands.

pub mod consts;
pub mod crc;
pub mod engine;
pub mod frame;
