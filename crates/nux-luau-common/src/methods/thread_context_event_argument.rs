use crate::enums::event_type::EventType;
use crate::records::event::Event;
use crate::records::event::EventData;
use crate::records::thread_context::ThreadContext;

impl ThreadContext {
    pub fn event_argument(&mut self, name: &str, value: &str) {
        let pos = self.data.len() as u32;
        for b in name.bytes() {
            if b == 0 {
                break;
            }
            self.data.push(b as core::ffi::c_char);
        }
        self.data.push(0);
        self.events.push(Event {
            r#type: EventType::ArgName,
            token: 0,
            data: EventData::DataPos(pos),
        });

        let pos = self.data.len() as u32;
        for b in value.bytes() {
            if b == 0 {
                break;
            }
            self.data.push(b as core::ffi::c_char);
        }
        self.data.push(0);
        self.events.push(Event {
            r#type: EventType::ArgValue,
            token: 0,
            data: EventData::DataPos(pos),
        });

        if self.events.len() > Self::kEventFlushLimit {
            self.flush_events();
        }
    }
}
