// Writes LWMA-1 test vectors from the reference function.
//
// lwma1_reference.cpp is the published reference, unchanged. This program
// compiles that one text twice:
//
// - "as written", with the 64-bit integers the reference declares;
// - "widened", with every uint64_t made a 128-bit integer by a macro. The
//   text is still unchanged. Scarecrow difficulties are 128-bit, so this is
//   the arithmetic the Rust code follows, line by line.
//
// Where the 64-bit arithmetic does not overflow, the two builds must agree,
// and this program stops if they do not. Where it does overflow, the vector
// is marked "wrapped" and only the widened result is the expected one.
//
// Usage: lwma1_vectors blocks|shares
//
// Output: one vector per line, as
//   name N T as_written widened timestamps cumulative_difficulties
// with the two lists comma-separated and N + 1 long. as_written is "-" when
// the inputs do not fit in 64 bits, and "wrapped:<value>" when the 64-bit
// arithmetic overflowed.

#include <algorithm>
#include <cassert>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

typedef unsigned __int128 u128;

namespace as_written {
typedef uint64_t difficulty_type;
#include "lwma1_reference.cpp"
}

namespace widened {
typedef unsigned __int128 difficulty_type;
#define uint64_t unsigned __int128
#include "lwma1_reference.cpp"
#undef uint64_t
}

static std::string decimal(u128 value) {
	if (value == 0) {
		return "0";
	}
	std::string digits;
	while (value > 0) {
		digits.push_back((char)('0' + (int)(value % 10)));
		value /= 10;
	}
	std::reverse(digits.begin(), digits.end());
	return digits;
}

// A small fixed random number generator (splitmix64), so the file is the same
// on every run and on every machine.
static uint64_t rngState = 0;
static uint64_t next64() {
	uint64_t z = (rngState += 0x9e3779b97f4a7c15ULL);
	z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9ULL;
	z = (z ^ (z >> 27)) * 0x94d049bb133111ebULL;
	return z ^ (z >> 31);
}
static uint64_t below(uint64_t bound) {
	return next64() % bound;
}

static uint64_t N;
static uint64_t T;
static const uint64_t START = 1800000000ULL;
static const u128 U64_MAX = (u128)UINT64_MAX;
static int wrappedCount = 0;

// Builds the two lists from solve times and per-block difficulties, calls
// both builds of the reference and prints the vector. A negative solve time
// is a timestamp that goes backwards.
static void vector(const std::string &name, const std::vector<int64_t> &solveTimes,
		const std::vector<u128> &difficulties, uint64_t firstTimestamp = START) {
	assert(solveTimes.size() == N && difficulties.size() == N);
	std::vector<u128> timestamps(N + 1), cumulative(N + 1);
	timestamps[0] = firstTimestamp;
	// The first cumulative difficulty is arbitrary: only differences matter.
	cumulative[0] = 1000000;
	bool fits = true;
	for (uint64_t i = 1; i <= N; i++) {
		timestamps[i] = (u128)((__int128)timestamps[i - 1] + solveTimes[i - 1]);
		cumulative[i] = cumulative[i - 1] + difficulties[i - 1];
		if (cumulative[i] > U64_MAX) {
			fits = false;
		}
	}

	u128 wide = widened::LWMA1_(timestamps, cumulative, T, N, 1000000, 0, 0);

	std::string narrowText = "-";
	if (fits) {
		std::vector<uint64_t> timestamps64(N + 1), cumulative64(N + 1);
		for (uint64_t i = 0; i <= N; i++) {
			timestamps64[i] = (uint64_t)timestamps[i];
			cumulative64[i] = (uint64_t)cumulative[i];
		}
		uint64_t narrow = as_written::LWMA1_(timestamps64, cumulative64, T, N, 1000000, 0, 0);
		// The one place 64-bit arithmetic can overflow in the reference is the
		// product in its "else" branch.
		u128 averageDifficulty = (cumulative[N] - cumulative[0]) / N;
		u128 product = averageDifficulty * N * (N + 1) * T * 99;
		bool overflowed = averageDifficulty <= (u128)2000000 * N * N * T && product > U64_MAX;
		if (overflowed) {
			narrowText = "wrapped:" + decimal(narrow);
			wrappedCount++;
		} else {
			if ((u128)narrow != wide) {
				fprintf(stderr, "%s: the two builds of the reference disagree\n", name.c_str());
				exit(1);
			}
			narrowText = decimal(narrow);
		}
	}

	printf("%s %s %s %s %s ", name.c_str(), decimal(N).c_str(), decimal(T).c_str(),
		narrowText.c_str(), decimal(wide).c_str());
	for (uint64_t i = 0; i <= N; i++) {
		printf("%s%s", i ? "," : "", decimal(timestamps[i]).c_str());
	}
	printf(" ");
	for (uint64_t i = 0; i <= N; i++) {
		printf("%s%s", i ? "," : "", decimal(cumulative[i]).c_str());
	}
	printf("\n");
}

static std::vector<int64_t> constantTimes(int64_t solveTime) {
	return std::vector<int64_t>(N, solveTime);
}
static std::vector<u128> constantDifficulty(u128 difficulty) {
	return std::vector<u128>(N, difficulty);
}
static std::string label(const char *base, u128 number) {
	return std::string(base) + "_" + decimal(number);
}

// A solve time around the target with a long tail, like real mining: the sum
// of a few uniform draws, sometimes stretched.
static int64_t randomSolveTime(uint64_t mean) {
	uint64_t draw = below(2 * mean + 1);
	if (below(8) == 0) {
		draw += below(6 * mean + 1);
	}
	if (below(40) == 0) {
		draw += below(20 * mean + 1);
	}
	return (int64_t)draw;
}

// The digit step of the reference, used only by the helper below.
static u128 zeroLowDigits(u128 value) {
	u128 i = 1000000000;
	while (i > 1) {
		if (value > i * 100) {
			return ((value + i / 2) / i) * i;
		}
		i /= 10;
	}
	return value;
}

// Whether the reference's two formulas give different answers for a window
// of constant difficulty. Used only to pick inputs for section 13.
static bool formulaChoiceMatters(const std::vector<int64_t> &solveTimes, u128 difficulty) {
	u128 L = 0;
	// The first solve time is measured from the first timestamp minus T.
	u128 previous = START - T, current = START;
	for (uint64_t i = 1; i <= N; i++) {
		current = current + (u128)solveTimes[i - 1];
		u128 thisTime = current > previous ? current : previous + 1;
		L += i * std::min((u128)6 * T, thisTime - previous);
		previous = thisTime;
		current = thisTime;
	}
	if (L < (u128)N * N * T / 20) {
		L = (u128)N * N * T / 20;
	}
	u128 k = (u128)N * (N + 1) * T * 99;
	u128 divideFirst = (difficulty / (200 * L)) * k;
	u128 multiplyFirst = (difficulty * k) / (200 * L);
	return zeroLowDigits(divideFirst) != zeroLowDigits(multiplyFirst);
}

int main(int argc, char **argv) {
	if (argc != 2) {
		fprintf(stderr, "usage: lwma1_vectors blocks|shares\n");
		return 1;
	}
	if (strcmp(argv[1], "blocks") == 0) {
		N = 60;
		T = 120;
		rngState = 0x5ca2ec20b10c5ULL;
	} else if (strcmp(argv[1], "shares") == 0) {
		N = 120;
		T = 10;
		rngState = 0x5ca2ec205ba2e5ULL;
	} else {
		fprintf(stderr, "usage: lwma1_vectors blocks|shares\n");
		return 1;
	}
	const u128 threshold = (u128)2000000 * N * N * T;
	const int64_t target = (int64_t)T;

	// 1. Steady state: every solve time is the target.
	const u128 steady[] = { 1, 2, 7, 99, 100, 101, 999, 1000, 1001, 5000, 60000, 123456,
		1000000, 123456789, 1000000000000ULL, 4000000000000000ULL };
	for (u128 difficulty : steady) {
		vector(label("steady", difficulty), constantTimes(target), constantDifficulty(difficulty));
	}

	// 2. Constant solve times away from the target.
	const int64_t fixedTimes[] = { 1, 2, target / 2, target - 1, target + 1, 2 * target,
		3 * target, 6 * target - 1, 6 * target, 6 * target + 1, 60 * target };
	for (int64_t solveTime : fixedTimes) {
		vector(label("solve_time", (u128)solveTime) + "_low", constantTimes(solveTime), constantDifficulty(5000));
		vector(label("solve_time", (u128)solveTime) + "_high", constantTimes(solveTime), constantDifficulty(987654321));
	}

	// 3. The lower bound on the weighted sum: blocks arriving at once.
	vector("all_at_once", constantTimes(0), constantDifficulty(60000));
	vector("all_backwards", constantTimes(-1), constantDifficulty(60000));
	{
		std::vector<int64_t> times = constantTimes(0);
		times[N - 1] = 1;
		vector("all_at_once_but_last", times, constantDifficulty(60000));
	}

	// 4. Hash rate jumps: the solve time changes part of the way through.
	const uint64_t splits[] = { 1, N / 4, N / 2, 3 * N / 4, N - 1 };
	for (uint64_t split : splits) {
		std::vector<int64_t> faster(N), slower(N);
		for (uint64_t i = 0; i < N; i++) {
			faster[i] = i < split ? target : std::max<int64_t>(1, target / 10);
			slower[i] = i < split ? target : target * 10;
		}
		vector(label("hash_rate_up_after", split), faster, constantDifficulty(250000));
		vector(label("hash_rate_down_after", split), slower, constantDifficulty(250000));
	}

	// 5. Out-of-order timestamps.
	{
		std::vector<int64_t> times = constantTimes(target);
		times[N / 2] = -3 * target;
		vector("one_step_back", times, constantDifficulty(77777));
		times[N / 2 + 1] = 7 * target;
		vector("one_step_back_then_forward", times, constantDifficulty(77777));
		times = constantTimes(target);
		times[N - 1] = -50 * target;
		vector("last_far_back", times, constantDifficulty(77777));
		times = constantTimes(target);
		times[0] = -2 * target;
		vector("first_step_back", times, constantDifficulty(77777));
		times = constantTimes(target);
		times[0] = -target;
		vector("first_equal_to_start_minus_target", times, constantDifficulty(77777));
		for (uint64_t i = 0; i < N; i++) {
			times[i] = (i % 2 == 0) ? 3 * target : -target;
		}
		vector("zigzag", times, constantDifficulty(77777));
	}

	// 6. One very long solve time, at each end and in the middle.
	const uint64_t places[] = { 0, N / 2, N - 1 };
	for (uint64_t place : places) {
		std::vector<int64_t> times = constantTimes(target);
		times[place] = 100000 * target;
		vector(label("long_gap_at", place), times, constantDifficulty(424242));
	}

	// 7. The first timestamp at its smallest allowed value.
	vector("first_timestamp_equals_target", constantTimes(target), constantDifficulty(5000), T);

	// 8. Around the reference's switch between its two formulas.
	const u128 around[] = { threshold - 1, threshold, threshold + 1, threshold + 2,
		2 * threshold, 1000 * threshold + 7 };
	for (u128 difficulty : around) {
		vector(label("formula_switch", difficulty), constantTimes(target), constantDifficulty(difficulty));
		vector(label("formula_switch_fast", difficulty), constantTimes(1), constantDifficulty(difficulty));
		vector(label("formula_switch_slow", difficulty), constantTimes(7 * target), constantDifficulty(difficulty));
	}

	// 9. Where the 64-bit product overflows before the switch, if it does for
	// these parameters.
	const u128 overflowsFrom = U64_MAX / ((u128)N * (N + 1) * T * 99) + 1;
	if (overflowsFrom <= threshold) {
		const u128 inside[] = { overflowsFrom - 1, overflowsFrom, overflowsFrom + 1,
			(overflowsFrom + threshold) / 2, threshold };
		for (u128 difficulty : inside) {
			vector(label("product_past_64_bits", difficulty), constantTimes(target), constantDifficulty(difficulty));
		}
	}

	// 10. The step that zeroes low digits: results on each side of each edge.
	// With every solve time equal to the target, the result before that step
	// is the difficulty times 99 / 100.
	for (u128 edge = 1000; edge <= (u128)100000000000000ULL; edge *= 10) {
		for (int offset = -2; offset <= 2; offset++) {
			u128 wanted = (u128)((__int128)edge + offset);
			u128 difficulty = (wanted * 100 + 98) / 99;
			vector(label("digits_edge", edge) + (offset < 0 ? "_minus_" : "_plus_") + decimal((u128)abs(offset)),
				constantTimes(target), constantDifficulty(difficulty));
		}
	}

	// 11. Difficulties that only 128 bits hold.
	const u128 huge[] = { (u128)UINT64_MAX, (u128)UINT64_MAX + 1, (u128)UINT64_MAX * 1000 + 999,
		(u128)1 << 80, ((u128)1 << 96) + 123456789, (u128)1 << 100 };
	for (u128 difficulty : huge) {
		vector(label("wide", difficulty), constantTimes(target), constantDifficulty(difficulty));
		vector(label("wide_fast", difficulty), constantTimes(target / 3 + 1), constantDifficulty(difficulty));
	}

	// 12. Random windows: random solve times, some backwards, and difficulties
	// that wander around a base of every size.
	const u128 bases[] = { 1, 30, 5000, 60000, 1000000, 500000000, 80000000000ULL,
		threshold / 3, threshold, 3 * threshold, 40000000000000000ULL, (u128)1 << 70, (u128)1 << 90 };
	for (int round = 0; round < 40; round++) {
		for (u128 base : bases) {
			std::vector<int64_t> times(N);
			std::vector<u128> difficulties(N);
			uint64_t mean = T;
			if (round % 4 == 1) mean = T / 3 + 1;
			if (round % 4 == 2) mean = 3 * T;
			u128 difficulty = base;
			for (uint64_t i = 0; i < N; i++) {
				times[i] = randomSolveTime(mean);
				if (round % 5 == 3 && below(10) == 0) {
					times[i] = -(int64_t)below(4 * T + 1);
				}
				// Wander by up to 2 per cent a block, and never reach zero.
				u128 step = difficulty / 50;
				if (below(2) == 0) {
					difficulty += below(1000) * step / 1000;
				} else {
					difficulty -= below(1000) * step / 1000;
				}
				if (difficulty == 0) difficulty = 1;
				difficulties[i] = difficulty;
			}
			vector("random_" + decimal(round) + "_" + decimal(base), times, difficulties);
		}
	}

	// 13. Windows where the choice between the reference's two formulas
	// changes the answer. The two differ only in rounding, and the digit step
	// hides most of the difference, so such windows are searched for. The
	// helper below only picks the inputs. The expected results still come
	// from the reference.
	for (int side = 0; side < 2; side++) {
		int found = 0;
		for (int attempt = 0; attempt < 200000 && found < 25; attempt++) {
			// Below the switch on side 0, above it on side 1.
			u128 low = side == 0 ? threshold / 2 : threshold + 1;
			u128 span = side == 0 ? threshold / 2 : threshold;
			u128 difficulty = low + ((u128)next64() << 20 | below(1 << 20)) % span;
			std::vector<int64_t> times(N);
			for (uint64_t i = 0; i < N; i++) {
				times[i] = randomSolveTime(3 * T);
			}
			if (formulaChoiceMatters(times, difficulty)) {
				vector(std::string(side == 0 ? "formula_matters_below_" : "formula_matters_above_") + decimal(found),
					times, constantDifficulty(difficulty));
				found++;
			}
		}
		if (found < 25) {
			fprintf(stderr, "too few windows where the formula choice matters\n");
			return 1;
		}
	}

	fprintf(stderr, "%s: %d vectors are in the range where 64-bit arithmetic wraps\n", argv[1], wrappedCount);
	return 0;
}
