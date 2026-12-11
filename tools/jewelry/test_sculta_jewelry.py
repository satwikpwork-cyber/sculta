# SPDX-License-Identifier: GPL-3.0-or-later
"""Run with: python3 -m unittest discover -s tools/jewelry"""

import json
import shutil
import subprocess
import sys
import unittest
from math import cos, pi, sin
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import sculta_jewelry as sj  # noqa: E402

WASM_CLI = HERE.parent.parent / "bin" / "sculta.mjs"


def ring_mesh(r_in: float, r_out: float, width: float, segs: int = 64):
    """A band around Z as quads: outer, inner, top and bottom faces."""
    verts = []
    for r in (r_out, r_in):
        for z in (-width / 2, width / 2):
            for i in range(segs):
                a = 2 * pi * i / segs
                verts.append((r * cos(a), r * sin(a), z))

    def idx(ring, top, i):
        return ring * 2 * segs + top * segs + i % segs

    faces = []
    for i in range(segs):
        faces.append([idx(0, 0, i), idx(0, 0, i + 1), idx(0, 1, i + 1), idx(0, 1, i)])
        faces.append([idx(1, 0, i), idx(1, 1, i), idx(1, 1, i + 1), idx(1, 0, i + 1)])
        faces.append([idx(0, 1, i), idx(0, 1, i + 1), idx(1, 1, i + 1), idx(1, 1, i)])
        faces.append([idx(0, 0, i), idx(1, 0, i), idx(1, 0, i + 1), idx(0, 0, i + 1)])
    return verts, faces


class TestNames(unittest.TestCase):
    def test_gem_names(self):
        self.assertEqual(sj.parse_gem_name("gem_diamond_round_center"), ("DIAMOND", "ROUND"))
        self.assertEqual(sj.parse_gem_name("gem_cubic_zirconia_princess"), ("CUBIC_ZIRCONIA", "PRINCESS"))
        self.assertEqual(sj.parse_gem_name("gem_ruby_oval_2"), ("RUBY", "OVAL"))
        self.assertEqual(sj.parse_gem_name("gem_emerald_emerald"), ("EMERALD", "EMERALD"))
        self.assertIsNone(sj.parse_gem_name("shank"))

    def test_unknown_alloy(self):
        with self.assertRaises(SystemExit):
            sj.load_alloys(["Unobtainium"], None)
        self.assertEqual(sj.load_alloys(["platinum 950"], None), [("Platinum 950", 20.7)])


class TestGeometry(unittest.TestCase):
    def test_finger_hole(self):
        verts, faces = ring_mesh(8.66, 10.16, 2.0, segs=128)
        dia, axis = sj.finger_hole_diameter(verts, faces, None)
        self.assertEqual(axis, 2)
        self.assertAlmostEqual(dia, 17.32, delta=0.01)

    def test_components(self):
        verts, faces = ring_mesh(1, 2, 1, segs=8)
        shifted = [(x + 10, y, z) for x, y, z in verts]
        n = len(verts)
        pieces = sj.components(verts + shifted, faces + [[i + n for i in f] for f in faces])
        self.assertEqual(len(pieces), 2)


@unittest.skipUnless(WASM_CLI.is_file() and shutil.which("node"), "needs node and bin/sculta.mjs")
class TestExample(unittest.TestCase):
    def test_solitaire(self):
        out = subprocess.run(
            [sys.executable, str(HERE / "sculta_jewelry.py"), str(HERE / "examples" / "solitaire.sculta"),
             "--sculta", str(WASM_CLI), "--alloy", "Yellow Gold 18K", "--json"],
            capture_output=True, text=True, check=True,
        )
        r = json.loads(out.stdout)
        self.assertEqual(r["diamond_count"], 3)
        center = r["stones"][0]
        self.assertEqual(center["size_mm"], [6.5, 6.5, 3.9])
        self.assertAlmostEqual(center["ct_each"], 0.994, places=3)
        self.assertEqual(r["ring_size"]["US"], 7)
        self.assertEqual(sorted(r["metal"]["parts"]), ["head", "shank"])
        self.assertGreater(r["metal"]["weight_g"]["Yellow Gold 18K"], 0)


if __name__ == "__main__":
    unittest.main()
