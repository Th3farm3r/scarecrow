// Writes RandomX test vectors for the Scarecrow salt.
//
// This program calls the RandomX library directly, through its C interface.
// It shares no code with the Rust binding, so a vector that the binding
// reproduces checks the binding and not just a round trip.
//
// ci/check-randomx.sh builds it against RandomX v1.2.3 with the salt line
// patched, runs it, and compares its output with randomx_scarecrow.txt.
//
// Output: one vector per line, as
//   name key_hex input_hex hash_hex
// where "-" stands for an empty byte string.

#include <cfenv>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

#include "randomx.h"

typedef std::vector<uint8_t> Bytes;

static Bytes text(const char *s) {
	return Bytes(s, s + strlen(s));
}

static Bytes fromHex(const char *hex) {
	Bytes out;
	for (size_t i = 0; hex[i] != 0 && hex[i + 1] != 0; i += 2) {
		char pair[3] = { hex[i], hex[i + 1], 0 };
		out.push_back((uint8_t)strtoul(pair, nullptr, 16));
	}
	return out;
}

// Bytes that follow a fixed pattern: (index * step + start) mod 256.
static Bytes pattern(size_t length, unsigned step, unsigned start) {
	Bytes out(length);
	for (size_t i = 0; i < length; i++) {
		out[i] = (uint8_t)((i * step + start) & 0xff);
	}
	return out;
}

static std::string toHex(const uint8_t *data, size_t length) {
	if (length == 0) {
		return "-";
	}
	static const char digits[] = "0123456789abcdef";
	std::string out;
	for (size_t i = 0; i < length; i++) {
		out.push_back(digits[data[i] >> 4]);
		out.push_back(digits[data[i] & 15]);
	}
	return out;
}

// Hashes in light mode with the given flags.
static void lightHash(randomx_flags flags, const Bytes &key, const Bytes &input, uint8_t *hash) {
	randomx_cache *cache = randomx_alloc_cache(flags);
	if (cache == nullptr) {
		fprintf(stderr, "cache allocation failed\n");
		exit(1);
	}
	randomx_init_cache(cache, key.data(), key.size());
	randomx_vm *vm = randomx_create_vm(flags, cache, nullptr);
	if (vm == nullptr) {
		fprintf(stderr, "virtual machine creation failed\n");
		exit(1);
	}
	static const uint8_t none = 0;
	randomx_calculate_hash(vm, input.empty() ? &none : input.data(), input.size(), hash);
	// RandomX programs change the floating point rounding mode while they
	// run. The library must put it back before it returns.
	if (fegetround() != FE_TONEAREST) {
		fprintf(stderr, "the rounding mode was not restored\n");
		exit(1);
	}
	randomx_destroy_vm(vm);
	randomx_release_cache(cache);
}

// Added to the flags of every machine: RANDOMX_FLAG_V2, or nothing.
static int version = 0;

static void vector(const char *name, const Bytes &key, const Bytes &input) {
	uint8_t compiled[RANDOMX_HASH_SIZE];
	uint8_t interpreted[RANDOMX_HASH_SIZE];
	// The compiler with every feature the CPU has, then the plain interpreter
	// with software AES and portable Argon2. The two must agree.
	lightHash((randomx_flags)(randomx_get_flags() | version), key, input, compiled);
	lightHash((randomx_flags)version, key, input, interpreted);
	if (memcmp(compiled, interpreted, RANDOMX_HASH_SIZE) != 0) {
		fprintf(stderr, "%s: the compiler and the interpreter disagree\n", name);
		exit(1);
	}
	printf("%s %s %s %s\n", name,
		toHex(key.data(), key.size()).c_str(),
		toHex(input.data(), input.size()).c_str(),
		toHex(compiled, RANDOMX_HASH_SIZE).c_str());
}

int main(int argc, char **argv) {
	if (argc > 1 && strcmp(argv[1], "v2") == 0) {
		version = RANDOMX_FLAG_V2;
	}
	// The startup self-test of the node.
	vector("self_test", text("scarecrow self-test key"), text("scarecrow self-test input"));

	// The keys and inputs of the reference tests in RandomX's src/tests/tests.cpp,
	// "Hash test" a to f. Their hashes under the upstream salt are in
	// randomx_reference.txt. Under the Scarecrow salt every hash differs.
	const char *lorem = "sed do eiusmod tempor incididunt ut labore et dolore magna aliqua";
	vector("reference_a", text("test key 000"), text("This is a test"));
	vector("reference_b", text("test key 000"), text("Lorem ipsum dolor sit amet"));
	vector("reference_c", text("test key 000"), text(lorem));
	vector("reference_d", text("test key 001"), text(lorem));
	vector("reference_e", text("test key 001"), fromHex("0b0b98bea7e805e0010a2126d287a2a0cc833d312cb786385a7c2f9de69d25537f584a9bc9977b00000000666fd8753bf61a8631f12984e3fd44f4014eca629276817b56f32e9b68bd82f416"));
	vector("reference_f", fromHex("7797373ea4633194640bf8d8c3b66724d6aa7bd2dc20e009df2f8f1710abe8"), fromHex("1010e1eaf8cf067b37b5f0ee031ab23ed1755e090a3af4415830145853e2be3e1f6821fed84dae58d00e00da5214d6c1f2d0622e0abd51f9373d04e0b0f8e6d6514d90689721c4aac5a9bb0d"));

	// Shapes the node uses: a 32-byte block ID as the key, and inputs the size
	// of a share header with no uncles (146 bytes) and with three (242 bytes).
	vector("key_32_bytes_header_146", pattern(32, 1, 0), pattern(146, 7, 3));
	vector("key_32_bytes_header_242", pattern(32, 1, 0), pattern(242, 11, 5));
	vector("key_all_zero_header_146", Bytes(32, 0), pattern(146, 7, 3));
	vector("empty_input", pattern(32, 1, 0), Bytes());
	return 0;
}
