"""Render the included Concat HTML scenes to importable alpha MOV clips."""
import argparse
import pathlib
import shutil
import subprocess
import tempfile

from playwright.sync_api import sync_playwright


def render(output, channel, width, height, fps, duration):
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise RuntimeError("Install ffmpeg and add it to PATH")
    output.mkdir(parents=True, exist_ok=True)
    scenes = pathlib.Path(__file__).resolve().parents[1] / "assets" / "motion"
    with sync_playwright() as api:
        browser = api.chromium.launch(channel=channel)
        for scene in sorted(scenes.glob("*.html")):
            target = output / (scene.stem + ".mov")
            if target.exists():
                raise FileExistsError(target)
            page = browser.new_page(viewport=dict(width=width, height=height))
            page.goto(scene.as_uri())
            with tempfile.TemporaryDirectory(dir=output) as tmp:
                frames = pathlib.Path(tmp)
                for i in range(fps * duration):
                    page.evaluate("([t,d])=>window.renderAt(t,d)", [i / fps, duration])
                    page.screenshot(path=frames / f"{i:04}.png", omit_background=True)
                subprocess.run([ffmpeg, "-v", "error", "-framerate", str(fps), "-i",
                                frames / "%04d.png", "-c:v", "prores_ks", "-profile:v", "4444",
                                "-pix_fmt", "yuva444p10le", frames / "clip.mov"], check=True)
                (frames / "clip.mov").rename(target)
            page.close()
            print(target)
        browser.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=pathlib.Path)
    parser.add_argument("--channel", choices=["chrome", "msedge", "chromium"], default="chrome")
    parser.add_argument("--width", type=int, default=720)
    parser.add_argument("--height", type=int, default=1280)
    parser.add_argument("--fps", type=int, default=30)
    parser.add_argument("--duration", type=int, default=3)
    render(**vars(parser.parse_args()))
