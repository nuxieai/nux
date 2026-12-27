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
    word(CLIENT, Place::Signature, "The person's device: an `event client` originates on the device (host externs declare `needs device` or `needs ui`).", CONNECTOR),
    word(SERVER, Place::Signature, "The server: an `event server` originates on the server, and `send server` / `source server` declare server-side step blocks (plain cloud externs declare `needs cloud`).", CONNECTOR),
    word(WEB, Place::Signature, "Hosted web: an `event web` starts the Experience when someone opens its hosted web URL.", WEB_SURFACE),
];
