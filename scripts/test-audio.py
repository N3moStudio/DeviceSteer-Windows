"""Test AAC-ELD decoding and AAC-LC recording with the Linux DLL build and ffmpeg CLI."""
import ctypes as c
import math
from pathlib import Path
import subprocess
import sys


def access_unit(active):
    # One scale-factor band with optional perceptual noise substitution (AAC
    # codebook 13), zero energy in the opposite channel, no M/S stereo or TNS.
    bits = "00000100"
    for channel in ("left", "right"):
        bits += "10100000"  # global gain
        if active == channel:
            bits += "1101" + "00001" + "100000000"
        else:
            bits += "0000" + "00001"
        bits += "0"
    bits += "0" * (-len(bits) % 8)
    return int(bits, 2).to_bytes(len(bits) // 8, "big")


lib = c.CDLL(str(Path(sys.argv[1]).resolve()))
lib.ds_audio_open.argtypes = []
lib.ds_audio_open.restype = c.c_void_p
lib.ds_audio_close.argtypes = [c.c_void_p]
lib.ds_audio_close.restype = None
decode = lib.ds_audio_decode
decode.argtypes = [c.c_void_p, c.c_void_p, c.c_int, c.c_void_p, c.c_size_t]
decode.restype = c.c_int

n = 480 * 2
size = n * c.sizeof(c.c_int16)
pcm = (c.c_int16 * (n + 32))()
for active in ("left", "right", "neither"):
    data = access_unit(active)
    ctx = lib.ds_audio_open()
    assert ctx
    try:
        c.memset(pcm, 0x55, c.sizeof(pcm))
        assert decode(ctx, data, len(data), pcm, size - 1) < 0
        assert decode(ctx, None, 0, pcm, size) < 0
        assert decode(ctx, bytes(8193), 8193, pcm, size) < 0
        assert all(v == 0x5555 for v in pcm)
        for _ in range(12):
            assert decode(ctx, data, len(data), pcm, size) == size
            assert any(pcm[:n:2]) == (active == "left")
            assert any(pcm[1:n:2]) == (active == "right")
        # Drain the previous sound before bypassing the decoder during silence.
        for _ in range(4):
            assert decode(ctx, bytes(4), 4, pcm, size) == size
        assert not any(pcm[:n])
        quiet = access_unit("neither")
        assert decode(ctx, quiet, len(quiet), pcm, size) == size
        assert not any(pcm[:n])
        assert all(v == 0x5555 for v in pcm[n:])
        print(f"AAC-ELD, active channel {active}, 480 stereo samples and guards OK")
    finally:
        lib.ds_audio_close(ctx)


lib.ds_aac_open.argtypes = []
lib.ds_aac_open.restype = c.c_void_p
lib.ds_aac_close.argtypes = [c.c_void_p]
lib.ds_aac_close.restype = None
encode = lib.ds_aac_encode
encode.argtypes = [c.c_void_p, c.c_void_p, c.c_size_t, c.c_void_p, c.c_size_t]
encode.restype = c.c_int
block = (c.c_int16 * 2048)()
block_bytes = c.sizeof(block)
capacity = 2048
packet = (c.c_uint8 * (capacity + 32))()


def record(blocks):
    ctx = lib.ds_aac_open()
    assert ctx
    packets = []
    original = []
    try:
        c.memset(packet, 0x55, c.sizeof(packet))
        assert encode(ctx, block, block_bytes - 1, packet, capacity) < 0
        assert encode(ctx, block, block_bytes, None, capacity) < 0
        assert encode(ctx, None, block_bytes, packet, capacity) < 0
        assert all(v == 0x55 for v in packet)
        for index in range(blocks):
            for i in range(1024):
                phase = math.tau * (index * 1024 + i) / 48000
                block[2*i] = int(15000 * math.sin(440 * phase))
                block[2*i+1] = int(12000 * math.sin(775 * phase))
            original.extend(block)
            size = encode(ctx, block, block_bytes, packet, capacity)
            assert 0 <= size <= capacity
            if size:
                packets.append(bytes(packet[:size]))
        # Short clips may not have produced even a single packet yet.
        for _ in range(blocks + 1):
            size = encode(ctx, None, 0, packet, capacity)
            assert 0 <= size <= capacity
            if not size:
                break
            packets.append(bytes(packet[:size]))
        assert len(packets) == blocks, "Missing tail or extra priming packet"
        assert encode(ctx, None, 0, packet, capacity) == 0
        assert encode(ctx, block, block_bytes, packet, capacity) < 0
        assert all(v == 0x55 for v in packet[capacity:])
        return original, packets
    finally:
        lib.ds_aac_close(ctx)


def adts(unit):
    # Only the CLI test needs ADTS framing. MP4 stores raw access units with
    # AudioSpecificConfig 0x1190 (LC, frequency index 3, channel config 2).
    length = len(unit) + 7
    return bytes([0xff, 0xf1, 0x4c, 0x80 | (length >> 11), (length >> 3) & 255,
                  ((length & 7) << 5) | 31, 0xfc]) + unit


for blocks in (0, 1, 2):
    record(blocks)
# The first packet after priming must respect even a one-byte output buffer.
ctx = lib.ds_aac_open()
assert ctx
try:
    c.memset(packet, 0x55, c.sizeof(packet))
    assert encode(ctx, block, block_bytes, packet, 1) == 0
    assert encode(ctx, None, 0, packet, 1) < 0
    assert all(v == 0x55 for v in packet)
finally:
    lib.ds_aac_close(ctx)

original, packets = record(48)
decoded = subprocess.check_output(
    ["ffmpeg", "-nostdin", "-v", "error", "-xerror", "-f", "aac", "-i", "pipe:0",
     "-f", "s16le", "pipe:1"],
    input=b"".join(map(adts, packets)))
assert len(decoded) == len(original) * 2
stereo = (c.c_int16 * len(original)).from_buffer_copy(decoded)
for channel in (0, 1):
    # In-phase comparison catches priming delay, clipping and channel swaps.
    x, y = original[channel::2], stereo[channel::2]
    error = sum((a - b)**2 for a, b in zip(x, y)) / sum(a*a for a in x)
    assert error < 0.1, (channel, error)
print("AAC-LC 48 kHz stereo, delay, drain, bounds and decoded waveform OK")
