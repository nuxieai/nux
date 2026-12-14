use crate::enums::event_type::EventType;

#[derive(Debug, Clone, Copy)]
pub struct Event {
    pub(crate) r#type: EventType,
    pub(crate) token: u16,
    pub(crate) data: EventData,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventData {
    Microsec(u32),
    DataPos(u32),
}

impl EventData {
    #[inline]
    pub(crate) fn microsec(self) -> u32 {
        match self {
            Self::Microsec(v) | Self::DataPos(v) => v,
        }
    }

    #[inline]
    pub(crate) fn data_pos(self) -> u32 {
        match self {
            Self::DataPos(v) | Self::Microsec(v) => v,
        }
    }
}
