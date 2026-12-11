# Example: sculta eval --scene -u mm --out vine_ring.glb example_vine_ring.sc
units("mm")
# Organic vine ring: band, leaves and a bezel cup melt together with smooth blends.
_band = torus(9.0, 0.85, segs=96, rings=24) | rot(90, 0, 0)
def leaf(a, side, s) = sphere(1, segs=32) | scale(2.4 * s, 1.0 * s, 0.35) | rot(0, 0, side * 28) | rot(0, a, 0) | move(9.6 * sin(rad(a)), side * 0.9, 9.6 * cos(rad(a)))
_cup = cyl(2.9, 1.8, segs=64, at=(0, 0, 10.5))
_metal = blend([_band, _cup, leaf(-38, 1, 1), leaf(-52, -1, 0.85), leaf(38, -1, 1), leaf(52, 1, 0.85)], k=0.9, res=0.05)
stone = gem("oval", w=4.6, l=5.6, at=(0, 0, 11.7))
ring = _metal | cut(cutter(stone)) | mat(metal="18k rose gold")
