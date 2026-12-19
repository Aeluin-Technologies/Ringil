"""Contract checks for source-mapped metrics."""

import unittest
from quality import functions, line_counts


class Metrics(unittest.TestCase):
    def test_decisions_and_unmapped_functions(self):
        src = b"""fn decide(a: bool, b: bool) {
    if a && b { work(); }
}
fn missing() {}
"""
        first, missing = functions(src, {1: 1, 2: 0})
        self.assertEqual(first["complexity"], 3)
        self.assertEqual(first["crap"], 4.125)
        self.assertIsNone(missing["crap"])
        self.assertEqual(functions(src, {1: 0})[0]["crap"], 12)

    def test_repeated_coverage_records_and_branching(self):
        counts = line_counts("SF:lib.rs\nDA:1,0\nend_of_record\nSF:lib.rs\nDA:1,2\n")
        self.assertEqual(counts["lib.rs"][1], 2)
        src = b"fn choose(i: u8) { match i { 1 => x(), 2 => y(), _ => z() } }"
        self.assertEqual(functions(src, {1: 1})[0]["complexity"], 3)

    def test_let_else_counts_the_early_return(self):
        src = b"fn choose(i: Option<u8>) { let Some(k) = i else { return }; emit(k); }"
        self.assertEqual(functions(src, {1: 1})[0]["complexity"], 2)
