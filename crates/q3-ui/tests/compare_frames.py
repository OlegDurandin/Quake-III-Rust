"""Measure RGB SSIM and render a labeled contact sheet from capture_menus.py."""
import argparse
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw


def box(image, width=8):
    integral = np.pad(image, ((1, 0), (1, 0), (0, 0))).cumsum(0).cumsum(1)
    return (integral[width:, width:] - integral[:-width, width:]
            - integral[width:, :-width] + integral[:-width, :-width]) / width**2


def ssim(a, b):
    x, y = box(a), box(b)
    covariance = box(a*b) - x*y
    variance = (box(a*a) - x*x) + (box(b*b) - y*y)
    c1, c2 = (255*0.01)**2, (255*0.03)**2
    return np.mean(((2*x*y+c1)*(2*covariance+c2))/((x*x+y*y+c1)*(variance+c2)))


def compare(root):
    paths = sorted((root / "2").glob("*.tga"))
    if not paths:
        raise ValueError("No QVM frames")
    sheet = Image.new("RGB", (240*3, 202*len(paths)))
    draw = ImageDraw.Draw(sheet)
    for i, path in enumerate(paths):
        ref = Image.open(path).convert("RGB")
        native = Image.open(root / "0" / path.name).convert("RGB")
        a, b = np.asarray(ref, dtype=float), np.asarray(native, dtype=float)
        diff = np.abs(a-b).max(axis=2)
        heat = Image.fromarray(np.minimum(255, diff*4).astype("uint8"))
        heat.save(root / (path.stem + "-difference.png"))
        score = ssim(a, b)
        print(f"{path.stem:16} {score:.8f}  {np.count_nonzero(diff)} changed pixels")
        for j, (im, label) in enumerate([(ref,"QVM"),(native,"Rust"),(heat,"4x difference")]):
            sheet.paste(im.resize((240,180)),(240*j,202*i+20))
            draw.text((240*j+2,202*i+2),f"{path.stem} {label}",fill="white")
    sheet.save(root / "menus.png")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory",type=Path)
    compare(parser.parse_args().directory)
