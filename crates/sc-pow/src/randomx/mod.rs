//! The binding to the RandomX library.
//!
//! This is the only module in the workspace that contains `unsafe`. It wraps
//! the C interface in four types that are safe to use:
//!
//! - [`Cache`]: the 256 MB structure built from a key. Light mode needs only
//!   this.
//! - [`LightVm`]: hashes with a cache. Nodes verify with it.
//! - [`Dataset`]: the 2 GB structure built from a cache. Fast mode needs it.
//! - [`FastVm`]: hashes with a dataset. The miner uses it.
//!
//! Light mode and fast mode give the same hash for the same key and input.
//! The modes, the just-in-time compiler and hardware AES are choices of
//! speed only, and none of them changes a hash.

mod sys;

use std::ffi::c_void;
use std::fmt;
use std::ptr::NonNull;
use std::sync::Arc;

/// The length of a RandomX hash in bytes.
pub const HASH_LEN: usize = sys::HASH_SIZE;

/// How a virtual machine runs RandomX programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// Compile each program to machine code. About 18 times faster.
    Jit,
    /// Interpret each program. Works everywhere, and checks the compiler.
    Interpreter,
}

/// Which programs a virtual machine runs. Caches and datasets are the same for
/// both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    /// 256 instructions a program.
    V1,
    /// 384 instructions a program, and AES in the main loop.
    V2,
}

impl Version {
    fn flags(self) -> sys::Flags {
        match self {
            Version::V1 => 0,
            Version::V2 => sys::FLAG_V2,
        }
    }
}

/// Why a RandomX structure could not be created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RandomxError {
    /// The library could not allocate a cache.
    CacheAllocationFailed,
    /// The library could not allocate a dataset, which needs about 2 GB.
    DatasetAllocationFailed,
    /// The library could not create a virtual machine.
    VmCreationFailed,
    /// A dataset needs at least one thread to fill it.
    NoThreads,
}

impl fmt::Display for RandomxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RandomxError::CacheAllocationFailed => write!(f, "RandomX could not allocate a cache"),
            RandomxError::DatasetAllocationFailed => {
                write!(f, "RandomX could not allocate a dataset")
            }
            RandomxError::VmCreationFailed => {
                write!(f, "RandomX could not create a virtual machine")
            }
            RandomxError::NoThreads => write!(f, "a dataset needs at least one thread"),
        }
    }
}

impl std::error::Error for RandomxError {}

/// The flags for an engine on this CPU.
///
/// `randomx_get_flags` reports what the CPU supports: hardware AES and the
/// faster Argon2 routines. The engine decides the compiler flag. With the
/// compiler, `SECURE` keeps its pages from being writable and executable at
/// the same time.
fn flags_for(engine: Engine) -> sys::Flags {
    // SAFETY: the function takes no arguments and only reads CPU features.
    let supported = unsafe { sys::randomx_get_flags() };
    let cpu = supported & (sys::FLAG_HARD_AES | sys::FLAG_ARGON2);
    match engine {
        Engine::Jit => cpu | sys::FLAG_JIT | sys::FLAG_SECURE,
        Engine::Interpreter => cpu,
    }
}

/// Whether this CPU and build can use the just-in-time compiler.
pub fn jit_is_supported() -> bool {
    // SAFETY: the function takes no arguments and only reads CPU features.
    let supported = unsafe { sys::randomx_get_flags() };
    supported & sys::FLAG_JIT != 0
}

/// The engine a node should use: the compiler where it is supported.
pub fn default_engine() -> Engine {
    if jit_is_supported() {
        Engine::Jit
    } else {
        Engine::Interpreter
    }
}

// --- Cache ------------------------------------------------------------------------

/// A RandomX cache, built from one key.
pub struct Cache {
    ptr: NonNull<sys::Cache>,
    engine: Engine,
}

// SAFETY: after `Cache::new` returns, the library only reads a cache. Virtual
// machines on several threads may share one, which the RandomX documentation
// allows and its own benchmark does.
unsafe impl Send for Cache {}
// SAFETY: as above. No method of `Cache` changes it after it is built.
unsafe impl Sync for Cache {}

impl Cache {
    /// Builds the cache for a key with the default engine. Takes about half
    /// a second.
    pub fn new(key: &[u8]) -> Result<Cache, RandomxError> {
        Cache::with_engine(key, default_engine())
    }

    /// Builds the cache for a key, for virtual machines of one engine.
    pub fn with_engine(key: &[u8], engine: Engine) -> Result<Cache, RandomxError> {
        // SAFETY: any flag value is accepted. A null result is handled below.
        let raw = unsafe { sys::randomx_alloc_cache(flags_for(engine)) };
        let ptr = NonNull::new(raw).ok_or(RandomxError::CacheAllocationFailed)?;
        // SAFETY: `ptr` is a cache the library just allocated, and `key`
        // points to `key.len()` readable bytes. The library copies what it
        // needs and keeps no pointer to the key.
        unsafe { sys::randomx_init_cache(ptr.as_ptr(), key.as_ptr().cast::<c_void>(), key.len()) };
        Ok(Cache { ptr, engine })
    }

    /// The engine this cache was built for.
    pub fn engine(&self) -> Engine {
        self.engine
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from `randomx_alloc_cache` and is released once.
        // Every virtual machine that uses the cache holds an `Arc` to it, so
        // none is alive here.
        unsafe { sys::randomx_release_cache(self.ptr.as_ptr()) };
    }
}

// --- Light mode ----------------------------------------------------------------------

/// A virtual machine in light mode. It hashes with a [`Cache`] alone.
pub struct LightVm {
    ptr: NonNull<sys::Vm>,
    /// Keeps the cache alive for as long as the machine uses it.
    _cache: Arc<Cache>,
}

// SAFETY: a virtual machine owns its scratchpad and may move to another
// thread. It is not `Sync`: hashing changes it, and `hash` takes `&mut self`.
unsafe impl Send for LightVm {}

impl LightVm {
    /// Creates a machine that hashes with `cache`, using the cache's engine.
    pub fn new(cache: Arc<Cache>) -> Result<LightVm, RandomxError> {
        Self::of_version(cache, Version::V1)
    }

    /// A machine that runs the programs of `version`.
    ///
    /// # Errors
    ///
    /// As for `new`.
    pub fn of_version(cache: Arc<Cache>, version: Version) -> Result<LightVm, RandomxError> {
        let flags = flags_for(cache.engine) | version.flags();
        // SAFETY: the cache is initialized and outlives the machine, because
        // the machine holds an `Arc` to it. A null dataset selects light
        // mode. A null result is handled below.
        let raw =
            unsafe { sys::randomx_create_vm(flags, cache.ptr.as_ptr(), std::ptr::null_mut()) };
        let ptr = NonNull::new(raw).ok_or(RandomxError::VmCreationFailed)?;
        Ok(LightVm { ptr, _cache: cache })
    }

    /// The RandomX hash of `input` under the cache's key.
    pub fn hash(&mut self, input: &[u8]) -> [u8; HASH_LEN] {
        calculate_hash(self.ptr, input)
    }
}

impl Drop for LightVm {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from `randomx_create_vm` and is destroyed once.
        unsafe { sys::randomx_destroy_vm(self.ptr.as_ptr()) };
    }
}

// --- Fast mode -----------------------------------------------------------------------

/// A RandomX dataset: about 2 GB, built from a cache. Fast mode hashes with it.
pub struct Dataset {
    ptr: NonNull<sys::Dataset>,
    engine: Engine,
}

// SAFETY: after `Dataset::new` returns, the library only reads a dataset.
// Mining threads share one, as in RandomX's own benchmark.
unsafe impl Send for Dataset {}
// SAFETY: as above. No method of `Dataset` changes it after it is built.
unsafe impl Sync for Dataset {}

/// A dataset pointer that may cross to the threads that fill it.
#[derive(Clone, Copy)]
struct FillTarget {
    dataset: NonNull<sys::Dataset>,
    cache: NonNull<sys::Cache>,
}

// SAFETY: used only inside `Dataset::new`, where each thread fills its own
// range of items and reads the cache. See the comment at the call.
unsafe impl Send for FillTarget {}

impl Dataset {
    /// Builds the dataset for a cache's key, filling it on `threads` threads.
    pub fn new(cache: &Cache, threads: usize) -> Result<Dataset, RandomxError> {
        if threads == 0 {
            return Err(RandomxError::NoThreads);
        }
        // SAFETY: any flag value is accepted. A null result is handled below.
        let raw = unsafe { sys::randomx_alloc_dataset(sys::FLAG_DEFAULT) };
        let ptr = NonNull::new(raw).ok_or(RandomxError::DatasetAllocationFailed)?;
        // From here on, dropping `dataset` releases the memory.
        let dataset = Dataset {
            ptr,
            engine: cache.engine,
        };

        // SAFETY: the function takes no arguments and returns a constant.
        let item_count = unsafe { sys::randomx_dataset_item_count() };
        // C's `unsigned long` is 64 bits wide on Linux and 32 on Windows.
        #[allow(clippy::useless_conversion)]
        let item_count = u64::from(item_count);
        let target = FillTarget {
            dataset: ptr,
            cache: cache.ptr,
        };

        std::thread::scope(|scope| {
            for (start, count) in fill_ranges(item_count, threads as u64) {
                scope.spawn(move || {
                    let target = target;
                    // The item count came as this type, and no number here
                    // is larger.
                    let as_long = |number: u64| {
                        std::ffi::c_ulong::try_from(number).expect("at most the item count")
                    };
                    // SAFETY: the dataset is allocated and the cache is
                    // initialized, and both outlive this scope. The ranges
                    // from `fill_ranges` do not overlap and together cover
                    // every item, so no item is written twice and none is
                    // left unwritten. The cache is only read. RandomX
                    // documents this as the way to fill a dataset on several
                    // threads.
                    unsafe {
                        sys::randomx_init_dataset(
                            target.dataset.as_ptr(),
                            target.cache.as_ptr(),
                            as_long(start),
                            as_long(count),
                        );
                    }
                });
            }
        });

        Ok(dataset)
    }
}

/// Divides the items of a dataset among threads, as (first item, count).
///
/// The ranges are in order, do not overlap and together cover every item.
/// The last thread also takes the remainder. `threads` must not be zero.
pub fn fill_ranges(item_count: u64, threads: u64) -> Vec<(u64, u64)> {
    let per_thread = item_count / threads;
    (0..threads)
        .map(|index| {
            let start = index * per_thread;
            let count = if index == threads - 1 {
                item_count - start
            } else {
                per_thread
            };
            (start, count)
        })
        .collect()
}

impl Drop for Dataset {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from `randomx_alloc_dataset` and is released
        // once. Every machine that uses the dataset holds an `Arc` to it.
        unsafe { sys::randomx_release_dataset(self.ptr.as_ptr()) };
    }
}

/// A virtual machine in fast mode. It hashes with a [`Dataset`].
pub struct FastVm {
    ptr: NonNull<sys::Vm>,
    /// Keeps the dataset alive for as long as the machine uses it.
    _dataset: Arc<Dataset>,
}

// SAFETY: as for `LightVm`.
unsafe impl Send for FastVm {}

impl FastVm {
    /// Creates a machine that hashes with `dataset`.
    pub fn new(dataset: Arc<Dataset>) -> Result<FastVm, RandomxError> {
        Self::of_version(dataset, Version::V1)
    }

    /// A machine that runs the programs of `version`.
    ///
    /// # Errors
    ///
    /// As for `new`.
    pub fn of_version(dataset: Arc<Dataset>, version: Version) -> Result<FastVm, RandomxError> {
        let flags = flags_for(dataset.engine) | sys::FLAG_FULL_MEM | version.flags();
        // SAFETY: the dataset is filled and outlives the machine, because the
        // machine holds an `Arc` to it. A null cache is allowed with
        // `FULL_MEM`. A null result is handled below.
        let raw =
            unsafe { sys::randomx_create_vm(flags, std::ptr::null_mut(), dataset.ptr.as_ptr()) };
        let ptr = NonNull::new(raw).ok_or(RandomxError::VmCreationFailed)?;
        Ok(FastVm {
            ptr,
            _dataset: dataset,
        })
    }

    /// The RandomX hash of `input` under the dataset's key.
    pub fn hash(&mut self, input: &[u8]) -> [u8; HASH_LEN] {
        calculate_hash(self.ptr, input)
    }
}

impl Drop for FastVm {
    fn drop(&mut self) {
        // SAFETY: `ptr` came from `randomx_create_vm` and is destroyed once.
        unsafe { sys::randomx_destroy_vm(self.ptr.as_ptr()) };
    }
}

/// Hashes `input` on a machine. Shared by both modes.
fn calculate_hash(machine: NonNull<sys::Vm>, input: &[u8]) -> [u8; HASH_LEN] {
    let mut output = [0u8; HASH_LEN];
    // SAFETY: `machine` is a live machine, and its caller holds it by `&mut`,
    // so no other thread uses it. `input` points to `input.len()` readable
    // bytes, and is not null even when empty. `output` has room for the 32
    // bytes the library writes.
    unsafe {
        sys::randomx_calculate_hash(
            machine.as_ptr(),
            input.as_ptr().cast::<c_void>(),
            input.len(),
            output.as_mut_ptr().cast::<c_void>(),
        );
    }
    output
}
