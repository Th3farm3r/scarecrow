# Test vectors

Both files are from the NIST ACVP-Server repository on GitHub
(`usnistgov/ACVP-Server`), commit `c719d09b`, under
`gen-val/json-files/SLH-DSA-keyGen-FIPS205` and
`gen-val/json-files/SLH-DSA-sigVer-FIPS205`, each named
`internalProjection.json` there.

Both were changed on 2026-12-15: each keeps one test group and drops the
others. The key generation file keeps the SLH-DSA-SHA2-128s group. The
signature verification file keeps the SLH-DSA-SHA2-128s group that uses the
external interface in pure mode, which is the mode Scarecrow uses. No value
was altered.

NIST's software notice, which covers both files, is in full in
`crates/sc-crypto/tests/vectors/README.md`.
