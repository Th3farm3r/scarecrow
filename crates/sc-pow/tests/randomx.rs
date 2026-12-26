//! The RandomX binding, against vectors written by a C++ program that calls
//! the library directly.

mod common;

use std::sync::Arc;

use common::{randomx_vectors, vector_path};
use proptest::prelude::*;
use sc_pow::randomx::{
    Cache, Dataset, Engine, FastVm, LightVm, RandomxError, Version, default_engine, fill_ranges,
};
use sc_pow::self_test::{
    SELF_TEST_HASH, SELF_TEST_INPUT, SELF_TEST_KEY, SelfTestError, check_known_hash,
};
use sc_pow::{SharedCaches, Verifier, self_test};
use sc_primitives::constants::{CHAIN_ID_TESTNET, RANDOMX_ARGON_SALT, SHARE_VERSION};
use sc_primitives::{Address, Hash256, ShareHeader, Uncles, encode};

fn light_hash(engine: Engine, key: &[u8], input: &[u8]) -> [u8; 32] {
    let cache = Arc::new(Cache::with_engine(key, engine).unwrap());
    LightVm::new(cache).unwrap().hash(input)
}

#[test]
fn the_compiler_is_used_on_this_platform() {
    // Verification needs the compiler to be practical.
    assert_eq!(default_engine(), Engine::Jit);
}

#[test]
fn light_mode_matches_the_scarecrow_vectors() {
    let vectors = randomx_vectors("randomx_scarecrow.txt");
    assert_eq!(vectors.len(), 11);
    for vector in &vectors {
        assert_eq!(
            light_hash(Engine::Jit, &vector.key, &vector.input),
            vector.hash,
            "{} with the compiler",
            vector.name
        );
    }
}

#[test]
fn the_interpreter_matches_the_scarecrow_vectors() {
    for vector in &randomx_vectors("randomx_scarecrow.txt") {
        assert_eq!(
            light_hash(Engine::Interpreter, &vector.key, &vector.input),
            vector.hash,
            "{} with the interpreter",
            vector.name
        );
    }
}

#[test]
fn the_scarecrow_salt_changes_every_reference_hash() {
    // The same keys and inputs as RandomX's own hash tests. Under the
    // upstream salt they give the reference hashes. Under ours they give the
    // recorded Scarecrow hashes, and none is the same.
    assert_eq!(RANDOMX_ARGON_SALT, "ScarecrowTestRX");
    let reference = randomx_vectors("randomx_reference.txt");
    let scarecrow = randomx_vectors("randomx_scarecrow.txt");
    assert_eq!(reference.len(), 6);
    for upstream in &reference {
        let ours = scarecrow
            .iter()
            .find(|vector| vector.name == upstream.name)
            .expect("each reference vector has a Scarecrow vector");
        assert_eq!(ours.key, upstream.key);
        assert_eq!(ours.input, upstream.input);
        assert_ne!(ours.hash, upstream.hash, "{}", upstream.name);
        assert_eq!(
            light_hash(Engine::Jit, &upstream.key, &upstream.input),
            ours.hash
        );
    }
}

#[test]
fn the_self_test_passes_on_this_build() {
    assert_eq!(self_test(), Ok(()));
}

#[test]
fn the_self_test_vector_is_the_first_committed_vector() {
    let vectors = randomx_vectors("randomx_scarecrow.txt");
    assert_eq!(vectors[0].name, "self_test");
    assert_eq!(vectors[0].key, SELF_TEST_KEY);
    assert_eq!(vectors[0].input, SELF_TEST_INPUT);
    assert_eq!(vectors[0].hash, SELF_TEST_HASH);
}

#[test]
fn the_self_test_refuses_any_other_hash() {
    assert_eq!(check_known_hash(SELF_TEST_HASH), Ok(()));

    let mut one_bit_off = SELF_TEST_HASH;
    one_bit_off[31] ^= 0x80;
    assert_eq!(
        check_known_hash(one_bit_off),
        Err(SelfTestError::WrongHash {
            computed: one_bit_off
        })
    );
    assert_eq!(
        check_known_hash([0; 32]),
        Err(SelfTestError::WrongHash { computed: [0; 32] })
    );
}

#[test]
fn one_machine_hashes_many_inputs() {
    // A machine carries no state from one hash to the next.
    let vectors = randomx_vectors("randomx_scarecrow.txt");
    let same_key: Vec<_> = vectors
        .iter()
        .filter(|vector| vector.key == b"test key 000")
        .collect();
    assert_eq!(same_key.len(), 3);
    let cache = Arc::new(Cache::new(b"test key 000").unwrap());
    let mut machine = LightVm::new(cache).unwrap();
    for _ in 0..2 {
        for vector in same_key.iter().rev() {
            assert_eq!(machine.hash(&vector.input), vector.hash, "{}", vector.name);
        }
    }
}

#[test]
fn machines_on_several_threads_share_one_cache() {
    let vectors = randomx_vectors("randomx_scarecrow.txt");
    let vector = &vectors[1];
    let cache = Arc::new(Cache::new(&vector.key).unwrap());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let cache = Arc::clone(&cache);
            scope.spawn(move || {
                let mut machine = LightVm::new(cache).unwrap();
                for _ in 0..3 {
                    assert_eq!(machine.hash(&vector.input), vector.hash);
                }
            });
        }
    });
}

#[test]
fn a_machine_can_move_to_another_thread() {
    let vectors = randomx_vectors("randomx_scarecrow.txt");
    let vector = &vectors[2];
    let cache = Arc::new(Cache::new(&vector.key).unwrap());
    let mut machine = LightVm::new(cache).unwrap();
    let input = vector.input.clone();
    let hash = std::thread::spawn(move || machine.hash(&input))
        .join()
        .unwrap();
    assert_eq!(hash, vector.hash);
}

#[test]
fn a_dataset_needs_a_thread() {
    let cache = Cache::new(b"test key 000").unwrap();
    assert!(matches!(
        Dataset::new(&cache, 0),
        Err(RandomxError::NoThreads)
    ));
}

#[test]
fn the_fill_ranges_of_a_real_dataset_cover_every_item() {
    // RandomX's dataset has 34,078,719 items of 64 bytes.
    let ranges = fill_ranges(34_078_719, 12);
    assert_eq!(ranges.len(), 12);
    assert_eq!(ranges[0], (0, 2_839_893));
    assert_eq!(ranges[11], (31_238_823, 2_839_896));
}

proptest! {
    /// However the items are divided, the ranges are in order, touch end to
    /// end and cover every item exactly once.
    #[test]
    fn fill_ranges_cover_every_item_exactly_once(item_count in 0u64..100_000_000, threads in 1u64..300) {
        let ranges = fill_ranges(item_count, threads);
        prop_assert_eq!(ranges.len() as u64, threads);
        let mut next = 0;
        for (start, count) in ranges {
            prop_assert_eq!(start, next);
            next = start + count;
        }
        prop_assert_eq!(next, item_count);
    }
}

/// Fast mode needs about 2 GB of memory and several seconds on every core, so
/// it is not part of the default run. `ci/check.sh` runs it.
#[test]
#[ignore = "needs 2 GB of memory; ci/check.sh runs it"]
fn fast_mode_matches_light_mode_and_the_vectors() {
    let vectors = randomx_vectors("randomx_scarecrow.txt");
    let key = b"test key 000";
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let cache = Cache::new(key).unwrap();
    let dataset = Arc::new(Dataset::new(&cache, threads).unwrap());
    drop(cache);

    let mut fast = FastVm::new(Arc::clone(&dataset)).unwrap();
    let mut checked = 0;
    for vector in vectors.iter().filter(|vector| vector.key == key) {
        assert_eq!(fast.hash(&vector.input), vector.hash, "{}", vector.name);
        checked += 1;
    }
    assert_eq!(checked, 3);

    // Many more inputs, each compared with light mode. Every hash reads other
    // items of the dataset, so this also checks that every thread filled its
    // own range.
    let light_cache = Arc::new(Cache::new(key).unwrap());
    let mut light = LightVm::new(light_cache).unwrap();
    for nonce in 0u64..200 {
        let input = nonce.to_le_bytes();
        assert_eq!(fast.hash(&input), light.hash(&input), "nonce {nonce}");
    }

    // Two fast machines on two threads share the dataset.
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let dataset = Arc::clone(&dataset);
            let vector = &vectors[1];
            scope.spawn(move || {
                let mut machine = FastVm::new(dataset).unwrap();
                assert_eq!(machine.hash(&vector.input), vector.hash);
            });
        }
    });
}

fn light_hash_v2(engine: Engine, key: &[u8], input: &[u8]) -> [u8; 32] {
    let cache = Arc::new(Cache::with_engine(key, engine).unwrap());
    LightVm::of_version(cache, Version::V2).unwrap().hash(input)
}

#[test]
fn version_2_matches_its_scarecrow_vectors() {
    let first = randomx_vectors("randomx_scarecrow.txt");
    let vectors = randomx_vectors("randomx_scarecrow_v2.txt");
    assert_eq!(vectors.len(), 11);
    for (vector, first) in vectors.iter().zip(&first) {
        assert_eq!(
            (&vector.key, &vector.input),
            (&first.key, &first.input),
            "{}",
            vector.name
        );
        assert_ne!(vector.hash, first.hash, "{}", vector.name);
        for engine in [Engine::Jit, Engine::Interpreter] {
            assert_eq!(
                light_hash_v2(engine, &vector.key, &vector.input),
                vector.hash,
                "{} with {engine:?}",
                vector.name
            );
        }
    }
}

/// Around the height at which the version changes a node hashes with both,
/// under one key, so with one cache.
#[test]
fn both_versions_share_one_cache() {
    let first = randomx_vectors("randomx_scarecrow.txt");
    let second = randomx_vectors("randomx_scarecrow_v2.txt");
    let cache = Arc::new(Cache::new(&first[1].key).unwrap());
    let mut old = LightVm::of_version(Arc::clone(&cache), Version::V1).unwrap();
    let mut new = LightVm::of_version(cache, Version::V2).unwrap();
    for _ in 0..3 {
        for at in 1..4 {
            assert_eq!(old.hash(&first[at].input), first[at].hash);
            assert_eq!(new.hash(&second[at].input), second[at].hash);
        }
    }
}

#[test]
#[ignore = "needs 2 GB of memory"]
fn version_2_in_fast_mode_matches_light_mode_and_shares_the_dataset() {
    let key = b"test key 000";
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let cache = Arc::new(Cache::new(key).unwrap());
    let dataset = Arc::new(Dataset::new(&cache, threads).unwrap());
    for version in [Version::V1, Version::V2] {
        let mut fast = FastVm::of_version(Arc::clone(&dataset), version).unwrap();
        let mut light = LightVm::of_version(Arc::clone(&cache), version).unwrap();
        for nonce in 0u64..200 {
            let input = nonce.to_le_bytes();
            assert_eq!(
                fast.hash(&input),
                light.hash(&input),
                "{version:?} nonce {nonce}"
            );
        }
    }
}

/// The compiler writes code for the CPU it runs on, and the interpreter does
/// not. Where a platform is new, this is the test of its compiler.
#[test]
#[ignore = "takes a minute or more on every core; ci/check.sh runs it"]
fn the_compiler_agrees_with_the_interpreter_on_many_inputs() {
    const INPUTS: u64 = 1_024;
    let key = b"compiler and interpreter";
    let compiled = Arc::new(Cache::with_engine(key, Engine::Jit).unwrap());
    let interpreted = Arc::new(Cache::with_engine(key, Engine::Interpreter).unwrap());
    let next = std::sync::atomic::AtomicU64::new(0);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, usize::from) {
            scope.spawn(|| {
                let machines = |version| {
                    let of = |cache| LightVm::of_version(Arc::clone(cache), version).unwrap();
                    (of(&compiled), of(&interpreted))
                };
                let mut versions = [machines(Version::V1), machines(Version::V2)];
                loop {
                    let number = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if number >= 2 * INPUTS {
                        break;
                    }
                    let (compiled, interpreted) = &mut versions[(number % 2) as usize];
                    let input = number.to_le_bytes();
                    assert_eq!(
                        compiled.hash(&input),
                        interpreted.hash(&input),
                        "input {number}"
                    );
                }
            });
        }
    });
}

// --- The verifier --------------------------------------------------------------------

fn header(nonce: u64) -> ShareHeader {
    ShareHeader {
        version: SHARE_VERSION,
        chain_id: CHAIN_ID_TESTNET,
        share_height: 7,
        prev_share: Hash256([0x11; 32]),
        uncles: Uncles::new(vec![Hash256([0x22; 32])]).unwrap(),
        miner: Address {
            scheme_id: 3,
            key_hash: [0x33; 32],
        },
        share_difficulty: 5_000,
        timestamp: 1_800_000_000,
        block_commitment: Hash256([0x44; 32]),
        nonce,
    }
}

#[test]
fn the_pow_hash_is_randomx_over_the_borsh_encoding_of_the_header() {
    let key = Hash256([0x5A; 32]);
    let header = header(1);
    let mut verifier = Verifier::new();
    let hash = verifier.pow_hash(&key, &header).unwrap();

    let encoded = encode(&header);
    assert_eq!(encoded.len(), 146 + 32);
    assert_eq!(
        hash.0,
        light_hash(Engine::Interpreter, key.as_bytes(), &encoded)
    );
    assert_eq!(verifier.hash_bytes(&key, &encoded).unwrap(), hash);
}

#[test]
fn the_verifier_matches_the_vectors_with_32_byte_keys() {
    let mut verifier = Verifier::new();
    let mut checked = 0;
    for vector in &randomx_vectors("randomx_scarecrow.txt") {
        if let Ok(key) = <[u8; 32]>::try_from(vector.key.as_slice()) {
            let hash = verifier.hash_bytes(&Hash256(key), &vector.input).unwrap();
            assert_eq!(hash.0, vector.hash, "{}", vector.name);
            checked += 1;
        }
    }
    assert_eq!(checked, 4);
}

#[test]
fn every_field_of_the_header_changes_the_pow_hash() {
    let key = Hash256([0x5A; 32]);
    let mut verifier = Verifier::new();
    let base = verifier.pow_hash(&key, &header(1)).unwrap();

    let mut changed = Vec::new();
    let mut variant = header(1);
    variant.nonce = 2;
    changed.push(variant);
    let mut variant = header(1);
    variant.timestamp += 1;
    changed.push(variant);
    let mut variant = header(1);
    variant.miner.key_hash[0] ^= 1;
    changed.push(variant);
    let mut variant = header(1);
    variant.block_commitment.0[31] ^= 1;
    changed.push(variant);
    let mut variant = header(1);
    variant.uncles = Uncles::new(vec![]).unwrap();
    changed.push(variant);
    let mut variant = header(1);
    variant.share_difficulty += 1;
    changed.push(variant);

    for variant in &changed {
        assert_ne!(verifier.pow_hash(&key, variant).unwrap(), base);
    }
    // And the key changes it too.
    assert_ne!(
        verifier.pow_hash(&Hash256([0x5B; 32]), &header(1)).unwrap(),
        base
    );
}

#[test]
fn the_verifier_keeps_the_two_most_recent_keys() {
    let (a, b, c) = (Hash256([1; 32]), Hash256([2; 32]), Hash256([3; 32]));
    let mut verifier = Verifier::new();
    assert!(verifier.ready_keys().is_empty());

    let hash_a = verifier.hash_bytes(&a, b"input").unwrap();
    let hash_b = verifier.hash_bytes(&b, b"input").unwrap();
    assert_ne!(hash_a, hash_b);
    assert_eq!(verifier.ready_keys(), vec![a, b]);

    // Using A again makes B the least recently used.
    assert_eq!(verifier.hash_bytes(&a, b"input").unwrap(), hash_a);
    assert_eq!(verifier.ready_keys(), vec![b, a]);

    // A third key drops B.
    verifier.hash_bytes(&c, b"input").unwrap();
    assert_eq!(verifier.ready_keys(), vec![a, c]);

    // A dropped key is rebuilt and gives the same hash as before.
    assert_eq!(verifier.hash_bytes(&b, b"input").unwrap(), hash_b);
    assert_eq!(verifier.ready_keys(), vec![c, b]);
}

#[test]
fn verifiers_on_several_threads_share_one_cache_per_key() {
    let (a, b) = (Hash256([1; 32]), Hash256([2; 32]));
    let expected_a = Verifier::new().hash_bytes(&a, b"input").unwrap();
    let expected_b = Verifier::new().hash_bytes(&b, b"input").unwrap();

    let caches = SharedCaches::new();
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let caches = caches.clone();
            std::thread::spawn(move || {
                let mut verifier = Verifier::sharing(caches);
                (
                    verifier.hash_bytes(&a, b"input").unwrap(),
                    verifier.hash_bytes(&b, b"input").unwrap(),
                )
            })
        })
        .collect();
    for thread in threads {
        assert_eq!(thread.join().unwrap(), (expected_a, expected_b));
    }
    // Two keys, so two caches, whatever the number of verifiers.
    let mut keys = caches.keys();
    keys.sort();
    assert_eq!(keys, vec![a, b]);
}

// --- The hand-written declarations ---------------------------------------------------

/// The binding declares the C functions by hand. This test reads RandomX's
/// header and fails if a declaration or a flag value no longer matches it.
#[test]
fn ffi_matches_the_header() {
    let header_path = vector_path("../../vendor/RandomX/src/randomx.h");
    let header = std::fs::read_to_string(header_path).expect("read randomx.h");
    let one_line: String = header.split_whitespace().collect::<Vec<_>>().join(" ");

    let declarations = [
        "randomx_flags randomx_get_flags(void);",
        "randomx_cache *randomx_alloc_cache(randomx_flags flags);",
        "void randomx_init_cache(randomx_cache *cache, const void *key, size_t keySize);",
        "void randomx_release_cache(randomx_cache* cache);",
        "randomx_dataset *randomx_alloc_dataset(randomx_flags flags);",
        "unsigned long randomx_dataset_item_count(void);",
        "void randomx_init_dataset(randomx_dataset *dataset, randomx_cache *cache, unsigned long startItem, unsigned long itemCount);",
        "void randomx_release_dataset(randomx_dataset *dataset);",
        "randomx_vm *randomx_create_vm(randomx_flags flags, randomx_cache *cache, randomx_dataset *dataset);",
        "void randomx_destroy_vm(randomx_vm *machine);",
        "void randomx_calculate_hash(randomx_vm *machine, const void *input, size_t inputSize, void *output);",
    ];
    for declaration in declarations {
        assert!(
            one_line.contains(&format!("RANDOMX_EXPORT {declaration}")),
            "randomx.h no longer declares: {declaration}"
        );
    }

    let constants = [
        "#define RANDOMX_HASH_SIZE 32",
        "RANDOMX_FLAG_DEFAULT = 0,",
        "RANDOMX_FLAG_HARD_AES = 2,",
        "RANDOMX_FLAG_FULL_MEM = 4,",
        "RANDOMX_FLAG_JIT = 8,",
        "RANDOMX_FLAG_SECURE = 16,",
        "RANDOMX_FLAG_ARGON2 = 96",
    ];
    for constant in constants {
        assert!(
            one_line.contains(constant),
            "randomx.h no longer has: {constant}"
        );
    }
}
