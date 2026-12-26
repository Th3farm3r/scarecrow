//! The C interface of RandomX v1.2.3, declared by hand from `src/randomx.h`.
//!
//! Only the functions the binding calls are declared. The test
//! `ffi_matches_the_header` reads the header and fails if a declaration here
//! no longer matches it.

use std::ffi::{c_int, c_ulong, c_void};

/// `randomx_flags`: a C enum used as a set of bits.
pub type Flags = c_int;

/// `RANDOMX_FLAG_DEFAULT`
pub const FLAG_DEFAULT: Flags = 0;
/// `RANDOMX_FLAG_HARD_AES`
pub const FLAG_HARD_AES: Flags = 2;
/// `RANDOMX_FLAG_FULL_MEM`
pub const FLAG_FULL_MEM: Flags = 4;
/// `RANDOMX_FLAG_JIT`
pub const FLAG_JIT: Flags = 8;
/// `RANDOMX_FLAG_SECURE`
pub const FLAG_SECURE: Flags = 16;
/// `RANDOMX_FLAG_ARGON2`: both Argon2 flags.
pub const FLAG_ARGON2: Flags = 96;

/// `RANDOMX_FLAG_V2`
pub const FLAG_V2: Flags = 128;

/// `RANDOMX_HASH_SIZE`
pub const HASH_SIZE: usize = 32;

/// An opaque `randomx_cache`.
#[repr(C)]
pub struct Cache {
    _opaque: [u8; 0],
}

/// An opaque `randomx_dataset`.
#[repr(C)]
pub struct Dataset {
    _opaque: [u8; 0],
}

/// An opaque `randomx_vm`.
#[repr(C)]
pub struct Vm {
    _opaque: [u8; 0],
}

unsafe extern "C" {
    pub fn randomx_get_flags() -> Flags;

    pub fn randomx_alloc_cache(flags: Flags) -> *mut Cache;
    pub fn randomx_init_cache(cache: *mut Cache, key: *const c_void, key_size: usize);
    pub fn randomx_release_cache(cache: *mut Cache);

    pub fn randomx_alloc_dataset(flags: Flags) -> *mut Dataset;
    pub fn randomx_dataset_item_count() -> c_ulong;
    pub fn randomx_init_dataset(
        dataset: *mut Dataset,
        cache: *mut Cache,
        start_item: c_ulong,
        item_count: c_ulong,
    );
    pub fn randomx_release_dataset(dataset: *mut Dataset);

    pub fn randomx_create_vm(flags: Flags, cache: *mut Cache, dataset: *mut Dataset) -> *mut Vm;
    pub fn randomx_destroy_vm(machine: *mut Vm);
    pub fn randomx_calculate_hash(
        machine: *mut Vm,
        input: *const c_void,
        input_size: usize,
        output: *mut c_void,
    );
}
