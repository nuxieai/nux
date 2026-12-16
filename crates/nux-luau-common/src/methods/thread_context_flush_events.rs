use crate::enums::event_type::EventType;
use crate::functions::create_token::create_token;
use crate::functions::flush_events::flush_events;
use crate::functions::get_clock_microseconds::get_clock_microseconds;
use crate::records::event::Event;
use crate::records::event::EventData;
use crate::records::thread_context::ThreadContext;
use core::sync::atomic::{AtomicU16, Ordering};

impl ThreadContext {
    pub fn flush_events(&mut self) {
        static FLUSH_TOKEN: AtomicU16 = AtomicU16::new(0);
        static INITIALIZED: core::sync::atomic::AtomicBool =
            core::sync::atomic::AtomicBool::new(false);

        let global_context = self.global_context.clone();

        if !INITIALIZED.load(Ordering::Relaxed) {
            let token = create_token(&global_context, "flushEvents", "TimeTrace");
            FLUSH_TOKEN.store(token, Ordering::Relaxed);
            INITIALIZED.store(true, Ordering::Relaxed);
        }

        let flush_token = FLUSH_TOKEN.load(Ordering::Relaxed);

        self.events.push(Event {
            r#type: EventType::Enter,
            token: flush_token,
            data: EventData::Microsec(get_clock_microseconds()),
        });

        flush_events(&global_context, self.thread_id, &self.events, &self.data);

        self.events.clear();
        self.data.clear();

        self.events.push(Event {
            r#type: EventType::Leave,
            token: 0,
            data: EventData::Microsec(get_clock_microseconds()),
        });
    }
}
