# Jewelry report for Sculta models

`sculta_jewelry.py` measures a Sculta ring or pendant the way JewelCraft's design report does in Blender: stone count, carats per stone and in total, metal weight per alloy, and ring size. It runs `sculta eval` and does the rest in plain Python, with no Blender and no extra packages.

```bash
python3 tools/jewelry/sculta_jewelry.py tools/jewelry/examples/solitaire.sculta --alloy "Yellow Gold 18K"
```

```text
Stones
    1 x Diamond Round 6.5 x 6.5 x 3.9 mm  0.994 ct each  0.994 ct
    2 x Diamond Round 1.5 x 1.5 x 0.9 mm  0.012 ct each  0.024 ct
  Total: 3 stones, 1.018 ct (diamonds: 3, 1.018 ct)

Metal  208.77 mm3  (head, shank)
  Yellow Gold 18K      3.24 g

Ring size  (shank, across z)
  Diameter 17.32 mm, circumference 54.41 mm
  US 7, UK N 1/2, CH 14.41, JP 14, HK 15
```

Add `--json` for a machine-readable report.

## Naming parts

| Part name | Meaning |
|---|---|
| `gem_<stone>_<cut>[_label]` | A stone, e.g. `gem_diamond_round_center`, `gem_ruby_oval_left`, `gem_cubic_zirconia_princess`. Several identical stones placed with `add(..., at=[...])` in one part each count as one stone. |
| `shank*` | The band. Its finger hole, cut across the band's width, gives the ring size. Use `--ring-part NAME` for another part and `--ring-axis x\|y\|z` if the finger axis isn't the band's thinnest direction. |
| `ref_*` | Reference geometry. It isn't weighed. |
| `_*` | Sculta's own temporary parts. They never reach the report. |
| anything else | Metal. Its volume is weighed with each alloy. |

Stones and cuts are JewelCraft's: diamond, ruby, sapphire, emerald, cubic_zirconia, and so on; round, oval, princess, cushion, pear, marquise, emerald, baguette, and so on (see `jewelcraft/gemlib.py`).

## Options

- `--alloy NAME` (repeatable) weighs with these alloys only. Default: the whole `Precious` list. Names come from `jewelcraft/weighting/*.json`.
- `--density G_CM3` weighs with a custom density instead.
- `--unit mm` sets the unit when the script has no `units("mm")`. Model in millimetres.
- `--sculta PATH` picks the binary. Otherwise it uses `SCULTA_BIN`, `sculta` on `PATH`, `target/release/sculta`, then `node bin/sculta.mjs`.

## How it measures, and its limits

- **Carats** use JewelCraft's `ct_calc()`: a cone, pyramid or prism volume from the stone's length, width and depth, a correction factor for the cut, and the stone's density. Each stone's size is its bounding box, so stones must be axis-aligned (any 90° turn is fine). A stone tilted at another angle reads larger than it is.
- **Metal weight** is the sum of the metal parts' volumes times the alloy density. Parts that overlap are counted twice, as in JewelCraft, so join them with `add()` or keep them touching.
- **Ring size** is the inner diameter of the finger hole, averaged over its two directions, converted with JewelCraft's `ringsizelib`.

## Where the code comes from

`jewelcraft/` holds the Blender-free parts of [JewelCraft](https://github.com/mrachinskiy/jewelcraft) (GPL-3.0-or-later, by Mikhail Rachinskiy): `gemlib.py` and `ringsizelib.py` unchanged, the pure conversions from `unit.py`, and the alloy lists. See `jewelcraft/__init__.py` for the commit.

Tests: `python3 -m unittest discover -s tools/jewelry`
