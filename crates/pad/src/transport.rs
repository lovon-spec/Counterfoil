//! A blocking session over any byte stream, such as a TCP connection.
//!
//! On the stream each frame is preceded by its length as a 4-byte
//! little-endian integer. The length is not authenticated and need not be:
//! tampering with it can only make frames fail verification or stall the
//! stream, which a network attacker can do anyway.
//!
//! # Limits of this layer
//!
//! This is a blocking, single-threaded session for tests and simple tools.
//!
//! * It sets no deadlines. Give the stream read and write timeouts, or a
//!   silent peer holds the channel for as long as it likes.
//! * `send` does not read. Two ends that each send more than the transport
//!   buffers before reading will block each other.
//!
//! The validator's network layer will be event-driven and replace it.
//!
//! The stream may be wrapped in TLS for operational reasons. Nothing here
//! relies on it, and every guarantee holds over a plain connection that the
//! adversary reads and rewrites at will.

use crate::channel::{Channel, ChannelError, Incoming, HEADER_LEN, TAG_LEN};
use crate::store::BlockStore;
use crate::PadError;
use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read, Write};

#[derive(Debug)]
pub enum SessionError {
    Io(io::Error),
    /// A local fault, such as an exhausted or corrupt pad.
    Channel(ChannelError),
    /// The stream announced a frame larger than any valid one. Framing cannot
    /// be recovered; the connection must be reopened.
    FrameTooLarge,
    /// The peer sent more than a few data frames before its hello.
    EarlyData,
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SessionError {}

impl From<io::Error> for SessionError {
    fn from(e: io::Error) -> Self {
        SessionError::Io(e)
    }
}

impl From<ChannelError> for SessionError {
    fn from(e: ChannelError) -> Self {
        SessionError::Channel(e)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Message {
    pub msg_type: u8,
    pub body: Vec<u8>,
    pub encrypted: bool,
}

/// Write one frame, preceded by its length.
pub fn write_frame<T: Write>(io: &mut T, frame: &[u8]) -> io::Result<()> {
    io.write_all(&(frame.len() as u32).to_le_bytes())?;
    io.write_all(frame)?;
    io.flush()
}

/// Read one length-prefixed frame of at most `max_frame` bytes.
pub fn read_frame<T: Read>(io: &mut T, max_frame: usize) -> Result<Vec<u8>, SessionError> {
    let mut len = [0u8; 4];
    io.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > max_frame {
        return Err(SessionError::FrameTooLarge);
    }
    let mut frame = vec![0u8; len];
    io.read_exact(&mut frame)?;
    Ok(frame)
}

/// An established connection to the peer of a [`Channel`].
pub struct Session<S: BlockStore, T: Read + Write> {
    channel: Channel<S>,
    io: T,
    max_frame: usize,
    backlog: VecDeque<Message>,
    dropped_frames: u64,
    rotation_requested: bool,
}

/// Data frames tolerated before the peer's hello.
const MAX_EARLY_FRAMES: usize = 8;

impl<S: BlockStore, T: Read + Write> Session<S, T> {
    /// Run connection establishment over `io` and return once the peer's
    /// hello has been processed. On failure the channel is handed back, so
    /// the caller can retry on a new connection without reopening the pads.
    #[allow(clippy::result_large_err)] // handing the channel back by value is the point
    pub fn establish(channel: Channel<S>, io: T) -> Result<Self, (Channel<S>, SessionError)> {
        let max_frame = HEADER_LEN + channel.max_body() + TAG_LEN;
        let mut session = Self { channel, io, max_frame, backlog: VecDeque::new(), dropped_frames: 0, rotation_requested: false };
        match session.handshake() {
            Ok(()) => Ok(session),
            Err(e) => Err((session.channel, e)),
        }
    }

    fn handshake(&mut self) -> Result<(), SessionError> {
        let hello = self.channel.connect()?;
        write_frame(&mut self.io, &hello)?;
        while !self.channel.is_established() {
            if let Some(message) = self.pump()? {
                if self.backlog.len() == MAX_EARLY_FRAMES {
                    return Err(SessionError::EarlyData);
                }
                self.backlog.push_back(message);
            }
        }
        Ok(())
    }

    /// Read and process one frame. Returns the message if it carried data.
    fn pump(&mut self) -> Result<Option<Message>, SessionError> {
        let frame = read_frame(&mut self.io, self.max_frame)?;
        match self.channel.open(&frame) {
            Ok(Incoming::Data { msg_type, body, encrypted }) => Ok(Some(Message { msg_type, body, encrypted })),
            Ok(Incoming::Hello) => {
                if let Some(reply) = self.channel.hello_reply()? {
                    write_frame(&mut self.io, &reply)?;
                }
                Ok(None)
            }
            // A frame that does not verify is dropped and the session goes
            // on. Closing it would let anyone who can inject one frame cut
            // the link.
            Err(
                ChannelError::BadTag
                | ChannelError::Replay
                | ChannelError::Malformed
                | ChannelError::WrongChannel
                | ChannelError::UnsupportedVersion
                | ChannelError::BodyTooLarge
                | ChannelError::Pad(PadError::BadEpoch | PadError::OutOfRange | PadError::BadEncRange),
            ) => {
                self.dropped_frames += 1;
                // Under sustained forgery, ask for a new key without waiting
                // for the next connection.
                if self.channel.needs_key_rotation() && !self.rotation_requested {
                    self.rotation_requested = true;
                    let hello = self.channel.hello()?;
                    write_frame(&mut self.io, &hello)?;
                }
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn send(&mut self, msg_type: u8, body: &[u8], encrypt: bool) -> Result<(), SessionError> {
        let frame = self.channel.seal(msg_type, body, encrypt)?;
        Ok(write_frame(&mut self.io, &frame)?)
    }

    /// Block until the next data message arrives.
    pub fn recv(&mut self) -> Result<Message, SessionError> {
        loop {
            if let Some(message) = self.backlog.pop_front() {
                return Ok(message);
            }
            if let Some(message) = self.pump()? {
                return Ok(message);
            }
        }
    }

    /// Frames received on this session that were rejected and dropped.
    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    pub fn channel(&self) -> &Channel<S> {
        &self.channel
    }

    /// End the session, keeping the channel for the next connection.
    /// Erasures are made durable on the way out, as far as the store allows.
    pub fn into_channel(mut self) -> Channel<S> {
        let _ = self.channel.flush();
        self.channel
    }
}
