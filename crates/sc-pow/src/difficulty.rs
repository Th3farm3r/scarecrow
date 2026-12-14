//! The LWMA-1 difficulty algorithm, for both chains.
//!
//! [`lwma1`] follows the published reference line by line. The reference is
//! kept unchanged in `tests/vectors/lwma1_reference.cpp`, and the tests
//! require this code to match vectors computed by it exactly. The one
//! difference is the width of the integers: the reference declares 64-bit
//! integers, and Scarecrow difficulties are 128-bit, so every `uint64_t` of
//! the reference is a `u128` here. Nothing wraps: arithmetic that would pass
//! the 128-bit limit is an error.
//!
//! [`next_difficulty`] adds the two rules of this chain that the reference
//! leaves to its caller: the starting difficulty applies until the window is
//! full, and a difficulty is never zero.

use std::fmt;

use sc_primitives::constants::{
    BLOCK_DIFFICULTY_WINDOW, BLOCK_TIME_TARGET_SECS, SHARE_DIFFICULTY_WINDOW,
    SHARE_TIME_TARGET_SECS, STARTING_BLOCK_DIFFICULTY, STARTING_SHARE_DIFFICULTY,
};

/// The lowest difficulty a chain can have. The reference can compute zero,
/// which every hash would meet and from which it could never rise again.
pub const MINIMUM_DIFFICULTY: u128 = 1;

/// The settings of LWMA-1 for one chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lwma1Params {
    /// N: how many solve times the algorithm weighs.
    pub window: u64,
    /// T: the target time between entries, in seconds.
    pub target_secs: u64,
    /// The difficulty that applies until the window is full.
    pub starting_difficulty: u128,
}

/// LWMA-1 for the main chain: the last 60 blocks, 120 seconds apart.
pub const BLOCK_PARAMS: Lwma1Params = Lwma1Params {
    window: BLOCK_DIFFICULTY_WINDOW,
    target_secs: BLOCK_TIME_TARGET_SECS,
    starting_difficulty: STARTING_BLOCK_DIFFICULTY,
};

/// LWMA-1 for the share chain: the last 120 shares, 10 seconds apart.
pub const SHARE_PARAMS: Lwma1Params = Lwma1Params {
    window: SHARE_DIFFICULTY_WINDOW,
    target_secs: SHARE_TIME_TARGET_SECS,
    starting_difficulty: STARTING_SHARE_DIFFICULTY,
};

/// One block or share, as the difficulty algorithm sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowEntry {
    /// Its timestamp, in seconds since the Unix epoch.
    pub timestamp: u64,
    /// The difficulty it was mined at.
    pub difficulty: u128,
}

/// Why a difficulty could not be computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DifficultyError {
    /// The window does not hold the number of entries the function needs.
    WrongWindowLength {
        /// The number of entries needed, or the most allowed.
        expected: u64,
        /// The number of entries given.
        actual: u64,
    },
    /// The oldest timestamp is less than the target time, so the reference's
    /// first step, timestamp minus target, would go below zero. No real
    /// timestamp is that close to 1970.
    TimestampBeforeTarget,
    /// A value would pass the 128-bit limit. No real chain comes near it.
    Overflow,
}

impl fmt::Display for DifficultyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DifficultyError::WrongWindowLength { expected, actual } => {
                write!(
                    f,
                    "difficulty window has {actual} entries, expected {expected}"
                )
            }
            DifficultyError::TimestampBeforeTarget => {
                write!(f, "the oldest timestamp is less than the target time")
            }
            DifficultyError::Overflow => write!(f, "difficulty arithmetic overflows"),
        }
    }
}

impl std::error::Error for DifficultyError {}

/// The LWMA-1 reference, line by line.
///
/// `window` holds exactly N + 1 entries, oldest first. The algorithm reads
/// every timestamp and the difficulties of the last N entries. The oldest
/// entry's difficulty is not used, which matches the reference: it takes the
/// difference of two cumulative difficulties.
///
/// The result can be zero. [`next_difficulty`] is the function consensus
/// calls, and it never returns zero.
pub fn lwma1(params: &Lwma1Params, window: &[WindowEntry]) -> Result<u128, DifficultyError> {
    let n = u128::from(params.window);
    let t = u128::from(params.target_secs);

    // assert(timestamps.size() == N+1);
    let needed = params
        .window
        .checked_add(1)
        .ok_or(DifficultyError::Overflow)?;
    if window.len() as u64 != needed || params.window == 0 || params.target_secs == 0 {
        return Err(DifficultyError::WrongWindowLength {
            expected: needed,
            actual: window.len() as u64,
        });
    }

    // previous_timestamp = timestamps[0]-T;
    let mut previous_timestamp = u128::from(window[0].timestamp)
        .checked_sub(t)
        .ok_or(DifficultyError::TimestampBeforeTarget)?;

    // for ( i = 1; i <= N; i++) {
    let six_t = t.checked_mul(6).ok_or(DifficultyError::Overflow)?;
    let mut l: u128 = 0;
    let mut difficulty_sum: u128 = 0;
    let mut i: u128 = 0;
    for entry in &window[1..] {
        i += 1;
        // Safely prevent out-of-sequence timestamps
        // if ( timestamps[i]  > previous_timestamp ) {   this_timestamp = timestamps[i];  }
        // else {  this_timestamp = previous_timestamp+1;   }
        let timestamp = u128::from(entry.timestamp);
        let this_timestamp = if timestamp > previous_timestamp {
            timestamp
        } else {
            previous_timestamp + 1
        };
        // L +=  i*std::min(6*T ,this_timestamp - previous_timestamp);
        let solve_time = six_t.min(this_timestamp - previous_timestamp);
        let weighted = i.checked_mul(solve_time).ok_or(DifficultyError::Overflow)?;
        l = l.checked_add(weighted).ok_or(DifficultyError::Overflow)?;
        // previous_timestamp = this_timestamp;
        previous_timestamp = this_timestamp;

        // The reference reads cumulative difficulties. Their difference over
        // the window is the sum of these.
        difficulty_sum = difficulty_sum
            .checked_add(entry.difficulty)
            .ok_or(DifficultyError::Overflow)?;
    }

    // if (L < N*N*T/20 ) { L =  N*N*T/20; }
    let n_n_t = n
        .checked_mul(n)
        .and_then(|value| value.checked_mul(t))
        .ok_or(DifficultyError::Overflow)?;
    let l_floor = n_n_t / 20;
    if l < l_floor {
        l = l_floor;
    }

    // avg_D = ( cumulative_difficulties[N] - cumulative_difficulties[0] )/ N;
    let avg_d = difficulty_sum / n;

    // Prevent round off error for small D and overflow for large D.
    // if (avg_D > 2000000*N*N*T) {
    //     next_D = (avg_D/(200*L))*(N*(N+1)*T*99);
    // }
    // else {    next_D = (avg_D*N*(N+1)*T*99)/(200*L);    }
    let switch_at = n_n_t
        .checked_mul(2_000_000)
        .ok_or(DifficultyError::Overflow)?;
    let n_n1_t_99 = n
        .checked_mul(n + 1)
        .and_then(|value| value.checked_mul(t))
        .and_then(|value| value.checked_mul(99))
        .ok_or(DifficultyError::Overflow)?;
    let l_200 = l.checked_mul(200).ok_or(DifficultyError::Overflow)?;
    let mut next_d = if avg_d > switch_at {
        (avg_d / l_200)
            .checked_mul(n_n1_t_99)
            .ok_or(DifficultyError::Overflow)?
    } else {
        avg_d
            .checked_mul(n_n1_t_99)
            .ok_or(DifficultyError::Overflow)?
            / l_200
    };

    // Optional. Make all insignificant digits zero for easy reading.
    // i = 1000000000;
    // while (i > 1) {
    //     if ( next_D > i*100 ) { next_D = ((next_D+i/2)/i)*i; break; }
    //     else { i /= 10; }
    // }
    let mut unit: u128 = 1_000_000_000;
    while unit > 1 {
        if next_d > unit * 100 {
            let rounded_up = next_d
                .checked_add(unit / 2)
                .ok_or(DifficultyError::Overflow)?;
            next_d = (rounded_up / unit) * unit;
            break;
        }
        unit /= 10;
    }

    // return  next_D;
    Ok(next_d)
}

/// The difficulty required of the next block or share on a chain.
///
/// `window` holds the most recent entries of the chain, oldest first, ending
/// with the parent of the one being mined. It holds N + 1 entries, or every
/// entry from the genesis entry on while the chain is shorter than that.
///
/// - While the window is not full, the starting difficulty applies.
/// - Once it is full, the difficulty is the LWMA-1 result, and at least
///   [`MINIMUM_DIFFICULTY`].
pub fn next_difficulty(
    params: &Lwma1Params,
    window: &[WindowEntry],
) -> Result<u128, DifficultyError> {
    let full = params
        .window
        .checked_add(1)
        .ok_or(DifficultyError::Overflow)?;
    let length = window.len() as u64;
    if length > full {
        return Err(DifficultyError::WrongWindowLength {
            expected: full,
            actual: length,
        });
    }
    if length < full {
        return Ok(params.starting_difficulty);
    }
    Ok(lwma1(params, window)?.max(MINIMUM_DIFFICULTY))
}

/// Rule: the `block_difficulty` of a block is the LWMA-1 result for its
/// parent block, over the last 60 blocks with a target of 120 seconds.
pub fn next_block_difficulty(window: &[WindowEntry]) -> Result<u128, DifficultyError> {
    next_difficulty(&BLOCK_PARAMS, window)
}

/// Rule: the `share_difficulty` of a share is the LWMA-1 result for its
/// parent share, over the last 120 shares with a target of 10 seconds.
/// Uncles are not part of the window.
pub fn next_share_difficulty(window: &[WindowEntry]) -> Result<u128, DifficultyError> {
    next_difficulty(&SHARE_PARAMS, window)
}
