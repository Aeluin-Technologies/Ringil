"""Measure Rust decision complexity and CRAP from a single LLVM LCOV run."""

import json
from pathlib import Path
import sys

from tree_sitter import Language, Parser
import tree_sitter_rust

PARSER = Parser(Language(tree_sitter_rust.language()))


def line_counts(lcov):
    files = {}
    for record in lcov.splitlines():
        if record.startswith("SF:"):
            counts = files.setdefault(record[3:], {})
        elif record.startswith("DA:"):
            line, hits, *_ = record[3:].split(",")
            number = int(line)
            counts[number] = counts.get(number, 0) + int(hits)
    return files


def walk(node):
    yield node
    for child in node.named_children:
        yield from walk(child)


def decisions(node):
    if node.type == "let_declaration":
        return int(node.child_by_field_name("alternative") is not None)
    if node.type == "match_block":
        return max(0, sum(c.type == "match_arm" for c in node.named_children) - 1)
    if node.type == "binary_expression":
        return int(node.child_by_field_name("operator").text in (b"&&", b"||"))
    return int(node.type in {"if_expression", "while_expression", "for_expression",
                             "try_expression", "match_condition"})


def functions(source, lines):
    tree = PARSER.parse(source)
    if tree.root_node.has_error:
        raise ValueError("Invalid Rust source")
    rows = []
    for node in walk(tree.root_node):
        if node.type != "function_item":
            continue
        start = node.start_point.row + 1
        end = node.end_point.row + 1
        complexity = 1 + sum(map(decisions, walk(node.child_by_field_name("body"))))
        points = [lines[i] for i in range(start, end + 1) if i in lines]
        coverage = sum(n > 0 for n in points) / len(points) if points else None
        score = None if coverage is None else complexity + complexity**2 * (1 - coverage)**3
        rows.append(dict(name=node.child_by_field_name("name").text.decode(), line=start,
                         complexity=complexity, coverage=coverage, crap=score))
    return rows


def main(lcov):
    hits = {Path(path).resolve(): data for path, data in line_counts(lcov).items()}
    rows = []
    for path in sorted(Path("crates").glob("*/src/**/*.rs")):
        for row in functions(path.read_bytes(), hits.get(path.resolve(), {})):
            rows.append(dict(path=str(path), **row))
    if not rows or not hits:
        raise ValueError("Missing coverage evidence")
    json.dump(rows, sys.stdout, indent=2)
    missing = sum(r["crap"] is None for r in rows)
    high = [r for r in rows if r["crap"] is not None and r["crap"] > 30]
    print(f"{len(rows)} functions, {missing} unmapped, {len(high)} above 30", file=sys.stderr)
    for row in high:
        print(f'{row["path"]}:{row["line"]} {row["name"]} CC={row["complexity"]} CRAP={row["crap"]:.2f}',
              file=sys.stderr)
    return int(bool(missing or high))


if __name__ == "__main__":
    if len(sys.argv) != 1:
        sys.exit("usage: quality.py < coverage.info > coverage.json")
    sys.exit(main(sys.stdin.read()))
