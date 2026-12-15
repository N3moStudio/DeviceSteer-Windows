"""Exercise the decoder ABI with synthetic HEVC keyframes and dependent frames.
Needs the Linux build from build-hevc.sh linux and the ffmpeg CLI with libx265.
"""
import ctypes as c
import re
import subprocess
import sys
import zlib
from pathlib import Path

lib = c.CDLL(str(Path(sys.argv[1]).resolve()))
ptr, integer = c.c_void_p, c.c_int
lib.ds_open.argtypes = [integer]
lib.ds_open.restype = ptr
lib.ds_close.argtypes = [ptr]
lib.ds_close.restype = None
lib.ds_send.argtypes = [ptr, ptr, integer]
lib.ds_send.restype = integer
lib.ds_render.argtypes = [ptr, integer, integer, integer, integer, ptr, integer, c.c_size_t]
lib.ds_render.restype = integer
lib.ds_flush.argtypes = [ptr]
lib.ds_flush.restype = None
lib.ds_dimensions.argtypes = [ptr, c.POINTER(integer), c.POINTER(integer)]
lib.ds_dimensions.restype = None

for fmt,w,h in [('yuv420p',1328,2880),('yuv420p10le',1328,2880),('yuv420p',480,800)]:
    # Access unit delimiters provide the same framing as DeviceSteer's RTP assembler.
    stream = subprocess.check_output(['ffmpeg','-nostdin','-loglevel','error','-f','lavfi',
        '-i',f'testsrc2=size={w}x{h}:rate=30','-frames:v','10','-pix_fmt',fmt,
        '-c:v','libx265','-tune','zerolatency','-preset','ultrafast','-x265-params',
        'log-level=error:aud=1:pools=none:frame-threads=1:keyint=60:repeat-headers=1',
        '-f','hevc','-'])
    units = re.split(b'\x00\x00\x00?\x01\x46\x01.',stream,flags=re.DOTALL)
    assert len(units)==11,len(units)
    ctx = lib.ds_open(0)
    assert ctx
    try:
        for out_w,out_h in [(448,960),(w-8,h-12)]:
            lib.ds_flush(ctx)
            size = out_w*out_h*4 + 64
            buf = c.create_string_buffer(size+64)
            hashes = set()
            for unit in units[1:]:
                assert lib.ds_send(ctx,unit,len(unit))==1
                width, height = integer(), integer()
                lib.ds_dimensions(ctx,c.byref(width),c.byref(height))
                assert (width.value,height.value) == (w,h)
                args = [ctx,w-8,h-12,out_w,out_h,buf,out_w*4]
                assert lib.ds_render(*args,size-1)<0
                assert lib.ds_render(*args,size)==0
                assert buf[size:] == bytes(64)
                assert buf[3:out_w*out_h*4:4].count(255) > out_w*out_h*0.98
                hashes.add(zlib.crc32(buf[:size]))
            assert len(hashes)==10
            print(fmt,w,h,'->',out_w,out_h,'10 distinct frames, flush, guard and size checks passed')
    finally:
        lib.ds_close(ctx)
