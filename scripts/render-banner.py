#!/usr/bin/env python3
"""Draw the README animation entirely from type, paths and synthetic data.

    python3 scripts/render-banner.py

Requires Pillow for rendering, with Menlo and Avenir Next or DejaVu fonts.
The scenes simplify the terminal layout so the actions remain readable at
README width. They never read work directories, log files or host inventories.
"""
import argparse
import math
from functools import lru_cache
from pathlib import Path

from PIL import Image, ImageChops, ImageColor, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
WIDTH, HEIGHT = 1536, 448
WINDOW = (547, 34, 1481, 414)
AREA = (WINDOW[0] + 2, WINDOW[1] + 63, WINDOW[2] - 2, WINDOW[3] - 14)
PANEL = "#0d1926"
TOP = "#192b3b"
INK = "#e9f3fb"
MUTED = "#a9c1d1"
FAINT = "#486578"
MINT = "#71d9d0"
VIOLET = "#c5b6ee"
WARM = "#f1cc88"
GREEN = "#95ddb1"
DARK = "#0b2332"
ACTIVE = "#88d7dc"
SECTIONS = ("Files", "Jobs", "Logs", "Hosts")
COMMANDS = ("tersh ./survey", "tersh ./survey", "tersh ./survey/build.log", "tersh --c")


def rgb(color):
    return ImageColor.getrgb(color) if isinstance(color, str) else color


def mix(a, b, t):
    t = max(0, min(1, t))
    return tuple(round(x + (y - x) * t) for x, y in zip(rgb(a), rgb(b)))


def ease(t):
    return t * t * (3 - 2 * t)


@lru_cache(None)
def font(size, style):
    mono = style.startswith("mono")
    bold = style.endswith("bold")
    family = "Menlo" if mono else "Avenir Next"
    system = Path("/System/Library/Fonts") / (family + ".ttc")
    if system.is_file():
        index = int(bold) if mono else (0 if bold else 5)
        return ImageFont.truetype(str(system), size, index=index)
    face = "DejaVuSans" + ("Mono" if mono else "") + ("-Bold" if bold else "")
    return ImageFont.truetype(face + ".ttf", size)


def label(draw, x, y, text, color=INK, size=24, style="mono", right=False):
    face = font(size, style)
    draw.text((x, y), text, font=face, fill=color, anchor="rs" if right else "ls")
    return x + round(face.getlength(text))


def emblem(size):
    """Recreate the folder prompt geometry of docs/brand/tersh-mark.svg."""
    image = Image.new("RGBA", (512, 512))
    d = ImageDraw.Draw(image)
    d.rounded_rectangle((16, 16, 496, 496), 104, fill="#101c29")
    points = [(51, 91)]
    for cx, cy, start, stop in [(68, 72, 180, 270), (188, 95, 270, 360),
                                (188, 185, 0, 90), (68, 185, 90, 180)]:
        points.extend((cx + 17 * math.cos(math.radians(i)),
                       cy + 17 * math.sin(math.radians(i))) for i in range(start, stop+1, 3))
        if cx == 68 and cy == 72:
            points.extend([(107, 55), (130, 78)])
    points.append((51, 91))
    d.line([(round(2*x), round(2*y)) for x, y in points], MINT, 20, joint="curve")
    d.line((104, 210, 406, 210), "#315466", 14)
    for path, color in [([(79, 129), (104, 152), (79, 175)], MINT),
                        ([(129, 175), (163, 175)], VIOLET)]:
        d.line([(2*x, 2*y) for x, y in path], color, 24, joint="curve")
        for x, y in path:
            d.ellipse((2*x-12, 2*y-12, 2*x+12, 2*y+12), color)
    return image.resize((size, size), Image.Resampling.LANCZOS)


@lru_cache(None)
def backdrop():
    # Closely spaced contour lines frame the wordmark without animating
    # the entire background on every tick.
    scale = 2
    image = Image.new("RGB", (WIDTH*scale, HEIGHT*scale), "#081420")
    d = ImageDraw.Draw(image)
    for x in range(14, WIDTH, 26):
        for y in range(12, HEIGHT, 26):
            d.ellipse((x*2, y*2, x*2+2, y*2+2), fill="#24404c")
    for n in range(32):
        line = []
        for x in range(-4, WIDTH+6, 4):
            y = (436 + 6*n + 43*math.sin(.010*x-.095*n)
                 - 370/(1+math.exp(-(x-548+.8*n)/57))
                 - 173/(1+math.exp(-(x-1340+.83*n)/110)))
            line.append((2*x, round(2*y)))
        d.line(line, mix("#194554", "#393955", n/31), width=2)
    for n in range(22):
        pts = [(2*x, round(2*(15+7*n - .38*x + .0004*x*x
                   - 72*math.sin(.006*x+.062*n)))) for x in range(-10, 810, 4)]
        d.line(pts, mix("#162c40", "#112738", n/22), 2)
    x, y, r, b = (v*2 for v in WINDOW)
    d.rounded_rectangle((x-5, y+8, r+6, b+20), 40, "#07111b")
    d.rounded_rectangle((x, y, r, b), 36, TOP, "#446071", 3)
    d.rounded_rectangle((x+3, y+125, r-3, b-3), 32, PANEL)
    d.rectangle((x+3, y+125, r-3, b-36), PANEL)
    d.line((x+3, y+123, r-3, y+123), "#334959", width=2)
    for i, color in enumerate(("#7390a6", VIOLET, MINT)):
        cx, cy = x+66+i*43, y+62
        d.ellipse((cx-13, cy-13, cx+13, cy+13), color)
    image = image.resize((WIDTH, HEIGHT), Image.Resampling.LANCZOS)
    d = ImageDraw.Draw(image)
    mark = emblem(129)
    image.paste(mark, (53, 61), mark)
    size = 113
    while font(size, "sans-bold").getlength("Tersh") > 310:
        size -= 1
    label(d, 198, 167, "Tersh", INK, size, "sans-bold")
    label(d, 68, 242, "Files and servers", INK, 43, "sans")
    label(d, 68, 294, "in one terminal.", MINT, 43, "sans")
    return image


@lru_cache(4)
def chrome(scene, transition=0, show_jobs=False):
    image = backdrop().copy()
    d = ImageDraw.Draw(image)
    x, y, right, _ = WINDOW
    label(d, x+114, y+39, "$", MINT, 25, "mono-bold")
    following = (scene + 1) % len(SECTIONS)
    old, new = COMMANDS[scene], COMMANDS[following]
    # Mimic a shell editing only the argument that changed.
    cursor = 0
    while cursor < min(len(old), len(new)) and old[cursor] == new[cursor]:
        cursor += 1
    edits = len(old) + len(new) - 2*cursor
    entered = round(transition * edits)
    command = (old[:len(old)-entered] if entered <= len(old)-cursor
               else new[:2*cursor+entered-len(old)])
    pos = label(d, x+143, y+39, command, INK, 25, "mono-bold")
    if edits and .05 < transition < .95:
        d.rectangle((pos+3, y+20, pos+14, y+41), VIOLET)
    for i, name in enumerate(SECTIONS):
        px = 70 + 110*i
        weight = 1-transition if scene == i else transition if following == i else 0
        label(d, px, 368, name, mix("#90a8ba", MINT, weight), 26, "sans-bold")
        d.rounded_rectangle((px, 383, px+87, 387), 2, "#2a4659")
    pos = 70 + round((scene+transition)*110)
    for start in (pos, pos-440):
        lo, hi = max(70, start), min(487, start+87)
        if lo < hi:
            d.rounded_rectangle((lo, 383, hi, 387), 2, MINT)
    n = scene if transition < .5 else following
    # Show the key that opens each view after launching its command.
    # Before a copy starts the preflight screen only allows cancellation.
    if n in (2, 3) or (n == 1 and scene == 1 and (show_jobs or transition)):
        key, hint = {1: ("J", "jobs"), 2: ("L", "follow"), 3: ("2", "trends")}[n]
        opacity = max(0, 1-4*min(transition, 1-transition))
        accent = mix(TOP, VIOLET, opacity)
        d.rounded_rectangle((right-272, y+14, right-237, y+48), 5,
                            outline=accent, width=2)
        label(d, right-261, y+39, key, accent, 21, "mono-bold")
        label(d, right-223, y+39, hint, mix(TOP, INK, opacity), 21)
    label(d, right-29, y+39, f"0{n+1} / 04", MUTED, 21, "mono", right=True)
    return image


def title(d, x, right, left, tag):
    end = label(d, x, 40, left, MINT, 26, "mono-bold")
    width = font(23, "mono").getlength(tag)
    d.line((end+15, 31, right-width-15, 31), FAINT, 2)
    label(d, right, 40, tag, MUTED, 23, right=True)


def shortcuts(d, entries):
    x = 29
    d.line((29, 246, 900, 246), "#314958", 2)
    for key, action in entries:
        x = label(d, x, 285, key, MINT, 23, "mono-bold")
        x = label(d, x+13, 285, action, MUTED, 23) + 43
    assert x < 950, entries


def files(d, step):
    # Count real demo rows: "c" also matches the archive directory.
    names = ["archive/", "build.log"] + [f"north-{n:02}.csv" for n in range(1, 97)]
    names.append("stations.json")
    query = "csv"[:step]
    matches = [name for name in names if query in name]
    pos = matches.index("north-01.csv")+1
    title(d, 29, 375, "Files", f"{pos}/{len(matches)}")
    title(d, 427, 898, "Preview", "CSV")
    d.line((401, 19, 401, 224), "#304b5c", 2)
    items = (([""] if step else []) + matches)[:5]
    if step:
        caption = "Filter " if step < 4 else "filter: "
        digit = label(d, 29, 81, caption, VIOLET, 24, "mono-bold")
        end = label(d, digit, 81, query, INK, 24)
        if step < 4:
            d.rectangle((end+3, 61, end+14, 85), VIOLET)
        if step == 5:
            label(d, 375, 81, "96 marked", MINT, 20, "mono-bold", right=True)
    for i, item in enumerate(items):
        if not item:
            continue
        y = 81+i*35
        selected = item == "north-01.csv"
        if selected:
            d.rectangle((28, y-26, 375, y+7), ACTIVE)
        prefix = ">" if selected else " "
        mark = "* " if step == 5 else " "
        label(d, 32, y, prefix+mark+item, DARK if selected else MINT if item.endswith("/") else INK,
              24, "mono-bold" if selected else "mono")
    for i, values in enumerate([("Time", "Site", "Wind"), ("06:00", "Ridge", "6.2"),
                                ("07:00", "Ridge", "7.1"), ("08:00", "Ridge", "4.8"),
                                ("09:00", "Ridge", "3.7")]):
        for j, value in enumerate(values):
            color = VIOLET if not i else (MINT, INK, INK)[j]
            label(d, (427, 607, 889)[j], 81+i*35, value, color, 24,
                  "mono" if i else "mono-bold", right=j == 2)
    for col in (566, 755):
        d.line((col, 62, col, 223), FAINT, 2)
    if not step:
        shortcuts(d, [("/", "filter"), ("Space", "mark"), ("f", "structured")])
    elif step < 4:
        shortcuts(d, [("Enter", "apply"), ("Esc", "cancel"), ("Backspace", "erase")])
    elif step == 4:
        shortcuts(d, [("a", "select all"), ("Space", "mark"), ("c", "copy to")])
    else:
        shortcuts(d, [("c", "copy to"), ("yy", "copy"), ("Esc", "clear marks")])


def jobs(d, step):
    if step == 0:
        title(d, 29, 898, "Checking destination", "Copy")
        label(d, 29, 97, "0 / 96 checked", INK, 29, "mono-bold")
        label(d, 29, 149, "To  .../survey/archive", WARM, 25)
        label(d, 29, 202, "No files changed yet", MUTED, 24)
        shortcuts(d, [("Esc", "cancel")])
    elif step < 96:
        title(d, 29, 898, "File jobs", "Copy")
        label(d, 29, 91, f"Copy running  {step}/96", MINT, 27, "mono-bold")
        label(d, 29, 135, f"Copied  {step*4} MiB", INK, 24)
        label(d, 29, 176, f"Current: .../survey/north-{step+1:02}.csv", WARM, 24)
        label(d, 29, 217, "Cancelling keeps completed items.", MUTED, 22)
        shortcuts(d, [("Ctrl+X", "cancel"), ("Esc", "back")])
    else:
        title(d, 29, 898, "File jobs", "#1 Copy")
        label(d, 29, 92, "96 done / 0 failed / 0 skipped", GREEN, 26, "mono-bold")
        label(d, 29, 136, "Copied 384 MiB", INK, 24)
        label(d, 29, 177, "Destination: .../survey/archive", WARM, 24)
        label(d, 29, 218, "Succeeded  .../survey/north-01.csv", GREEN, 23)
        shortcuts(d, [("Esc", "back"), ("e", "export"), ("f", "failures")])


def logs(d, step):
    stopping = step == 5
    start = min(step, 4)
    title(d, 29, 898, "Log | paused" if stopping else "Log | following", "build.log")
    records = ["Reading survey data", "Found 96 stations", "Checking column names",
               "Parsing wind samples", "Validating timestamps", "Merging observations",
               "Writing summary.csv", "Writing report.json", "Survey complete"]
    for i, text in enumerate(records[start:start+5]):
        y = 81+i*35
        label(d, 29, y, f"09:20:{i+start:02}", MUTED)
        label(d, 177, y, "INFO", MINT, style="mono-bold")
        label(d, 278, y, text, GREEN if i+start == 8 else INK)
    shortcuts(d, [("Space", "resume" if stopping else "pause"), ("/", "find"), ("Esc", "back")])


def hosts(d, step):
    title(d, 29, 426, "Topology", "4 hosts")
    title(d, 485, 898, "Trends", "compute")
    d.line((453, 19, 453, 224), "#304b5c", 2)
    for x, y, xx, yy in [(47, 90, 47, 195), (47, 127, 75, 127),
                         (47, 195, 75, 195), (86, 134, 86, 161), (86, 161, 115, 161)]:
        d.line((x, y, xx, yy), "#5f9caa", 3)
    for i, (x, y, text) in enumerate([(46, 92, "local"), (86, 137, "gateway"),
                                       (126, 171, "compute"), (86, 205, "archive")]):
        d.ellipse((x-6, y-15, x+6, y-3), VIOLET if i == 1 else MINT)
        label(d, x+17, y, text, INK if i != 2 else MINT, 24, "mono-bold" if i == 2 else "mono")
        label(d, 426, y, "online", GREEN, 21, right=True)
    # Load uses a dynamic peak. Percentages use a fixed 0..100 scale.
    series = [
        [2.1, 3.4, 4.1, 3.8, 3.0, 2.2, 3.6, 4.9, 4.2, 4.8, 3.5,
         2.3, 2.7, 3.9, 4.7, 3.2, 2.4, 1.6, 3.1, 3.8, 4.6, 4.0],
        [31, 30, 42, 41, 55, 58, 49, 48, 47, 42, 37,
         45, 53, 58, 58, 59, 54, 53, 52, 51, 51, 52],
        [26, 26, 26, 27, 27, 31, 33, 35, 40, 42, 42,
         42, 42, 42, 42, 43, 43, 43, 44, 44, 45, 46],
    ]
    for i, name in enumerate(["Load", "Mem", "Disk"]):
        y = 95 + 54*i
        label(d, 485, y, name, INK, 24)
        color = (MINT, VIOLET, WARM)[i]
        seq = series[i][step:step+16]
        peak = max(seq) if i == 0 else 100
        for k, level in enumerate(seq):
            x = 578 + k*13
            d.rectangle((x, y-round(29*level/peak), x+9, y+1), color)
        value = f"{seq[-1]:.2f}" if i == 0 else f"{seq[-1]}%"
        label(d, 898, y, value, color, 24, "mono-bold", right=True)
    shortcuts(d, [("1", "hosts"), ("2", "trends"), ("3", "meters"), ("H", "hardware")])


@lru_cache(None)
def page(scene, step):
    image = chrome(scene, show_jobs=(scene == 1 and step > 0)).copy()
    inside = Image.new("RGB", (AREA[2]-AREA[0], AREA[3]-AREA[1]), PANEL)
    (files, jobs, logs, hosts)[scene](ImageDraw.Draw(inside), step)
    image.paste(inside, AREA)
    return image


@lru_cache(None)
def edge_mask(width, height, feather):
    # Roll glyphs in and out of the viewport without a hard clipping edge.
    strip = Image.new("L", (1, height))
    strip.putdata([round(255*min(1, y/feather, (height-1-y)/feather)) for y in range(height)])
    return strip.resize((width, height))


def change_scene(scene, current, following):
    # Roll the next view up inside the terminal. Neither the title nor the
    # wordmark scrolls and no text is ever superimposed on another scene.
    first, last = page(scene, current), page((scene+1) % 4, following)
    w, h = AREA[2] - AREA[0], AREA[3] - AREA[1]
    strip = Image.new("RGB", (w, 2*h), PANEL)
    strip.paste(first.crop(AREA), (0, 0))
    strip.paste(last.crop(AREA), (0, h))
    for tick in range(1, 20):
        t = ease(tick/20)
        frame = chrome(scene, t)
        top = round(t*h)
        frame.paste(strip.crop((0, top, w, top+h)), AREA, edge_mask(w, h, 11))
        yield frame, 30


def scroll_log(step):
    # The five visible log lines share four rows with the next frame.
    x, y = AREA[:2]
    area = x+25, y+55, x+898, y+230
    start = page(2, step)
    w, h = area[2]-area[0], area[3]-area[1]
    rows = Image.new("RGB", (w, h+35), PANEL)
    rows.paste(start.crop(area), (0, 0))
    rows.paste(page(2, step+1).crop(area), (0, 35))
    for tick in range(1, 7):
        top = round(35*ease(tick/7))
        frame = start.copy()
        frame.paste(PANEL, area)
        frame.paste(rows.crop((0, top, w, top+h)), area, edge_mask(w, h, 6))
        yield frame, 30


def animation():
    # GIF durations have a 10 ms granularity. Hold each static view in a
    # single frame and spend frames only on movement and transitions.
    slides = [
        [(0, 1300), (1, 190), (2, 200), (3, 440), (4, 620), (5, 820)],
        [(0, 820), (4, 140), (12, 130), (24, 120), (38, 120), (53, 120),
         (66, 120), (79, 130), (89, 150), (95, 130), (96, 1300)],
        [(0, 700), (1, 200), (2, 200), (3, 200), (4, 440), (5, 900)],
        [(0, 850), (1, 390), (2, 390), (3, 390), (4, 390), (5, 390), (6, 530)],
    ]
    for i, slide in enumerate(slides):
        for item, duration in slide:
            yield page(i, item), duration
            if i == 2 and item < 4:
                yield from scroll_log(item)
        yield from change_scene(i, slide[-1][0], 0)
    # Share the opening hold across the seam. Both endpoint rasters are
    # identical, even in a viewer that delays restarting an animated GIF.
    yield page(0, 0), 200


def palette():
    # A single non-dithered palette keeps small characters stable across frames.
    samples = [page(i, 0) for i in range(4)]
    samples += [page(0, 3), page(1, 96), page(1, 38), page(2, 5)]
    colors = Image.new("RGB", (WIDTH, HEIGHT*len(samples)))
    for n, sample in enumerate(samples):
        colors.paste(sample, (0, HEIGHT*n))
    colors = colors.quantize(colors=240, method=Image.Quantize.MEDIANCUT)
    return colors


def render(destination):
    colors = palette()
    frames, timing = [], []
    for image, ms in animation():
        frames.append(image.quantize(palette=colors, dither=Image.Dither.NONE))
        timing.append(ms)
    destination.mkdir(parents=True, exist_ok=True)
    dest = destination / "tersh-banner.gif"
    frames[0].save(dest, save_all=True, append_images=frames[1:], duration=timing,
                   loop=0, disposal=1, optimize=True)
    with Image.open(dest) as gif:
        assert gif.info["loop"] == 0
        opening = gif.convert("RGB")
        opening.save(dest.with_suffix(".png"), optimize=True)
        runtime = 0
        for frame in range(gif.n_frames):
            gif.seek(frame)
            runtime += gif.info["duration"]
        assert runtime == sum(timing)
        assert ImageChops.difference(opening, gif.convert("RGB")).getbbox() is None
        print(f"{dest}: {gif.n_frames} frames, {runtime/1000:.2f}s, {dest.stat().st_size} bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "docs/images")
    render(parser.parse_args().output)
