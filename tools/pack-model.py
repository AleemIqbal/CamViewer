"""Store a model's weights in half precision, at half the size: pack-model.py in.onnx out.bin
src/person.rs puts the ONNX file back together. Layout: number of weight blocks, then each block's
place in the ONNX file and its size (4 bytes each), the rest of the file's size, the rest, the weights."""
import struct, sys
import numpy as np
data = open(sys.argv[1], "rb").read()
def varint(at):
    value = shift = 0
    while True:
        b = data[at]; at += 1; value |= (b & 127) << shift; shift += 7
        if b < 128: return value, at
def fields(at, end):
    while at < end:
        key, at = varint(at)
        if key & 7 == 0: value, at = varint(at); yield key >> 3, value, at
        elif key & 7 == 2: size, at = varint(at); yield key >> 3, at, at + size; at += size
        else: at += 8 if key & 7 == 1 else 4
blocks = []
for n, a, b in fields(0, len(data)):
    if n != 7: continue                                  # the graph
    for n, a, b in fields(a, b):
        if n != 5: continue                              # a weight
        parts = {k: (x, y) for k, x, y in fields(a, b)}
        if parts.get(2, (0,))[0] == 1 and 9 in parts and parts[9][1] - parts[9][0] >= 256: blocks.append(parts[9])
rest, at, weights = b"", 0, b""
for a, b in sorted(blocks):
    rest += data[at:a]; at = b
    w = np.frombuffer(data[a:b], "<f4")
    assert np.abs(w).max() < 65000
    weights += w.astype("<f2").tobytes()
rest += data[at:]
out = struct.pack("<I", len(blocks)) + b"".join(struct.pack("<II", a, b - a) for a, b in sorted(blocks)) + struct.pack("<I", len(rest)) + rest + weights
open(sys.argv[2], "wb").write(out)
print(len(blocks), "blocks,", len(data), "->", len(out))
