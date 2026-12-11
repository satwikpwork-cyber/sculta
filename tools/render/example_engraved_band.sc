# Example: sculta eval --scene -u mm --out band.glb example_engraved_band.sc
units("mm")
_heart = "M50 85 C20 60 0 45 0 25 A25 25 0 0 1 50 15 A25 25 0 0 1 100 25 C100 45 80 60 50 85 Z"
_wave = "M0 5 C10 0 20 10 30 5 C40 0 50 10 60 5 L60 6.2 C50 11.2 40 1.2 30 6.2 C20 11.2 10 1.2 0 6.2 Z"
_inner = text3d("FOREVER", 1.4, 0.6) | move(0, 0, -0.35) | wrap(8.5, at=180, inside=true)
_hearts = [svg(_heart, 2.6, 0.5) | move(0, 0, -0.1) | wrap(9.8, at=(i - 1) * 20) for i in range(3)]
_waves = [svg(_wave, 16, 0.45) | move(0, 0, -0.35) | wrap(9.8, at=90 - 180 * i) for i in range(2)]
band = pipe(9.8, 8.5, 4, axis=y, segs=160) | cut(_inner) | add(_hearts) | cut(_waves) | mat(metal="18k yellow gold")
