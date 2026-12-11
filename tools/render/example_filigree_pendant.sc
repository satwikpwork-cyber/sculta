# Example: sculta eval -u mm --out pendant.glb example_filigree_pendant.sc
units("mm")
# Filigree pendant: scroll-filled oval with a twisted rope rim, granulation and a bail.
_oval = [(8 * cos(rad(a)), 11 * sin(rad(a))) for a in range(0, 360, 5)]
_panel = filigree(_oval, motif="scroll", size=4.2, wire=0.28, frame=0.4, rim=0.45, granules=0.7)
_bail = torus(1.6, 0.45, segs=48, rings=16) | rot(0, 90, 0) | move(0, 14.4, 0)
pendant = _panel | blend(_bail, k=0.3, res=0.05) | mat(metal="22k yellow gold")
