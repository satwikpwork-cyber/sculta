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
