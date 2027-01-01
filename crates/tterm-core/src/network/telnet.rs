//! Streaming Telnet framing. A command or subnegotiation can span any number
//! of TCP reads. Only the option and first argument of a subcommand are needed.
const IAC: u8 = 255;
const DO: u8 = 253;
const DONT: u8 = 254;
const WILL: u8 = 251;
const WONT: u8 = 252;
const SB: u8 = 250;
const SE: u8 = 240;
const ECHO: u8 = 1;
const SGA: u8 = 3;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;

#[derive(Default, Clone, Copy)]
enum State {
    #[default]
    Data,
    Command,
    Option(u8),
    Sub,
    SubCommand,
}

#[derive(Default)]
pub(super) struct Telnet {
    state: State,
    sub: Vec<u8>,
    local: [bool; 32],
    remote: [bool; 32],
    after_cr: bool,
    size: (u16, u16),
}

fn quote(out: &mut Vec<u8>, byte: u8) {
    out.push(byte);
    if byte == IAC {
        out.push(IAC);
    }
}

impl Telnet {
    pub(super) fn resize(&mut self, size: (u16, u16), reply: &mut Vec<u8>) {
        self.size = size;
        if self.local[NAWS as usize] {
            reply.extend([IAC, SB, NAWS]);
            for byte in size.1.to_be_bytes().into_iter().chain(size.0.to_be_bytes()) {
                quote(reply, byte);
            }
            reply.extend([IAC, SE]);
        }
    }

    fn negotiate(&mut self, command: u8, option: u8, reply: &mut Vec<u8>) {
        let (enabled, supported, yes, no) = match command {
            DO | DONT => (
                &mut self.local,
                matches!(option, SGA | TTYPE | NAWS),
                WILL,
                WONT,
            ),
            _ => (&mut self.remote, matches!(option, ECHO | SGA), DO, DONT),
        };
        let request = matches!(command, DO | WILL);
        if !supported {
            if request {
                reply.extend([IAC, no, option]);
            }
            return;
        }
        let flag = &mut enabled[option as usize];
        if *flag == request {
            return;
        }
        *flag = request;
        reply.extend([IAC, if request { yes } else { no }, option]);
        if command == DO && option == NAWS {
            self.resize(self.size, reply);
        }
    }

    pub(super) fn receive(&mut self, bytes: &[u8], reply: &mut Vec<u8>) -> Vec<u8> {
        let mut data = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            self.state = match self.state {
                State::Data if byte == IAC => State::Command,
                State::Command if byte == IAC => {
                    data.push(IAC);
                    self.after_cr = false;
                    State::Data
                }
                State::Data => {
                    if !(self.after_cr && byte == 0) {
                        data.push(byte);
                    }
                    self.after_cr = byte == b'\r';
                    State::Data
                }
                State::Command => match byte {
                    DO | DONT | WILL | WONT => State::Option(byte),
                    SB => {
                        self.sub.clear();
                        State::Sub
                    }
                    _ => State::Data,
                },
                State::Option(command) => {
                    self.negotiate(command, byte, reply);
                    State::Data
                }
                State::Sub if byte == IAC => State::SubCommand,
                State::SubCommand if byte == SE => {
                    if self.sub == [TTYPE, 1] && self.local[TTYPE as usize] {
                        reply.extend([IAC, SB, TTYPE, 0]);
                        reply.extend(b"xterm-256color");
                        reply.extend([IAC, SE]);
                    }
                    State::Data
                }
                State::Sub | State::SubCommand => {
                    if self.sub.len() < 3 {
                        self.sub.push(byte);
                    }
                    State::Sub
                }
            };
        }
        data
    }

    pub(super) fn input(bytes: &[u8], out: &mut Vec<u8>) {
        for (i, &byte) in bytes.iter().enumerate() {
            quote(out, byte);
            if byte == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
                out.push(b'\n');
            }
        }
    }
}
