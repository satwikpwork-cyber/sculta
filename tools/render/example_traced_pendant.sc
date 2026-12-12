# A pendant traced from a phone photo of a pen sketch (heart_sketch.jpg).
# trace() follows the middle of every drawn stroke; wire() turns the lines into round gold wire.
units("mm")
_lines = trace("heart_sketch.jpg", size=24)
_wire = wire(_lines, r=0.45, k=0.25)
_bail = torus(1.5, 0.45, segs=48, rings=16) | rot(0, 90, 0) | move(0, 7.6, 0)
pendant = _wire | blend(_bail, k=0.3, res=0.06) | mat(metal="18k yellow gold")
