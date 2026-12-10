"""Render the HTML mockups to PNG.

Usage (from this folder): python3 shot.py main trace wm rules timeline
Writes each PNG to the parent folder (docs/design/mockups). Needs Playwright with Chromium.
"""
import sys
from pathlib import Path

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent

with sync_playwright() as p:
    browser = p.chromium.launch()
    for name in sys.argv[1:]:
        page = browser.new_page(device_scale_factor=1.5)
        page.goto((HERE / f"{name}.html").as_uri())
        w, h = page.evaluate("[document.body.scrollWidth, document.body.scrollHeight]")
        page.set_viewport_size({"width": w, "height": h})
        page.screenshot(path=str(HERE.parent / f"{name}.png"))
    browser.close()
