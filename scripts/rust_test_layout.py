"""Catch inline Rust test cases in production sources without a parser dependency."""
from pathlib import Path
import re
import sys

# Check Rust's built-in attribute and namespaced runners such as tokio::test.
# Match at the beginning of a line so documentation examples are ignored.
case = re.compile(r"(?m)^[ \t]*#\s*\[\s*(?:\w+::)*test\s*[\](]")

def is_unit_test_file(path: Path) -> bool:
    """Identify dedicated suites relative to the workspace root."""
    return (
        path.parts[:1] == ("crates",)
        and path.parts[2:3] == ("src",)
        and ("tests" in path.parts[3:] or path.name == "tests.rs" or path.name.endswith("_tests.rs"))
    )


def main() -> None:
    errors = []
    for path in sorted(Path("crates").glob("*/src/**/*.rs")):
        if is_unit_test_file(path):
            continue
        source = path.read_text(encoding="utf-8")
        for match in case.finditer(source):
            line = source.count("\n", 0, match.start()) + 1
            errors.append(f"{path}:{line}: move this test to a dedicated test file")
    if errors:
        sys.exit("\n".join(errors))
    print("Rust test layout passed")


if __name__ == "__main__":
    main()
