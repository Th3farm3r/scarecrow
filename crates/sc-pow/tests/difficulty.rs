//! LWMA-1 against vectors computed by the unchanged reference C++.

mod common;

use common::vector_lines;
use proptest::prelude::*;
use sc_pow::difficulty::{
    BLOCK_PARAMS, DifficultyError, Lwma1Params, MINIMUM_DIFFICULTY, SHARE_PARAMS, WindowEntry,
    lwma1, next_block_difficulty, next_difficulty, next_share_difficulty,
};

/// One line of a vector file.
struct Vector {
    name: String,
    /// The result of the reference as written, with 64-bit integers. `None`
    /// when the inputs need more than 64 bits.
    as_written: Option<u128>,
    /// Whether the reference's 64-bit arithmetic overflowed on this input.
    wrapped: bool,
    /// The result of the reference with 128-bit integers.
    widened: u128,
    window: Vec<WindowEntry>,
}

fn numbers(list: &str) -> Vec<u128> {
    list.split(',').map(|text| text.parse().unwrap()).collect()
}

fn vectors(file: &str, params: &Lwma1Params) -> Vec<Vector> {
    vector_lines(file)
        .iter()
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(fields.len(), 7, "a vector line has seven fields");
            assert_eq!(fields[1].parse::<u64>().unwrap(), params.window);
            assert_eq!(fields[2].parse::<u64>().unwrap(), params.target_secs);

            let (as_written, wrapped) = match fields[3] {
                "-" => (None, false),
                text => match text.strip_prefix("wrapped:") {
                    Some(value) => (Some(value.parse().unwrap()), true),
                    None => (Some(text.parse().unwrap()), false),
                },
            };

            let timestamps = numbers(fields[5]);
            let cumulative = numbers(fields[6]);
            assert_eq!(timestamps.len() as u64, params.window + 1);
            assert_eq!(cumulative.len(), timestamps.len());
            let window = (0..timestamps.len())
                .map(|index| WindowEntry {
                    timestamp: u64::try_from(timestamps[index]).unwrap(),
                    // The reference never reads the first entry's own
                    // difficulty. A value that stands out shows that this
                    // code does not read it either.
                    difficulty: if index == 0 {
                        987_654_321_987_654_321
                    } else {
                        cumulative[index] - cumulative[index - 1]
                    },
                })
                .collect();

            Vector {
                name: fields[0].to_owned(),
                as_written,
                wrapped,
                widened: fields[4].parse().unwrap(),
                window,
            }
        })
        .collect()
}

/// Checks every vector of a file and returns (total, wrapped, zero results).
fn check_file(file: &str, params: &Lwma1Params) -> (usize, usize, usize) {
    let vectors = vectors(file, params);
    let mut wrapped = 0;
    let mut zero = 0;
    for vector in &vectors {
        let result = lwma1(params, &vector.window);
        assert_eq!(result, Ok(vector.widened), "{}", vector.name);
        match (vector.as_written, vector.wrapped) {
            // The reference exactly as written agrees.
            (Some(as_written), false) => assert_eq!(as_written, vector.widened, "{}", vector.name),
            // The reference's own 64-bit arithmetic overflowed here.
            (Some(as_written), true) => {
                assert_ne!(as_written, vector.widened, "{}", vector.name);
                wrapped += 1;
            }
            (None, _) => {}
        }
        if vector.widened == 0 {
            zero += 1;
            assert_eq!(
                next_difficulty(params, &vector.window),
                Ok(MINIMUM_DIFFICULTY)
            );
        } else {
            assert_eq!(next_difficulty(params, &vector.window), Ok(vector.widened));
        }
    }
    (vectors.len(), wrapped, zero)
}

#[test]
fn block_difficulty_matches_the_reference_vectors() {
    assert_eq!(BLOCK_PARAMS.window, 60);
    assert_eq!(BLOCK_PARAMS.target_secs, 120);
    let (total, wrapped, zero) = check_file("lwma1_blocks.txt", &BLOCK_PARAMS);
    assert_eq!(total, 726);
    // With a window of 60 and a target of 120 seconds, the reference as
    // written overflows 64 bits for average difficulties from about 4.2e11
    // to 8.6e11. There the widened arithmetic is the expected result.
    assert_eq!(wrapped, 56);
    assert_eq!(zero, 30);
}

#[test]
fn share_difficulty_matches_the_reference_vectors() {
    assert_eq!(SHARE_PARAMS.window, 120);
    assert_eq!(SHARE_PARAMS.target_secs, 10);
    let (total, wrapped, zero) = check_file("lwma1_shares.txt", &SHARE_PARAMS);
    assert_eq!(total, 721);
    // With a window of 120 and a target of 10 seconds the reference switches
    // formulas before 64 bits can overflow.
    assert_eq!(wrapped, 0);
    assert_eq!(zero, 31);
}

#[test]
fn the_vectors_cover_every_branch_of_the_reference() {
    for (file, params) in [
        ("lwma1_blocks.txt", &BLOCK_PARAMS),
        ("lwma1_shares.txt", &SHARE_PARAMS),
    ] {
        let vectors = vectors(file, params);
        let n = u128::from(params.window);
        let t = u128::from(params.target_secs);
        let switch_at = 2_000_000 * n * n * t;
        let (mut above, mut below, mut backwards, mut clamped, mut floored, mut wide) =
            (0, 0, 0, 0, 0, 0);
        let mut digit_units = std::collections::BTreeSet::new();
        for vector in &vectors {
            let sum: u128 = vector.window[1..]
                .iter()
                .map(|entry| entry.difficulty)
                .sum();
            if sum / n > switch_at {
                above += 1;
            } else {
                below += 1;
            }
            let times: Vec<u64> = vector.window.iter().map(|entry| entry.timestamp).collect();
            if times.windows(2).any(|pair| pair[1] <= pair[0]) {
                backwards += 1;
            }
            if times
                .windows(2)
                .any(|pair| pair[1] > pair[0] + 6 * params.target_secs)
            {
                clamped += 1;
            }
            if times.windows(2).all(|pair| pair[1] <= pair[0] + 1) {
                floored += 1;
            }
            if vector.as_written.is_none() {
                wide += 1;
            }
            // Which power of ten the digit step rounded to.
            let mut unit = 1_000_000_000u128;
            while unit > 1 && vector.widened <= unit * 100 {
                unit /= 10;
            }
            digit_units.insert(unit);
        }
        assert!(above > 50 && below > 300, "{file}: both formulas");
        assert!(backwards > 30, "{file}: out-of-order timestamps");
        assert!(clamped > 30, "{file}: the six-target clamp");
        assert!(floored >= 3, "{file}: the lower bound on the weighted sum");
        assert!(wide > 50, "{file}: difficulties past 64 bits");
        // Every unit of the digit step, from none (1) to 10^9.
        assert_eq!(digit_units.len(), 10, "{file}: every digit unit");
    }
}

// --- The rules around the reference -------------------------------------------------

fn steady_window(params: &Lwma1Params, entries: u64, difficulty: u128) -> Vec<WindowEntry> {
    (0..entries)
        .map(|index| WindowEntry {
            timestamp: 1_800_000_000 + index * params.target_secs,
            difficulty,
        })
        .collect()
}

#[test]
fn the_starting_difficulty_applies_until_the_window_is_full() {
    // Blocks: 60,000 until 61 blocks exist, counting the genesis block.
    assert_eq!(next_block_difficulty(&[]), Ok(60_000));
    for entries in [1, 2, 59, 60] {
        let window = steady_window(&BLOCK_PARAMS, entries, 60_000);
        assert_eq!(next_block_difficulty(&window), Ok(60_000), "{entries}");
    }
    let full = steady_window(&BLOCK_PARAMS, 61, 60_000);
    assert_eq!(next_block_difficulty(&full), Ok(59_400));

    // Shares: 5,000 until 121 shares exist.
    for entries in [0, 1, 120] {
        let window = steady_window(&SHARE_PARAMS, entries, 5_000);
        assert_eq!(next_share_difficulty(&window), Ok(5_000), "{entries}");
    }
    let full = steady_window(&SHARE_PARAMS, 121, 5_000);
    assert_eq!(next_share_difficulty(&full), Ok(4_950));
}

#[test]
fn the_starting_difficulty_does_not_depend_on_the_entries() {
    // Before the window is full nothing in it is read, not even a timestamp
    // the reference would refuse.
    let odd = vec![
        WindowEntry {
            timestamp: 0,
            difficulty: u128::MAX,
        };
        60
    ];
    assert_eq!(next_block_difficulty(&odd), Ok(60_000));
}

#[test]
fn a_window_longer_than_full_is_refused() {
    let window = steady_window(&BLOCK_PARAMS, 62, 60_000);
    assert_eq!(
        next_block_difficulty(&window),
        Err(DifficultyError::WrongWindowLength {
            expected: 61,
            actual: 62,
        })
    );
}

#[test]
fn the_reference_function_needs_a_full_window() {
    for entries in [0, 60, 62] {
        let window = steady_window(&BLOCK_PARAMS, entries, 60_000);
        assert_eq!(
            lwma1(&BLOCK_PARAMS, &window),
            Err(DifficultyError::WrongWindowLength {
                expected: 61,
                actual: entries,
            })
        );
    }
}

#[test]
fn a_difficulty_is_never_zero() {
    // Difficulty 1 with slow blocks: the reference computes 0.
    let mut window = steady_window(&BLOCK_PARAMS, 61, 1);
    for (index, entry) in window.iter_mut().enumerate() {
        entry.timestamp = 1_800_000_000 + index as u64 * 1_000;
    }
    assert_eq!(lwma1(&BLOCK_PARAMS, &window), Ok(0));
    assert_eq!(next_block_difficulty(&window), Ok(MINIMUM_DIFFICULTY));
    assert_eq!(MINIMUM_DIFFICULTY, 1);
}

#[test]
fn a_chain_at_the_minimum_difficulty_recovers() {
    // At difficulty 1 every hash is a block, so blocks arrive at once. The
    // difficulty must then climb. With a floor of zero it never could.
    let params = BLOCK_PARAMS;
    let mut window = steady_window(&params, 61, 1);
    for (index, entry) in window.iter_mut().enumerate() {
        entry.timestamp = 1_800_000_000 + index as u64;
    }
    let mut difficulty = next_block_difficulty(&window).unwrap();
    assert!(difficulty > 1);
    for _ in 0..200 {
        let last = *window.last().unwrap();
        window.remove(0);
        window.push(WindowEntry {
            timestamp: last.timestamp + 1,
            difficulty,
        });
        difficulty = next_block_difficulty(&window).unwrap();
    }
    assert!(difficulty > 1_000_000, "difficulty is {difficulty}");
}

#[test]
fn a_first_timestamp_below_the_target_is_refused() {
    let mut window = steady_window(&BLOCK_PARAMS, 61, 60_000);
    window[0].timestamp = 119;
    assert_eq!(
        lwma1(&BLOCK_PARAMS, &window),
        Err(DifficultyError::TimestampBeforeTarget)
    );
    window[0].timestamp = 120;
    assert!(lwma1(&BLOCK_PARAMS, &window).is_ok());
}

#[test]
fn arithmetic_past_128_bits_is_refused() {
    // The sum of the difficulties overflows.
    let window = steady_window(&BLOCK_PARAMS, 61, u128::MAX / 30);
    assert_eq!(
        lwma1(&BLOCK_PARAMS, &window),
        Err(DifficultyError::Overflow)
    );
    assert_eq!(
        next_block_difficulty(&window),
        Err(DifficultyError::Overflow)
    );

    // The largest difficulties whose sum fits still give a result. Blocks
    // arriving at once raise the difficulty about tenfold, and one sixtieth
    // of the limit times ten is below the limit. So the sum is the only step
    // that can overflow, and the other checks are a backstop.
    let mut window = steady_window(&BLOCK_PARAMS, 61, u128::MAX / 60);
    for entry in &mut window {
        entry.timestamp = 1_800_000_000;
    }
    let result = lwma1(&BLOCK_PARAMS, &window).unwrap();
    assert!(result > u128::MAX / 60 * 10);
}

#[test]
fn timestamps_at_the_64_bit_limit_do_not_wrap() {
    let mut window = steady_window(&BLOCK_PARAMS, 61, 60_000);
    for entry in &mut window {
        entry.timestamp = u64::MAX;
    }
    // Every solve time counts as one second, so the lower bound on the
    // weighted sum applies, as for blocks that arrive at once.
    let mut at_once = steady_window(&BLOCK_PARAMS, 61, 60_000);
    for entry in &mut at_once {
        entry.timestamp = 1_800_000_000;
    }
    assert_eq!(
        lwma1(&BLOCK_PARAMS, &window),
        lwma1(&BLOCK_PARAMS, &at_once)
    );
}

/// Mines a chain with a fixed hash rate and exact solve times, and returns
/// the difficulty after `blocks` blocks.
fn simulate(params: &Lwma1Params, hash_rate: u128, blocks: u64) -> u128 {
    let mut chain = vec![WindowEntry {
        timestamp: 1_800_000_000,
        difficulty: 0,
    }];
    let mut difficulty = params.starting_difficulty;
    for _ in 0..blocks {
        let start = chain.len().saturating_sub(params.window as usize + 1);
        difficulty = next_difficulty(params, &chain[start..]).unwrap();
        let solve_time = u64::try_from((difficulty / hash_rate).max(1)).unwrap();
        chain.push(WindowEntry {
            timestamp: chain.last().unwrap().timestamp + solve_time,
            difficulty,
        });
    }
    difficulty
}

#[test]
fn the_difficulty_settles_where_blocks_take_the_target_time() {
    // At a hash rate of H, blocks take the target time when the difficulty is
    // H times the target. From the starting difficulty, and from a hash rate
    // 100 times higher or lower than it suits, the chain gets there.
    for (params, rates) in [
        (&BLOCK_PARAMS, [5u128, 500, 50_000, 5_000_000]),
        (&SHARE_PARAMS, [5u128, 500, 50_000, 5_000_000]),
    ] {
        for hash_rate in rates {
            let settled = simulate(params, hash_rate, 2_000);
            let ideal = hash_rate * u128::from(params.target_secs);
            let low = ideal * 90 / 100;
            let high = ideal * 110 / 100;
            assert!(
                (low..=high).contains(&settled),
                "hash rate {hash_rate}: settled at {settled}, ideal {ideal}"
            );
        }
    }
}

proptest! {
    /// For any window of plausible values the function returns without
    /// panicking, the difficulty moves by a bounded factor, and consensus
    /// never sees zero.
    #[test]
    fn the_result_is_bounded(
        solve_times in prop::collection::vec(prop_oneof![0u64..=1, 0u64..2_000, 0u64..100_000], 60),
        backwards in prop::collection::vec(any::<bool>(), 60),
        difficulties in prop::collection::vec(1u128..1_000_000_000_000_000_000_000u128, 60),
    ) {
        let mut window = vec![WindowEntry { timestamp: 1_800_000_000, difficulty: 1 }];
        for index in 0..60 {
            let last = window.last().unwrap().timestamp;
            let timestamp = if backwards[index] && index % 7 == 0 {
                last.saturating_sub(solve_times[index])
            } else {
                last + solve_times[index]
            };
            window.push(WindowEntry { timestamp, difficulty: difficulties[index] });
        }
        let next = next_block_difficulty(&window).unwrap();
        prop_assert!(next >= MINIMUM_DIFFICULTY);

        let sum: u128 = difficulties.iter().sum();
        let average = sum / 60;
        // The slowest window divides the average by about 6, and the fastest
        // multiplies it by about 10. The digit step moves it by under 1%.
        prop_assert!(next <= average * 11);
        prop_assert!(next >= (average / 7).max(1));
    }
}
