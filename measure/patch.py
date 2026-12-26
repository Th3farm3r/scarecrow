"""Measuring only: the number of workers while catching up from CATCH_UP."""
import sys

path = sys.argv[1] + "/crates/sc-net/src/verify.rs"
text = open(path, encoding="utf-8").read()
line = "pub fn catch_up_workers() -> usize {\n"
assert text.count(line) == 1
text = text.replace(
    line,
    line
    + '    if let Some(count) = std::env::var("CATCH_UP").ok().and_then(|text| text.parse().ok()) {\n'
    + "        return count;\n    }\n",
)
open(path, "w", encoding="utf-8", newline="\n").write(text)
