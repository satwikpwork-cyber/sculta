# JewelCraft reference geometry

Sculta's jewelry settings (`cutter`, `prongs`, `microprongs`, `auto_prongs`) are ports of the
[JewelCraft](https://github.com/mrachinskiy/jewelcraft) Blender add-on. These scripts run the real
add-on headless and dump what it builds, so `crates/sculta-core/tests/jewel_settings_ref.rs` can
check the port against it.

```bash
python3.11 -m venv /tmp/bpyenv && /tmp/bpyenv/bin/pip install bpy==5.0.1   # Blender as a Python module
cp -r <jewelcraft>/source ~/.config/blender/5.0/extensions/user_default/jewelcraft  # with git-lfs assets pulled
mkdir -p /tmp/jcref/out && cp tools/jewelcraft_ref/setup_jc.py /tmp/jcref/
/tmp/bpyenv/bin/python tools/jewelcraft_ref/gen_ref.py    # cutters (17 cuts x 5 variants) and prongs
/tmp/bpyenv/bin/python tools/jewelcraft_ref/gen_ref2.py   # side microprongs and auto prongs
python3 tools/jewelcraft_ref/summarize.py /tmp/jcref/out   # writes the test fixture
```

`gen_ref2.py` sets the scene to millimetres (`scale_length = 0.001`), as JewelCraft expects.

Layout (Phase 3) references, checked by `crates/sculta-core/tests/jewel_distribute_ref.rs`:

```bash
/tmp/bpyenv/bin/python tools/jewelcraft_ref/gen_ref3.py   # Distribute on Curve -> /tmp/jcref/out/ref3.json
/tmp/bpyenv/bin/python tools/jewelcraft_ref/gen_ref4.py   # microprongs on a path + channel -> ref4.json
```

The fixtures in `tests/data/jewelcraft_distribute_ref.json` and
`jewelcraft_microprong_path_ref.json` keep each gem's origin and axes, and each cutter's centroid,
volume and (for the channel) bounding box. JewelCraft trims its channel from the curve spline's
first point, which on its size curve is a quarter turn from where Follow Path starts; the open
ring case therefore skips the channel check (Sculta runs the channel under the gems).

Spacing relax and instance on faces, checked by the same test file:

```bash
/tmp/bpyenv/bin/python tools/jewelcraft_ref/gen_ref5.py   # Instance Face frames -> ref5.json
/tmp/bpyenv/bin/python tools/jewelcraft_ref/gen_ref6.py   # lib/spacing.py stepped 3000 times -> ref6.json
```
