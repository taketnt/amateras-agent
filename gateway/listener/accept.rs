//! Version 2 acceptor protocol over an explicitly supplied private channel.
//! Handles are owned values so malformed messages cannot leak a descriptor.
use std::io;
pub const READY: &[u8] = b"ready:2";
pub const GO: &[u8] = b"go";
pub const ACK: &[u8] = b"ok:2";
pub const LEND: &[u8] = b"lend";
pub const LENT: &[u8] = b"l";
pub const CONNECTION: &[u8] = b"c";
pub enum Event {
    Owner(Vec<u8>),
    Readable,
}
/// The host owns polling and descriptor transfer, using non-inheritable handles.
pub trait AcceptHost {
    type Listener;
    type Connection;
    fn signal(&mut self, data: &[u8]) -> io::Result<()>;
    fn receive_listener(&mut self) -> io::Result<(Vec<u8>, Vec<Self::Listener>)>;
    fn prepare(&mut self, listener: &Self::Listener) -> io::Result<()>;
    fn poll(&mut self, listener: &Self::Listener) -> io::Result<Event>;
    fn lend(&mut self, tag: &[u8], listener: &Self::Listener) -> io::Result<()>;
    fn accept(&mut self, listener: &Self::Listener) -> io::Result<Self::Connection>;
    fn forward(&mut self, tag: &[u8], connection: Self::Connection) -> io::Result<()>;
}
pub fn serve(host: &mut impl AcceptHost) -> io::Result<()> {
    host.signal(READY)?;
    let (message, mut handles) = host.receive_listener()?;
    if message != GO || handles.len() != 1 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let listener = handles.pop().ok_or(io::ErrorKind::InvalidData)?;
    host.prepare(&listener)?;
    host.signal(ACK)?;
    loop {
        match host.poll(&listener)? {
            Event::Owner(message) if message == LEND => host.lend(LENT, &listener)?,
            Event::Owner(_) => return Ok(()),
            Event::Readable => match host.accept(&listener) {
                Ok(connection) => host.forward(CONNECTION, connection)?,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue
                }
                Err(e) => return Err(e),
            },
        }
    }
}
