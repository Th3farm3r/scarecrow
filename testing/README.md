# Test support shared between crates

The files here belong to no crate. Test code includes them by path:

```rust
#[path = "../../../../testing/fake_pow.rs"]
pub mod fake_pow;
```

| File | Holds |
| --- | --- |
| `fake_pow.rs` | A stand-in for RandomX in which the nonce decides how good a hash is. Consensus tests use it to build long chains at the real starting difficulties. |

Nothing here may be reachable from a library or a binary. `ci/check-fake-pow.sh`
fails if any file outside a `tests` directory names this directory.
