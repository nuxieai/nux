//! Minimal non-legacy page-player DTOs (replaces `page_player` when
//! `legacy-runtime` is disabled in shipping `nux-capi` builds).

use std::collections::BTreeMap;

use crate::source::input::focusable::{Key, KeyModifiers};

pub const MAX_DRIVER_ROUNDS: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum HostValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    List(Vec<HostValue>),
    Object(BTreeMap<String, HostValue>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct HostCommand {
    pub name: String,
    pub payload: HostValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectRef {
    Loaded(u32),
    Id(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RuntimeGeometryHitPathSegment {
    pub artboard_global_id: u32,
    pub local_id: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RuntimeListRowKey {
    pub artboard_global_id: u32,
    pub host_local_id: usize,
    pub key: Box<[u8]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneObject {
    pub object: ObjectRef,
    pub path: Vec<RuntimeGeometryHitPathSegment>,
    pub rows: Vec<RuntimeListRowKey>,
}

impl SceneObject {
    pub fn in_rows(
        path: Vec<RuntimeGeometryHitPathSegment>,
        rows: Vec<RuntimeListRowKey>,
        local_id: usize,
    ) -> Self {
        Self {
            object: ObjectRef::Loaded(u32::try_from(local_id).unwrap_or(u32::MAX)),
            path,
            rows,
        }
    }

    pub fn created(
        path: Vec<RuntimeGeometryHitPathSegment>,
        rows: Vec<RuntimeListRowKey>,
        id: u64,
    ) -> Self {
        Self {
            object: ObjectRef::Id(id),
            path,
            rows,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeDirection {
    Right = 0,
    Left = 1,
    Down = 2,
    Up = 3,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwipeReport {
    pub object: ObjectRef,
    pub path: Vec<RuntimeGeometryHitPathSegment>,
    pub rows: Vec<RuntimeListRowKey>,
    pub direction: SwipeDirection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressKind {
    Tap = 0,
    Change = 1,
    Submit = 2,
}

#[derive(Clone, PartialEq, Eq)]
pub struct FieldText(std::rc::Rc<str>);

impl FieldText {
    pub fn new(text: &str) -> Self {
        Self(std::rc::Rc::from(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl std::fmt::Debug for FieldText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FieldText(<redacted, {} bytes>)", self.0.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeGeometryHitOccurrence {
    pub artboard_global_id: u32,
    pub host_local_id: usize,
    pub item_index: usize,
    pub occurrence_identity: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateMachineEventContext {
    path: Vec<RuntimeGeometryHitPathSegment>,
    occurrence: Vec<RuntimeGeometryHitOccurrence>,
    rows: Vec<RuntimeListRowKey>,
    view_model_instance_id: Option<u64>,
}

impl StateMachineEventContext {
    pub fn new(
        path: Vec<RuntimeGeometryHitPathSegment>,
        occurrence: Vec<RuntimeGeometryHitOccurrence>,
    ) -> Self {
        Self {
            path,
            occurrence,
            rows: Vec::new(),
            view_model_instance_id: None,
        }
    }

    pub fn with_rows(mut self, rows: Vec<RuntimeListRowKey>) -> Self {
        self.rows = rows;
        self
    }

    pub fn view_model_instance_id(&self) -> Option<u64> {
        self.view_model_instance_id
    }

    pub fn path(&self) -> &[RuntimeGeometryHitPathSegment] {
        &self.path
    }

    pub fn occurrence(&self) -> &[RuntimeGeometryHitOccurrence] {
        &self.occurrence
    }

    pub fn rows(&self) -> &[RuntimeListRowKey] {
        &self.rows
    }
}

#[derive(Clone, Debug)]
pub enum OwnedPlayerEventPropertyValue {
    Number(f32),
    Bool(bool),
    String(Box<[u8]>),
    Color(u32),
    Enum(u64),
    Trigger(u64),
}

#[derive(Clone, Debug)]
pub struct OwnedPlayerEventProperty {
    pub name: Option<Box<[u8]>>,
    pub value: OwnedPlayerEventPropertyValue,
}

#[derive(Clone, Debug)]
pub struct OwnedPlayerEvent {
    pub context: Option<StateMachineEventContext>,
    pub source_artboard_global_id: Option<u32>,
    pub event_local_index: usize,
    pub event_core_type: u32,
    pub name: Option<Box<[u8]>>,
    pub url: Option<Box<[u8]>>,
    pub target: Option<Box<[u8]>>,
    pub seconds_delay: f32,
    pub properties: Vec<OwnedPlayerEventProperty>,
    pub view_model_instance_id: Option<u64>,
    pub listener_target_local_id: Option<usize>,
    pub created_target_id: Option<u64>,
    pub field_text: Option<FieldText>,
    pub motion_ended: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PressReport {
    pub object: ObjectRef,
    pub path: Vec<RuntimeGeometryHitPathSegment>,
    pub rows: Vec<RuntimeListRowKey>,
    pub kind: PressKind,
    pub text: Option<FieldText>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneWriteError {
    NotFound,
    PathNotFound,
    KeyNotFound,
    NoRowArtboard,
    UnknownProperty,
    InvalidValue,
    NotKeyedList,
    NotRowArtboard,
    KeyExists,
    PlaceOutOfRange,
    NotReplaceable,
    UnknownInput,
    UnknownObjectKind,
}

#[derive(Clone, Debug)]
pub enum CommandRefusal {
    Target(SceneWriteError),
    Batch(String),
    Buffer(String),
}

impl std::fmt::Display for CommandRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Target(err) => write!(f, "target refused: {err:?}"),
            Self::Batch(msg) | Self::Buffer(msg) => f.write_str(msg),
        }
    }
}

impl CommandRefusal {
    pub fn problem_code(&self) -> u32 {
        match self {
            Self::Target(SceneWriteError::UnknownObjectKind) => 1,
            Self::Target(SceneWriteError::PathNotFound) => 2,
            Self::Target(SceneWriteError::NotFound) => 3,
            Self::Target(SceneWriteError::InvalidValue) => 4,
            Self::Target(_) => 5,
            Self::Batch(_) | Self::Buffer(_) => 1,
        }
    }

    pub fn command_index(&self) -> Option<usize> {
        None
    }

    pub fn byte_offset(&self) -> Option<usize> {
        None
    }
}

#[derive(Clone, Debug)]
pub enum FocusInput {
    Next,
    Previous,
    Clear,
    Key {
        key: Key,
        modifiers: KeyModifiers,
        pressed: bool,
        repeat: bool,
    },
    Text(String),
}
