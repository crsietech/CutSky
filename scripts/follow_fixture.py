"""Create a synthetic motion fixture. Run with a new output directory."""
import pathlib
import subprocess
import sys

folder = pathlib.Path(sys.argv[1])
folder.mkdir(exist_ok=True,parents=True)
cmd = ["ffmpeg", "-v", "error", "-n", "-f", "rawvideo", "-pix_fmt", "rgb24",
       "-s", "320x180", "-r", "24", "-i", "-", "-pix_fmt", "yuv420p",
       "-c:v", "libx264", folder / "move.mp4"]
with subprocess.Popen(cmd, stdin=subprocess.PIPE) as encoder:
    for i in range(24):
        frame = bytearray([35]) * (320 * 180 * 3)
        x = 136 + i * 2
        for left, top, size, rgb in [
            (x - 16, 74, 32, [255,20,10]),
            (x - 3, 87, 6, [253,120,95]),
            (228 - i, 29, 22, [20,255,25]),
        ]:
            for y in range(top,top + size):
                start = 3 * (320*y + left)
                frame[start:start+3*size] = bytes(rgb)*size
        encoder.stdin.write(frame)
if encoder.returncode:
    sys.exit(encoder.returncode)
