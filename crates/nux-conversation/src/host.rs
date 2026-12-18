//! Which device, and whose record an entry steps.

use nux_machine::Side;

/// One of the person's devices the harness plays, by its number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClientId(pub u8);

impl ClientId {
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// The host whose record an entry steps: the server's, or a client's copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Host {
    Server,
    Client(ClientId),
}

impl Host {
    /// The side its record's events carry.
    pub fn side(self) -> Side {
        match self {
            Host::Server => Side::Server,
            Host::Client(_) => Side::Client,
        }
    }
}
