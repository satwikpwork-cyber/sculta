# Example: sculta eval -u mm --out ring.glb example_tendril_ring.sc
units("mm")
# A flat-edged band with a crisp bezel, and tapered wire tendrils curling over the shoulders.
# The blend rounds only where the tendrils meet the metal: the band's edges and the bezel rim
# stay sharp, and each tendril thins from 0.45 mm to a 0.18 mm tip.
_band = pipe(9.9, 8.5, 3.6, axis=y, segs=128)
_bezel = pipe(3.2, 2.7, 2.2, segs=96, at=(0, 0, 10.9))
def tendril(side) = drape(scroll(2.8, 1.5, rot=90), _band, axis="y", angle=side * 34)
_t1 = wire(tendril(1), r=0.45, r_end=0.18)
_t2 = wire(tendril(-1), r=0.45, r_end=0.18)
_metal = _band | blend([_bezel, _t1, _t2], k=0.35, res=0.09)
stone = gem("round", size=5.4, at=(0, 0, 11.6))
ring = _metal | cut(cutter(stone)) | mat(metal="18k yellow gold")
