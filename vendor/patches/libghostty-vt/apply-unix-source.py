"""Apply the fork's pinned Unix source profile before the functional patches."""

import argparse
import hashlib
from pathlib import Path
import re


def apply_ed(source, script):
    lines = source.splitlines(keepends=True)
    commands = iter(script.splitlines(keepends=True))
    for command in commands:
        match = re.fullmatch(rb"(\d+)(?:,(\d+))?([acd])\n", command)
        if not match:
            raise ValueError(f"invalid ed range: {command!r}")
        start, end, operation = match.groups()
        first = int(start) if operation == b"a" else int(start) - 1
        last = int(end or start)
        replacement = []
        if operation != b"d":
            for line in commands:
                if line == b".\n":
                    break
                replacement.append(line)
            else:
                raise ValueError("unterminated ed replacement")
        lines[first:last] = replacement
    return b"".join(lines)


def apply_profile(destination):
    profile = Path(__file__).with_name("unix-source.ed").read_bytes()
    updates = []
    for block in re.split(rb"^@@ ", profile, flags=re.MULTILINE)[1:]:
        header, script = block.split(b"\n", 1)
        before, after, filename = header.decode().split(" ", 2)
        path = destination / filename
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != before:
            raise ValueError(f"{filename} differs from the pinned upstream source")
        output = None
        if after != "-":
            output = apply_ed(data, script)
            if hashlib.sha256(output).hexdigest() != after:
                raise ValueError(f"incorrect transformed contents for {filename}")
        updates.append((path, output))

    for path, output in updates:
        if output is None:
            path.unlink()
        else:
            path.write_bytes(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="freshly extracted source tree")
    apply_profile(parser.parse_args().source)
