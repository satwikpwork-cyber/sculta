# Example: sculta eval -u mm --out band.glb example_draped_band.sc
units("mm")
# A domed (bombe) band, wider than it is round, with the traced heart sketch engraved on its side
# and set with a filigree scroll on each shoulder. drape() lands the art on the real curved
# surface, so the grooves keep an even depth and the wires sit flush.
_band = torus(10.4, 1.9, segs=96, rings=48) | rot(90, 0, 0) | scale(1, 1.35, 1)
_lines = trace("heart_sketch.jpg", size=4.4, rot=90)
_groove = wire(drape(_lines, _band, axis="y", angle=90), r=0.11)
_left = drape(scroll(3.2, 1.4, rot=90), _band, axis="y", angle=56)
_right = drape(scroll(3.2, 1.4, rot=90), _band, axis="y", angle=124)
_scrolls = wire([_left, _right], r=0.22, res=0.05)
band = _band | cut(_groove) | add(_scrolls) | mat(metal="18k rose gold")
