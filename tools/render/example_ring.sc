# Example for render_jewelry.py: sculta eval --scene -u mm --out ring.glb example_ring.sc
units("mm")
band = torus(9.0, 1.0, segs=96, rings=24) | rot(90, 0, 0) | mat(metal="18k yellow gold")
stone = gem("round", 6.5, at=(0, 0, 11.4))
head = prongs(stone, n=6) | mat(metal="18k yellow gold")
side = gem("round", 2.0, stone="ruby", at=[(3.6, 0, 10.4), (-3.6, 0, 10.4)])
