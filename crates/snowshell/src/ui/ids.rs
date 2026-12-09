//! Resource and control IDs, generated from `res/resource.h` by build.rs.

use windows::core::PCWSTR;

#[allow(dead_code, non_upper_case_globals)]
mod generated {
    include!(concat!(env!("OUT_DIR"), "/resource_ids.rs"));
}
pub use generated::*;

/// Equivalent of the `MAKEINTRESOURCEW` macro.
pub fn int_resource(id: u16) -> PCWSTR {
    PCWSTR(std::ptr::without_provenance(usize::from(id)))
}
