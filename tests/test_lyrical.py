"""Dora 1.2 records Arrow payloads but omits custom metadata in JSONL."""

import unittest
from lyrical import verify


class Lyrical(unittest.TestCase):
    def test_requires_ordered_transitions_across_restart(self):
        def sample(state):
            return dict(id="thermal_state", data=[state])

        samples = list(map(sample, ["Cold", "Cold", "Nominal", "Hot"]))
        verify(samples)
        for bad in ([], samples[:-1], samples[::-1], [dict(samples[0], id="other"), *samples]):
            with self.assertRaises(ValueError):
                verify(bad)
