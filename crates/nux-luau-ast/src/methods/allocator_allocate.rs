use crate::records::allocator::Allocator;
use crate::records::page::Page;
use alloc::alloc::{alloc, Layout};

#[allow(non_snake_case)]
impl Allocator {
    pub fn allocate(&mut self, size: usize) -> *mut u8 {
        let align_void = core::mem::align_of::<*mut ()>();
        let align_double = core::mem::align_of::<f64>();
        let align = if align_void > align_double {
            align_void
        } else {
            align_double
        };

        unsafe {
            if !self.root.is_null() {
                let data_ptr = (*self.root).data.as_ptr() as usize;
                let align_mask = align.saturating_sub(1);
                let result = data_ptr
                    .saturating_add(self.offset)
                    .saturating_add(align_mask)
                    & !align_mask;

                if let (Some(end), Some(cap_end)) = (
                    result.checked_add(size),
                    data_ptr.checked_add((*self.root).data.len()),
                ) {
                    if end <= cap_end {
                        self.offset = result.saturating_sub(data_ptr).saturating_add(size);
                        return result as *mut u8;
                    }
                }
            }

            // allocate new page
            let default_page_data_size = core::mem::size_of::<[u8; 8192]>();
            let page_data_offset = core::mem::offset_of!(Page, data);
            let page_size = size.max(default_page_data_size);

            let total_size = page_data_offset.saturating_add(page_size);
            let Ok(layout) = Layout::from_size_align(total_size, core::mem::align_of::<Page>())
            else {
                alloc::alloc::handle_alloc_error(Layout::new::<Page>());
            };

            let page_ptr = alloc(layout) as *mut Page;
            if page_ptr.is_null() {
                alloc::alloc::handle_alloc_error(layout);
            }

            (*page_ptr).next = self.root;
            // Record the exact allocation size so `Drop` can free this page with
            // the matching `Layout` (pages may be over-sized for a large request).
            (*page_ptr).alloc_size = layout.size();
            self.root = page_ptr;
            self.offset = size;

            (*page_ptr).data.as_mut_ptr()
        }
    }
}
