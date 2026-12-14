use alloc::string::String;
use alloc::vec::Vec;

#[allow(non_snake_case)]
pub(crate) fn joinImpl<S>(segments: &Vec<S>, delimiter: &str) -> String
where
    S: AsRef<str>,
{
    if segments.is_empty() {
        return String::new();
    }

    let mut len = segments
        .len()
        .saturating_sub(1)
        .saturating_mul(delimiter.len());
    for sv in segments {
        len = len.saturating_add(sv.as_ref().len());
    }

    let mut result = String::with_capacity(len);
    let mut it = segments.iter();
    if let Some(first) = it.next() {
        result.push_str(first.as_ref());
        for segment in it {
            result.push_str(delimiter);
            result.push_str(segment.as_ref());
        }
    }
    result
}
