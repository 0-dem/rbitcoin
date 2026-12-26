#!/usr/bin/env python3
"""Drop listed mutants in code this host does not compile.

cargo-mutants lists every function in a file, including one under
``#[cfg(windows)]``. On a host that does not compile it, the mutant changes
nothing and the suite passes, so it is a miss no test can close.

A mutant is dropped only when a ``cfg`` around it, or around the ``mod`` line
that names its file, is false for certain. Anything unknown is kept.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

# The features no nightly build turns on. Any other feature may be on
# through a dependent, so it is unknown.
OFF_FEATURES = {'feature="write-probe"'}
_TOKEN = re.compile(
    r"//[^\n]*"
    r"|(?P<block>/\*)"
    r'|[bc]?r(?P<hash>#*)".*?"(?P=hash)'
    r'|[bc]?"(?:\\.|[^"\\])*"'
    r"|b?'(?:\\.[^']*|[^'\\])'",
    re.S,
)
_ATTR = re.compile(r"\s*#\[")
# An item or `let` ends at `;` or its braces. A `,` in it is in a generic
# list, such as `Result<T, E>`. Fields, arms, and arguments end at a `,`, and
# so do a `fn(u8) -> u8` type and a `const { }` block: an item has a name.
_ITEM = re.compile(
    r"(?:pub\b\s*(?:\([^)]*\)\s*)?)?(?:"
    r"(?:(?:default|async|unsafe|extern|const)\s+)*fn\s+\w"
    r"|(?:unsafe\s+)?(?:struct|enum|union|trait|mod|type)\s+\w"
    r"|(?:unsafe\s+)?impl\b|use\s|let\s|macro_rules\s*!"
    r"|(?:const|static(?:\s+mut)?)\s+\w+\s*:)"
)
_BLOCK_EDGE = re.compile(r"/\*|\*/")


def _comment_end(text: str, start: int) -> int:
    """End of the block comment at ``start``. Rust nests them."""
    depth = 0
    for edge in _BLOCK_EDGE.finditer(text, start):
        depth += 1 if edge[0] == "/*" else -1
        if depth == 0:
            return edge.end()
    return len(text)


def mask(text: str) -> str:
    """``text`` with comments and literals blanked. Offsets do not move."""
    out: list[str] = []
    at = 0
    while match := _TOKEN.search(text, at):
        end = _comment_end(text, match.start()) if match["block"] else match.end()
        out.append(text[at : match.start()])
        out.append(re.sub(r"[^\n]", " ", text[match.start() : end]))
        at = end
    out.append(text[at:])
    return "".join(out)


def _close(code: str, at: int) -> int:
    """Offset past the bracket that closes the one already open before ``at``."""
    depth = 1
    while at < len(code) and depth:
        depth += (code[at] in "([{") - (code[at] in ")]}")
        at += 1
    return at


def _item_end(code: str, at: int) -> int:
    """End of the item, statement, or block that starts at ``at``.

    Where this guesses, it ends early. That keeps a mutant that could have
    been dropped, never the reverse.
    """
    ends = ";" if _ITEM.match(code, at) else ";,"
    if code[at : at + 1] == "{":
        return _close(code, at + 1)
    while at < len(code):
        char = code[at]
        if char in ")]}":
            return at
        if char in "([{":
            at = _close(code, at + 1)
            if char == "{" and not re.match(r"\s*(?:[.?;,)]|else\b)", code[at:at + 200]):
                return at
            continue
        at += 1
        if char in ends:
            return at
    return at


def regions(text: str) -> list[tuple[int, int, str]]:
    """``(start, end, predicate)`` for every ``cfg`` attribute in ``text``."""
    code = mask(text)
    found = []
    for attr in re.finditer(r"#(!?)\[cfg\(", code):
        inside = _close(code, attr.end())
        predicate = text[attr.end() : inside - 1]
        at = _close(code, inside)
        if attr[1]:
            # An inner attribute governs the block it is in, or the file.
            found.append((attr.start(), _close(code, at), predicate))
            continue
        while more := _ATTR.match(code, at):
            at = _close(code, more.end())
        while at < len(code) and code[at].isspace():
            at += 1
        found.append((attr.start(), _item_end(code, at), predicate))
    return found


def _split_args(text: str) -> list[str]:
    parts, depth, start = [], 0, 0
    for i, char in enumerate(text):
        depth += (char == "(") - (char == ")")
        if char == "," and depth == 0:
            parts.append(text[start:i])
            start = i + 1
    parts.append(text[start:])
    return [part for part in parts if part.strip()]


def truth(predicate: str, host: set[str]) -> bool | None:
    """The predicate on this host, or None when it cannot be known.

    ``host`` is the lines of ``rustc --print cfg``. A bare name that is not
    printed may still come from ``--cfg``, except the two target families.
    A key that is printed with other values only is false for this one.
    """
    text = predicate.strip()
    call = re.fullmatch(r"(not|any|all)\s*\((.*)\)", text, re.S)
    if call:
        values = [truth(part, host) for part in _split_args(call[2])]
        if call[1] == "not":
            inner = values[0] if len(values) == 1 else None
            return None if inner is None else not inner
        decides = call[1] == "any"
        if decides in values:
            return decides
        return None if None in values else not decides
    text = re.sub(r"\s*=\s*", "=", text)
    if text in host:
        return True
    if text in OFF_FEATURES or text in ("windows", "unix"):
        return False
    key, equals, _value = text.partition("=")
    if equals and any(line.startswith(key + "=") for line in host):
        return False
    return None


class Tree:
    def __init__(self, root: Path, host: set[str]):
        self.root = root
        self.host = host
        self.files: dict[str, tuple[str, list[int], list[tuple[int, int]]] | None] = {}
        self.gone: dict[str, bool] = {}

    def load(self, path: str):
        """Text, line starts, and the ranges this host does not compile."""
        if path not in self.files:
            try:
                text = (self.root / path).read_text()
            except FileNotFoundError:
                self.files[path] = None
            else:
                starts = [0] + [i + 1 for i, char in enumerate(text) if char == "\n"]
                off = [(a, b) for a, b, p in regions(text) if truth(p, self.host) is False]
                self.files[path] = (text, starts, off)
        return self.files[path]

    def _parents(self, path: str) -> tuple[list[str], str]:
        folder, _, name = path.rpartition("/")
        stem = name.removesuffix(".rs")
        if stem in ("lib", "main"):
            return [], ""
        if stem == "mod":
            folder, _, stem = folder.rpartition("/")
        beside = [f"{folder}/{root}.rs" for root in ("lib", "main", "mod")] + [f"{folder}.rs"]
        return [p for p in beside if p != path and self.load(p)], stem

    def file_gone(self, path: str) -> bool:
        """Every ``mod`` line that names this file is off, or in a file that is."""
        if path not in self.gone:
            self.gone[path] = False
            parents, stem = self._parents(path)
            live = []
            for parent in parents:
                text, _starts, off = self.load(parent)
                for line in re.finditer(rf"\bmod\s+{re.escape(stem)}\s*;", mask(text)):
                    here = any(a <= line.start() < b for a, b in off)
                    live.append(not here and not self.file_gone(parent))
            self.gone[path] = bool(live) and not any(live)
        return self.gone[path]

    def compiled(self, mutant: str) -> bool:
        path, line, col, _rest = mutant.split(":", 3)
        loaded = self.load(path)
        if loaded is None or int(line) > len(loaded[1]):
            return True
        at = loaded[1][int(line) - 1] + int(col) - 1
        return not any(a <= at < b for a, b in loaded[2]) and not self.file_gone(path)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--list", type=Path, required=True)
    parser.add_argument("--rustc-cfg", type=Path, required=True)
    parser.add_argument("--root", type=Path, default=Path("."))
    args = parser.parse_args(argv)
    host = {line.strip() for line in args.rustc_cfg.read_text().splitlines() if line.strip()}
    if not host:
        raise SystemExit("mutants_cfg: rustc printed no cfg")
    tree = Tree(args.root, host)
    mutants = [
        line for line in args.list.read_text().splitlines()
        if re.match(r"[^:]+:\d+:\d+: ", line)
    ]
    kept = [line for line in mutants if tree.compiled(line)]
    for line in kept:
        print(line)
    print(
        f"mutants_cfg: dropped {len(mutants) - len(kept)} of {len(mutants)}"
        " (not compiled on this host)",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
