//! The order of a launch, a reconnect and a close (the build plan's 2.3,
//! 2.5 and 2.8), each a list of named steps.
//!
//! A host walks a list and does each step as it comes to it, so the order
//! is written here once and every host follows the same one. What a step
//! does is the host's, with the device's rules this crate holds; where a
//! step reads the server or a connection, the host has them. Anything a
//! host does that is not on a list, it does before or after the walk.

/// One step of a launch: the app opens on the device ([`LAUNCH`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// With a connection, the device asks the server whether its copy is
    /// current before it runs anything (the build plan's 2.5, working
    /// choice 21), and hears the answer ([`crate::Device::answer`]): a
    /// copy that is not current closes and nothing is run on it. The
    /// answer also says when the server last heard from her. With no
    /// connection it asks nothing.
    AsksIfCurrent,
    /// With a copy and its app still closed, the device catches up (the
    /// build plan's 2.5): it delivers each wake its copy asked for while
    /// the app was closed, at its own moment, in time order, with her
    /// still away from when it counts her away
    /// ([`crate::Device::away_from`]), in the order
    /// [`crate::Device::catch_up_next`] gives, and stops after
    /// [`crate::CATCH_UP_LIMIT`]. It says nothing until it is done.
    CatchesUp,
    /// The app is open ([`crate::Device::opens`]): from here on its copy
    /// runs as an open app's. A host that also delivers moments of its
    /// own up to the opening delivers them here.
    Opens,
    /// The device owes the app's word that it is open and she is here
    /// (the build plan's 2.8), after what it owes already.
    SaysItIsOpen,
    /// The device learns the opening's own values, she is here and when she
    /// was last seen, and its copy is given, in one `known` at the
    /// opening's moment, what the device knows that the copy does not, then
    /// those values ([`crate::Device::opening_known`]).
    GivesWhatItKnows,
    /// With a connection, it says everything it has still to say, in
    /// order.
    SaysWhatIsUnsaid,
    /// Its copy is given the latest environment said while the app was
    /// closed, once, then each place said while it was closed, once, in
    /// the order first said.
    GivesWhatWasSaidWhileClosed,
    /// With a connection as the launch began, it hears from the server:
    /// it says first whether the app is open ([`crate::Device::asked`])
    /// and what it still has to say, then hears the counts, the facts the
    /// server works out, and the offer.
    HearsFromTheServer,
    /// It asks the server about each call its copy has out.
    AsksAboutCallsOut,
}

/// A launch, in order.
pub const LAUNCH: &[Launch] = &[
    Launch::AsksIfCurrent,
    Launch::CatchesUp,
    Launch::Opens,
    Launch::SaysItIsOpen,
    Launch::GivesWhatItKnows,
    Launch::SaysWhatIsUnsaid,
    Launch::GivesWhatWasSaidWhileClosed,
    Launch::HearsFromTheServer,
    Launch::AsksAboutCallsOut,
];

/// One step of a reconnect: the device gets a connection again
/// ([`RECONNECT`]). The first three are done only when, as the connection
/// came, the device had a copy and its app was closed
/// ([`crate::Device::closed`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconnect {
    /// With a copy and its app closed, as in a launch
    /// ([`Launch::AsksIfCurrent`]).
    AsksIfCurrent,
    /// With a copy and its app closed, as in a launch
    /// ([`Launch::CatchesUp`]).
    CatchesUp,
    /// With a copy that is running and its app still closed, the copy is
    /// given, in one `known` at the present moment, what the device
    /// learned after the last wake it caught up on ([`crate::Device::news`]),
    /// as an opening gives it: the ending it says is the copy as it stands
    /// now.
    GivesWhatItLearned,
    /// It hears from the server, as in a launch
    /// ([`Launch::HearsFromTheServer`]): what it has still to say goes
    /// first, in order, its ending last.
    HearsFromTheServer,
    /// It asks the server about each call its copy has out.
    AsksAboutCallsOut,
}

/// A reconnect, in order.
pub const RECONNECT: &[Reconnect] = &[
    Reconnect::AsksIfCurrent,
    Reconnect::CatchesUp,
    Reconnect::GivesWhatItLearned,
    Reconnect::HearsFromTheServer,
    Reconnect::AsksAboutCallsOut,
];

/// One step of a close: the app closes on the device, or is killed
/// ([`CLOSE`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Close {
    /// The app is closed, and the device remembers when
    /// ([`crate::Device::closes`]).
    Closes,
    /// The device learns its own close: she is not here, and when she was
    /// last seen. Its copy steps on it, and what that closing step leaves
    /// the device to say is owed then ([`crate::Device::after_step`]).
    LearnsItsClose,
    /// It owes the app's word that it is closed, and when
    /// ([`crate::Outbox::owe_closed`]): after everything it owes already,
    /// the closing step's saves and an unsaid ending included, since it is
    /// the last thing that happened while the app was open (the build
    /// plan's 2.3 and 2.8).
    OwesTheClosedWord,
    /// Where the close is told over a connection, it says everything it
    /// has still to say at once, as from an open app. Otherwise all of it
    /// waits until the device next reaches the server.
    SaysItAtOnce,
}

/// A close, in order.
pub const CLOSE: &[Close] = &[Close::Closes, Close::LearnsItsClose, Close::OwesTheClosedWord, Close::SaysItAtOnce];
