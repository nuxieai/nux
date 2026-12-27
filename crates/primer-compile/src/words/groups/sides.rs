#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 2;

pub(crate) const CLIENT: &str = "client";

pub(crate) const SERVER: &str = "server";

pub(crate) const WEB: &str = "web";

pub(crate) const SIDES: &[(&str, Side)] = &[(CLIENT, Side::Client), (SERVER, Side::Server)];

pub(crate) const EVENT_SIDES: &[(&str, Side)] = &[(CLIENT, Side::Client), (SERVER, Side::Server), (WEB, Side::Web)];

pub(crate) const WORDS: &[Word] = &[
    word(CLIENT, Place::Signature, "The user's app runtime: `event client` starts in the app, and `needs client` marks client externs.", CONNECTOR),
    word(SERVER, Place::Signature, "The server: `event server` starts on the server, and `needs server` marks server externs and step blocks.", CONNECTOR),
    word(WEB, Place::Signature, "Hosted web: an `event web` starts the Experience when someone opens its hosted web URL.", WEB_SURFACE),
];
